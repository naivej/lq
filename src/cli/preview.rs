//! `lq preview` (Deno `cli.ts` preview branch).

mod indexes;
mod session;

use super::common::{
    CliError, LoadedLyx, load_lyx_full, load_user_config, print_compact_json, print_json,
    push_warning, write_preview_chunk,
};
use crate::cache::{hash_text, set_max_cache_entries};
use crate::preview::{
    Article, COLUMN_FORMAT, DIAG_PREVIEW_RECOVERED, DefinitionCache, LiveDiagnostic,
    LiveRenderOptions, PREVIEW_INCOMPLETE_WARNING, PreviewAssetOutput, PreviewChanges,
    PreviewSourceOptions, PreviewTokens, ToolbarImage, build_live_response_with_options,
    with_render_stack,
};
use indexes::Index;
use serde::Serialize;
use std::env;
use std::path::{Path, PathBuf};

// The extension can read completed HTML without JSON unescaping it.
// The final NUL separates the body from the one JSON trailer. JSON
// strings escape NUL, so document text can contain this byte too.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Trailer<T> {
    #[serde(flatten)]
    metadata: T,
    html_bytes: usize,
    #[serde(skip_serializing_if = "String::is_empty")]
    raster_checks: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    icons: Vec<ToolbarImage>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Offers {
    previous: Option<String>,
    checks: String,
    icons: String,
    indexes: String,
}

enum Output {
    Public,
    Compact { dir: PathBuf, columns: bool },
    Stream { dir: PathBuf, offers: Offers },
}

impl Output {
    fn requested() -> Self {
        let Some(dir) = env::var_os("LQ_PREVIEW_ASSET_DIR")
            .map(PathBuf::from)
            .filter(|dir| dir.is_absolute() && dir.is_dir())
        else {
            return Self::Public;
        };
        let columns = env::var("LQ_PREVIEW_FORMAT").as_deref() == Ok(COLUMN_FORMAT);
        if !columns || env::var("LQ_PREVIEW_HTML").as_deref() != Ok("raw-1") {
            return Self::Compact { dir, columns };
        }
        Self::Stream {
            dir,
            offers: Offers {
                previous: env::var("LQ_PREVIEW_PREVIOUS_ASSETS").ok(),
                checks: env::var("LQ_PREVIEW_RASTER_CHECKS").unwrap_or_default(),
                icons: env::var("LQ_PREVIEW_ICONS").unwrap_or_default(),
                indexes: env::var("LQ_PREVIEW_INDEXES").unwrap_or_default(),
            },
        }
    }
}

pub fn run_preview(file_path: &str) -> Result<(), CliError> {
    let output = Output::requested();
    if let Output::Stream { dir, .. } = &output
        && let Some(root) = session::requested(dir)
    {
        return session::run(file_path, &root, output);
    }
    render(file_path, output, None)
}

fn render(
    file_path: &str,
    mut output: Output,
    definitions: Option<&mut DefinitionCache>,
) -> Result<(), CliError> {
    let state = super::current_state()?;
    let config = load_user_config(&state).config;
    let LoadedLyx {
        ast,
        text,
        structure_recovered,
    } = load_lyx_full(file_path, true)?;
    set_max_cache_entries(
        config
            .max_cache_entries
            .map_or(50, |value| usize::try_from(value).unwrap_or(usize::MAX)),
    );
    let text_hash = hash_text(&text);
    let columns = matches!(
        output,
        Output::Stream { .. } | Output::Compact { columns: true, .. }
    );
    let compact_dom = matches!(output, Output::Stream { .. })
        && env::var("LQ_PREVIEW_DOM").as_deref() == Ok("owners-1");
    let rendered = with_render_stack(&ast, || {
        let mut html_bytes = 0;
        let mut icons = Vec::new();
        let mut send = |html: &str| {
            write_preview_chunk(html.as_bytes());
            html_bytes += html.len();
        };
        let assets = match &mut output {
            Output::Stream { dir, offers } => PreviewAssetOutput::Stream {
                dir,
                previous: offers.previous.as_deref(),
                checks: &mut offers.checks,
                toolbar: offers
                    .icons
                    .strip_prefix("keys-1:")
                    .map(|keys| (keys, &mut icons)),
                send: &mut send,
            },
            Output::Compact { dir, .. } => PreviewAssetOutput::Directory(dir),
            Output::Public => PreviewAssetOutput::LegacyCache(&state.cache),
        };
        let mut result = build_live_response_with_options::<
            Index<PreviewTokens>,
            Index<PreviewChanges>,
            Article,
        >(
            Path::new(file_path),
            &ast,
            &text,
            Some(&text_hash),
            LiveRenderOptions {
                overlay_layouts_dir: config.layouts_dir.as_ref().map(PathBuf::from),
                raster_dir: Some(state.cache.join("raster")),
                ..Default::default()
            },
            PreviewSourceOptions {
                definitions,
                share_icons: columns,
                compact_dom,
                source_lines: config.source_lines.unwrap_or_default(),
                structure_recovered,
            },
            assets,
        )?;
        if structure_recovered {
            push_warning(PREVIEW_INCOMPLETE_WARNING);
            if !result
                .response
                .diagnostics
                .iter()
                .any(|d| d.code == DIAG_PREVIEW_RECOVERED)
            {
                result.response.diagnostics.insert(
                    0,
                    LiveDiagnostic {
                        code: DIAG_PREVIEW_RECOVERED.into(),
                        message: PREVIEW_INCOMPLETE_WARNING.into(),
                    },
                );
            }
        }
        for warning in result.warnings {
            push_warning(warning);
        }
        if columns {
            result.response.contract = COLUMN_FORMAT.into();
            result.response.tokens.data.columns = true;
            result.response.changes.data.columns = true;
        }
        match output {
            Output::Stream { offers, .. } => {
                indexes::offer(
                    &offers.indexes,
                    &mut result.response.tokens,
                    &mut result.response.changes,
                );
                write_preview_chunk(&[0]);
                print_compact_json(Trailer {
                    metadata: result.response,
                    html_bytes,
                    raster_checks: offers.checks,
                    icons,
                });
            }
            Output::Compact { .. } => print_compact_json(result.response),
            Output::Public => print_json(result.response),
        }
        Ok(())
    });
    match rendered {
        Ok(()) => Ok(()),
        Err(err) if err.code == "LAYOUT_NOT_FOUND" || err.code == "NO_TEXTCLASS" => {
            Err(CliError::new(err.code, err.message))
        }
        Err(err) => Err(CliError::new("PREVIEW_ERROR", err.message)),
    }
}
