//! `lq preview` (Deno `cli.ts` preview branch).

mod indexes;

use super::common::{
    CliError, LoadedLyx, UserConfig, print_compact_json, print_json, push_warning,
    write_preview_chunk,
};
use crate::cache::hash_text;
use crate::paths::StatePaths;
use crate::preview::{
    COLUMN_FORMAT, DIAG_PREVIEW_RECOVERED, LiveDiagnostic, LiveRenderOptions,
    PREVIEW_INCOMPLETE_WARNING, PreviewAssetOutput, PreviewChanges, PreviewSourceOptions,
    PreviewTokens, ToolbarImage, build_live_response_with_options, with_render_stack,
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

pub fn run_preview(
    file_path: &str,
    loaded: LoadedLyx,
    config: &UserConfig,
    state: &StatePaths,
) -> Result<(), CliError> {
    let LoadedLyx {
        ast,
        text,
        structure_recovered,
    } = loaded;
    let text_hash = hash_text(&text);
    let asset_dir = env::var_os("LQ_PREVIEW_ASSET_DIR")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute() && dir.is_dir());
    let columns =
        asset_dir.is_some() && env::var("LQ_PREVIEW_FORMAT").as_deref() == Ok(COLUMN_FORMAT);
    let stream = columns && env::var("LQ_PREVIEW_HTML").as_deref() == Ok("raw-1");
    let previous = env::var("LQ_PREVIEW_PREVIOUS_ASSETS").ok();
    let rendered = with_render_stack(&ast, || {
        let mut html_bytes = 0;
        let mut icons = Vec::new();
        let offer = env::var("LQ_PREVIEW_ICONS").ok();
        let mut raster_checks = env::var("LQ_PREVIEW_RASTER_CHECKS").unwrap_or_default();
        let mut send = |html: &str| {
            write_preview_chunk(html.as_bytes());
            html_bytes += html.len();
        };
        let assets = match asset_dir.as_deref() {
            Some(dir) if stream => PreviewAssetOutput::Stream {
                dir,
                previous: previous.as_deref(),
                checks: &mut raster_checks,
                toolbar: offer
                    .as_deref()
                    .and_then(|s| s.strip_prefix("keys-1:"))
                    .map(|keys| (keys, &mut icons)),
                send: &mut send,
            },
            Some(dir) => PreviewAssetOutput::Directory(dir),
            None => PreviewAssetOutput::LegacyCache(&state.cache),
        };
        let mut result =
            build_live_response_with_options::<Index<PreviewTokens>, Index<PreviewChanges>>(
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
                    share_icons: columns,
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
        if asset_dir.is_some() {
            if columns {
                result.response.contract = COLUMN_FORMAT.into();
                result.response.tokens.data.columns = true;
                result.response.changes.data.columns = true;
            }
            if stream {
                if let Ok(request) = env::var("LQ_PREVIEW_INDEXES") {
                    indexes::offer(
                        &request,
                        &mut result.response.tokens,
                        &mut result.response.changes,
                    );
                }
                write_preview_chunk(&[0]);
                print_compact_json(Trailer {
                    metadata: result.response,
                    html_bytes,
                    raster_checks,
                    icons,
                });
            } else {
                print_compact_json(result.response);
            }
        } else {
            print_json(result.response);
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
