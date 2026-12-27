//! A short burst of saves can share the same process. Only the host supplies
//! stdin, and a request can only refresh the file chosen at launch.

use super::{CliError, Offers, Output, render};
use crate::cli::common::finish_preview_frame;
use crate::preview::{DefinitionCache, render_generation};
use serde::Deserialize;
use std::io::{self, BufRead, IsTerminal, Read};
use std::path::{Path, PathBuf};

pub(super) fn requested(dir: &Path) -> Option<PathBuf> {
    if std::env::var("LQ_PREVIEW_SESSION").as_deref() != Ok("frames-1")
        || io::stdin().is_terminal()
        || io::stdout().is_terminal()
        || !render_generation(dir.file_name()?.to_str()?)
        || !dir.symlink_metadata().ok()?.is_dir()
    {
        return None;
    }
    Some(dir.parent()?.to_owned())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Refresh {
    assets: String,
    offers: Offers,
}

fn invalid() -> CliError {
    CliError::new(
        "PREVIEW_ERROR",
        "Invalid Preview refresh request. Reopen the preview and check that lq and LyX Preview are up to date.",
    )
}

fn next(input: &mut impl BufRead, root: &Path) -> Result<Option<Output>, CliError> {
    // Two lists of up to 128 SHA-256 values, index keys and directory names.
    let mut line = Vec::new();
    let count = input
        .take(32 * 1024)
        .read_until(b'\n', &mut line)
        .map_err(|_| invalid())?;
    if count == 0 {
        return Ok(None);
    }
    if line.last() != Some(&b'\n') {
        return Err(invalid());
    }
    let Refresh { assets, offers } = serde_json::from_slice(&line).map_err(|_| invalid())?;
    if !render_generation(&assets) {
        return Err(invalid());
    }
    let dir = root.join(assets);
    if !dir.symlink_metadata().is_ok_and(|meta| meta.is_dir()) {
        return Err(invalid());
    }
    Ok(Some(Output::Stream { dir, offers }))
}

pub(super) fn run(file_path: &str, root: &Path, mut output: Output) -> Result<(), CliError> {
    let mut input = io::stdin().lock();
    let mut definitions = DefinitionCache::default();
    loop {
        render(file_path, output, Some(&mut definitions))?;
        definitions.retire_large();
        // The document and its resources are dropped before acknowledging.
        finish_preview_frame();
        let Some(refresh) = next(&mut input, root)? else {
            return Ok(());
        };
        output = refresh;
    }
}
