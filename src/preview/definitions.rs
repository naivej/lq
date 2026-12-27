//! Definitions shared by all paragraphs in a Preview. Local counters,
//! resolved styles, warnings from the body and document state stay per render.
use super::{
    DIAG_TEXTCLASS_FALLBACK, LiveDiagnostic, LiveRenderOptions, PREVIEW_NO_TEXTCLASS_WARNING,
    PreviewError, preview_missing_class_warning,
};
use crate::bind::{Bindings, bind_dir_from_layouts};
use crate::schema::{
    DocumentLayoutContext, LayoutRenderMetadata, LayoutSearchOptions, LayoutSearchResolved,
    find_layout_file, get_layout_render_metadata, get_lyx_user_layouts_dir,
    resolve_layout_search_paths,
};
use std::path::PathBuf;

pub(super) fn search(options: &LiveRenderOptions) -> LayoutSearchResolved {
    if options.overlay_layouts_dir.is_none()
        && options.system_layouts_dir.is_none()
        && let Some(dir) = &options.layouts_dir
    {
        return LayoutSearchResolved {
            search_paths: vec![dir.clone()],
            user: get_lyx_user_layouts_dir(Some(dir)),
            overlay: None,
            system: dir.clone(),
        };
    }
    resolve_layout_search_paths(&LayoutSearchOptions {
        overlay_layouts_dir: options.overlay_layouts_dir.clone(),
        system_layouts_dir: options.system_layouts_dir.clone(),
    })
}

pub(super) struct Definitions {
    pub layout: LayoutRenderMetadata,
    pub bindings: Bindings,
    pub warnings: Vec<String>,
    pub diagnostics: Vec<LiveDiagnostic>,
}

impl Definitions {
    pub fn load(
        ctx: &DocumentLayoutContext,
        roots: &LayoutSearchResolved,
    ) -> Result<Self, PreviewError> {
        let mut warnings = Vec::new();
        let mut diagnostics = Vec::new();
        let name = class_name(ctx, &roots.search_paths, &mut warnings, &mut diagnostics)?;
        let modules: Vec<&str> = ctx.modules.iter().map(String::as_str).collect();
        let layout =
            get_layout_render_metadata(name, &roots.search_paths, &modules, Some(&ctx.local));
        let system_bind = bind_dir_from_layouts(Some(&roots.system));
        let user_bind = bind_dir_from_layouts(roots.user.as_deref());
        let (bindings, bind_warnings) =
            Bindings::load(system_bind.as_deref(), user_bind.as_deref());
        warnings.extend(bind_warnings);
        Ok(Self {
            layout,
            bindings,
            warnings,
            diagnostics,
        })
    }
}

fn class_name<'a>(
    ctx: &'a DocumentLayoutContext,
    search_paths: &[PathBuf],
    warnings: &mut Vec<String>,
    diagnostics: &mut Vec<LiveDiagnostic>,
) -> Result<&'a str, PreviewError> {
    let requested = ctx
        .textclass
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if search_paths.is_empty() {
        let name = requested.unwrap_or("article");
        return Err(PreviewError::new(
            "LAYOUT_NOT_FOUND",
            format!(
                "Layout file not found for textclass '{name}' (no layout search paths). \
Install LyX or run 'lq init --layouts-dir <path>'."
            ),
        ));
    }

    let load_name = match requested {
        None => {
            warnings.push(PREVIEW_NO_TEXTCLASS_WARNING.to_string());
            diagnostics.push(LiveDiagnostic {
                code: DIAG_TEXTCLASS_FALLBACK.into(),
                message: PREVIEW_NO_TEXTCLASS_WARNING.into(),
            });
            "article"
        }
        Some(tc) if find_layout_file(&format!("{tc}.layout"), search_paths).is_none() => {
            let msg = preview_missing_class_warning(tc);
            warnings.push(msg.clone());
            diagnostics.push(LiveDiagnostic {
                code: DIAG_TEXTCLASS_FALLBACK.into(),
                message: msg,
            });
            "article"
        }
        Some(tc) => tc,
    };
    Ok(load_name)
}

#[cfg(test)]
mod layout_fallback_tests {
    use super::*;
    use crate::parser::parse;

    #[test]
    fn empty_search_paths_is_layout_not_found() {
        let ast = parse(
            "#LyX\n\\lyxformat 643\n\\begin_document\n\\begin_header\n\\textclass article\n\\end_header\n\\begin_body\n\\begin_layout Standard\nHi\n\\end_layout\n\\end_body\n\\end_document\n",
            false,
        )
        .unwrap();
        let ctx = crate::schema::extract_document_layout_context(&ast);
        let err = class_name(&ctx, &[], &mut Vec::new(), &mut Vec::new()).unwrap_err();
        assert_eq!(err.code, "LAYOUT_NOT_FOUND");
        assert!(
            err.message.contains("no layout search paths"),
            "{}",
            err.message
        );
    }
}
