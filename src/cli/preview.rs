//! `lq preview` (Deno `cli.ts` preview branch).

use super::common::{CliError, UserConfig, print_json, push_warning};
use crate::ast::Document;
use crate::paths::StatePaths;
use crate::preview::{
    DIAG_PREVIEW_RECOVERED, LiveDiagnostic, PREVIEW_INCOMPLETE_WARNING,
    build_live_response_with_raster_dir,
};
use std::path::Path;

pub fn run_preview(
    file_path: &str,
    ast: &Document,
    text: &str,
    text_hash: &str,
    config: &UserConfig,
    state: &StatePaths,
    structure_recovered: bool,
) -> Result<(), CliError> {
    let overlay = config.layouts_dir.as_deref().map(Path::new);
    let raster_dir = state.cache.join("raster");
    match build_live_response_with_raster_dir(
        Path::new(file_path),
        ast,
        text,
        overlay,
        None,
        Some(text_hash),
        Some(&raster_dir),
    ) {
        Ok(mut result) => {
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
            let value = serde_json::to_value(&result.response)
                .expect("invariant: LivePreviewResponse serializes");
            print_json(value);
            Ok(())
        }
        Err(err) if err.code == "LAYOUT_NOT_FOUND" || err.code == "NO_TEXTCLASS" => {
            Err(CliError::new(err.code, err.message))
        }
        Err(err) => Err(CliError::new("PREVIEW_ERROR", err.message)),
    }
}
