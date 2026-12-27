//! Preview HTML (Deno `preview.ts`).
//!
//! Private modules split Deno's one file along existing function clusters
//! (016 JC1). One [`RenderCtx`], one inset `match` — not a renderer framework.

mod catalog;
mod changes;
pub(crate) use changes::PreviewChanges;
pub(crate) use graphics::ToolbarImage;
mod cite;
mod compare;
mod floats;
mod flow;
mod fonts;
mod fragment;
mod graphics;
mod index;
mod inline;
mod insets;
mod labels;
pub(crate) mod mapping;
mod quotes;
mod references;
mod resources;
mod styles;
mod titles;
mod tokens;
pub(crate) use tokens::{COLUMN_FORMAT, PreviewTokens};

use crate::ast::{Document, NodeId};
use crate::bib::Citation;
use crate::bind::{Bindings, bind_dir_from_layouts, images_dir_from_layouts};
use crate::cache::hash_file;
use crate::schema::{
    LayoutAlignment, LayoutHtml, LayoutSearchOptions, extract_document_layout_context,
    find_layout_file, get_layout_render_metadata, get_lyx_user_layouts_dir,
    resolve_layout_search_paths,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::{Path, PathBuf};

pub use compare::{SemNode, decode_entities, format_sem, normalize_reader_html, semantic_equal};
pub use graphics::{find_magick, raster_magick_args};

pub const LIVE_CONTRACT: &str = "lyx-preview/live-1";
pub const LIVE_PROJECTION: &str = "live";
pub const LIVE_HASH_ALGORITHM: &str = "sha256";
pub const LIVE_HASH_INPUT: &str = "raw-file-bytes";

pub const LIVE_CAPABILITIES: LiveCapabilities = LiveCapabilities {
    review: false,
    mapping: true,
    outline: true,
    editing: false,
    source_reveal: false,
};

pub const LIVE_DEFERRED_FIELDS: &[&str] = &["editTargets", "reviewRegions", "mode"];

/// Preview opened a file LyX would still open, after auto-closing unfinished structure.
pub const PREVIEW_INCOMPLETE_WARNING: &str = "This file is incomplete. Preview shows what it can. Close every paragraph and end the document in LyX, or with lq, so the file saves cleanly.";
/// No `\\textclass` line; preview uses article (LyX's default).
pub const PREVIEW_NO_TEXTCLASS_WARNING: &str =
    "This file has no document class. Preview is using article.";
pub const DIAG_PREVIEW_RECOVERED: &str = "PREVIEW_RECOVERED";
pub const DIAG_TEXTCLASS_FALLBACK: &str = "TEXTCLASS_FALLBACK";

pub fn preview_missing_class_warning(name: &str) -> String {
    format!("Document class '{name}' was not found. Preview is using article.")
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveTokenVia {
    pub file: String,
    pub selector: String,
    /// One-based line of the Include in the saved parent file.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveTokenBundle {
    pub selector: String,
    /// One-based line of the owner in the saved target file.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(rename = "diskHash", skip_serializing_if = "Option::is_none")]
    pub disk_hash: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub via: Option<LiveTokenVia>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveToken {
    pub id: String,
    pub bundle: LiveTokenBundle,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveOutlineEntry {
    /// Zero-based raw-editor line in the master, like LiveNavEntry::line.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<i32>,
    pub level: i32,
    pub number: String,
    pub text: String,
    pub id: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveNavEntry {
    pub kind: String,
    pub number: String,
    pub text: String,
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub children: Option<Vec<LiveNavEntry>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LiveChangeType {
    Inserted,
    Deleted,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveChangeEntry {
    pub ordinal: u32,
    #[serde(rename = "type")]
    pub type_: LiveChangeType,
    pub author: String,
    pub ts: String,
    #[serde(rename = "anchorId")]
    pub anchor_id: String,
    pub snippet: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub paragraph_break: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveNavigate {
    pub figures: Vec<LiveNavEntry>,
    pub tables: Vec<LiveNavEntry>,
    pub equations: Vec<LiveNavEntry>,
    pub labels: Vec<LiveNavEntry>,
    pub listings: Vec<LiveNavEntry>,
    pub algorithms: Vec<LiveNavEntry>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LineEnding {
    Lf,
    Crlf,
    Mixed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveSourceIdentity {
    pub path: String,
    #[serde(rename = "hashAlgorithm")]
    pub hash_algorithm: String,
    #[serde(rename = "hashInput")]
    pub hash_input: String,
    #[serde(rename = "diskHash")]
    pub disk_hash: String,
    #[serde(rename = "lineEnding")]
    pub line_ending: LineEnding,
    #[serde(rename = "lineCount")]
    pub line_count: u32,
    pub fresh: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveDiagnostic {
    pub code: String,
    pub message: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveCapabilities {
    pub review: bool,
    pub mapping: bool,
    pub outline: bool,
    pub editing: bool,
    #[serde(rename = "sourceReveal")]
    pub source_reveal: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LivePreviewResponse<T = Vec<LiveToken>, C = Vec<LiveChangeEntry>> {
    pub contract: String,
    pub projection: String,
    pub html: String,
    pub source: LiveSourceIdentity,
    pub capabilities: LiveCapabilities,
    pub diagnostics: Vec<LiveDiagnostic>,
    pub outline: Vec<LiveOutlineEntry>,
    pub navigate: LiveNavigate,
    pub changes: C,
    pub tokens: T,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveRenderResult<T = Vec<LiveToken>, C = Vec<LiveChangeEntry>> {
    pub response: LivePreviewResponse<T, C>,
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveContractError {
    pub message: String,
}

impl fmt::Display for LiveContractError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for LiveContractError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewError {
    pub code: String,
    pub message: String,
}

impl PreviewError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }
}

impl fmt::Display for PreviewError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for PreviewError {}

pub use crate::html_escape::escape_live_html;

// The editor counts the empty line after a final LF. CR without LF is
// content, including when mixed with Windows and Unix line endings.
fn source_lines(text: &str) -> (LineEnding, u32) {
    let mut lf = false;
    let mut crlf = false;
    let mut count = 1u32;
    for (at, _) in text.match_indices('\n') {
        count = count.saturating_add(1);
        if at > 0 && text.as_bytes()[at - 1] == b'\r' {
            crlf = true;
        } else {
            lf = true;
        }
    }
    let ending = match (lf, crlf) {
        (true, true) => LineEnding::Mixed,
        (false, true) => LineEnding::Crlf,
        _ => LineEnding::Lf,
    };
    (ending, count)
}

pub fn detect_line_ending(text: &str) -> LineEnding {
    source_lines(text).0
}

pub fn count_lines(text: &str) -> u32 {
    source_lines(text).1
}

pub fn validate_live_response(value: &Value) -> Result<LivePreviewResponse, LiveContractError> {
    let mut obj = value.clone();
    if !obj.is_object() {
        return Err(contract_err("Preview response must be a JSON object."));
    }
    let map = obj.as_object().expect("invariant: object checked");
    if map.get("contract").and_then(Value::as_str) != Some(LIVE_CONTRACT) {
        return Err(contract_err(format!("contract must be '{LIVE_CONTRACT}'.")));
    }
    if map.get("projection").and_then(Value::as_str) != Some(LIVE_PROJECTION) {
        return Err(contract_err(format!(
            "projection must be '{LIVE_PROJECTION}'."
        )));
    }
    if !map.get("html").is_some_and(Value::is_string) {
        return Err(contract_err("html must be a string."));
    }
    for field in LIVE_DEFERRED_FIELDS {
        if map.contains_key(*field) {
            return Err(contract_err(format!(
                "Preview response must omit deferred field '{field}'."
            )));
        }
    }
    let Some(source) = map.get("source") else {
        return Err(contract_err("source must be an object."));
    };
    if source.is_null() || !source.is_object() {
        return Err(contract_err("source must be an object."));
    }
    let src = source.as_object().expect("invariant: source object");
    match src.get("path").and_then(Value::as_str) {
        Some(p) if !p.is_empty() => {}
        _ => return Err(contract_err("source.path must be a non-empty string.")),
    }
    if src.get("hashAlgorithm").and_then(Value::as_str) != Some(LIVE_HASH_ALGORITHM) {
        return Err(contract_err(format!(
            "source.hashAlgorithm must be '{LIVE_HASH_ALGORITHM}'."
        )));
    }
    if src.get("hashInput").and_then(Value::as_str) != Some(LIVE_HASH_INPUT) {
        return Err(contract_err(format!(
            "source.hashInput must be '{LIVE_HASH_INPUT}'."
        )));
    }
    match src.get("diskHash").and_then(Value::as_str) {
        Some(h) if is_sha256_hex(h) => {}
        _ => {
            return Err(contract_err(
                "source.diskHash must be a 64-char lowercase SHA-256 hex digest.",
            ));
        }
    }
    match src.get("lineEnding").and_then(Value::as_str) {
        Some("lf" | "crlf" | "mixed") => {}
        _ => {
            return Err(contract_err(
                "source.lineEnding must be lf, crlf, or mixed.",
            ));
        }
    }
    if !json_is_integer(src.get("lineCount"))
        || json_as_i64(src.get("lineCount")).is_none_or(|n| n < 1)
    {
        return Err(contract_err("source.lineCount must be a positive integer."));
    }
    if src.get("fresh") != Some(&Value::Bool(true)) {
        return Err(contract_err(
            "source.fresh must be true: lq always reads the saved file.",
        ));
    }
    let Some(caps) = map.get("capabilities") else {
        return Err(contract_err("capabilities must be an object."));
    };
    if caps.is_null() || !caps.is_object() {
        return Err(contract_err("capabilities must be an object."));
    }
    let c = caps.as_object().expect("invariant: capabilities object");
    check_cap(c, "review", LIVE_CAPABILITIES.review)?;
    check_cap(c, "mapping", LIVE_CAPABILITIES.mapping)?;
    check_cap(c, "outline", LIVE_CAPABILITIES.outline)?;
    check_cap(c, "editing", LIVE_CAPABILITIES.editing)?;
    check_cap(c, "sourceReveal", LIVE_CAPABILITIES.source_reveal)?;
    let Some(outline) = map.get("outline") else {
        return Err(contract_err("outline must be an array."));
    };
    let Some(outline_arr) = outline.as_array() else {
        return Err(contract_err("outline must be an array."));
    };
    for entry in outline_arr {
        if entry.is_null() || !entry.is_object() {
            return Err(contract_err("each outline entry must be an object."));
        }
        let e = entry.as_object().expect("invariant: outline entry");
        if !json_is_integer(e.get("level")) {
            return Err(contract_err("outline entry.level must be an integer."));
        }
        if !is_string_field(e.get("number"))
            || !is_string_field(e.get("text"))
            || !is_string_field(e.get("id"))
        {
            return Err(contract_err(
                "outline entry needs string number, text, and id.",
            ));
        }
    }
    let Some(navigate) = map.get("navigate") else {
        return Err(contract_err("navigate must be an object."));
    };
    if navigate.is_null() || !navigate.is_object() {
        return Err(contract_err("navigate must be an object."));
    }
    let nav = navigate.as_object().expect("invariant: navigate object");
    for key in [
        "figures",
        "tables",
        "equations",
        "labels",
        "listings",
        "algorithms",
    ] {
        if !nav.get(key).is_some_and(Value::is_array) {
            return Err(contract_err(format!("navigate.{key} must be an array.")));
        }
    }
    let Some(changes) = map.get("changes") else {
        return Err(contract_err("changes must be an array."));
    };
    let Some(changes_arr) = changes.as_array() else {
        return Err(contract_err("changes must be an array."));
    };
    for entry in changes_arr {
        if entry.is_null() || !entry.is_object() {
            return Err(contract_err("each change entry must be an object."));
        }
        let e = entry.as_object().expect("invariant: change entry");
        if !json_is_integer(e.get("ordinal")) || json_as_i64(e.get("ordinal")).is_none_or(|n| n < 1)
        {
            return Err(contract_err(
                "change entry.ordinal must be a positive integer.",
            ));
        }
        match e.get("type").and_then(Value::as_str) {
            Some("inserted" | "deleted") => {}
            _ => {
                return Err(contract_err(
                    "change entry.type must be 'inserted' or 'deleted'.",
                ));
            }
        }
        if !is_string_field(e.get("author")) || !is_string_field(e.get("ts")) {
            return Err(contract_err("change entry needs string author and ts."));
        }
        match e.get("anchorId").and_then(Value::as_str) {
            Some(s) if !s.is_empty() => {}
            _ => {
                return Err(contract_err(
                    "change entry.anchorId must be a non-empty string.",
                ));
            }
        }
        if !is_string_field(e.get("snippet")) {
            return Err(contract_err("change entry.snippet must be a string."));
        }
    }
    let Some(tokens) = map.get("tokens") else {
        return Err(contract_err("tokens must be an array."));
    };
    let Some(tokens_arr) = tokens.as_array() else {
        return Err(contract_err("tokens must be an array."));
    };
    let mut seen_token_ids = HashSet::new();
    for entry in tokens_arr {
        if entry.is_null() || !entry.is_object() {
            return Err(contract_err("each token must be an object."));
        }
        let t = entry.as_object().expect("invariant: token object");
        let Some(id) = t
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        else {
            return Err(contract_err("token.id must be a non-empty string."));
        };
        if !seen_token_ids.insert(id.to_string()) {
            return Err(contract_err(format!("token.id '{id}' is not unique.")));
        }
        let Some(bundle) = t.get("bundle") else {
            return Err(contract_err("token.bundle must be an object."));
        };
        if bundle.is_null() || !bundle.is_object() {
            return Err(contract_err("token.bundle must be an object."));
        }
        let b = bundle.as_object().expect("invariant: bundle object");
        match b.get("selector").and_then(Value::as_str) {
            Some(s) if !s.is_empty() => {}
            _ => {
                return Err(contract_err(
                    "token.bundle.selector must be a non-empty string.",
                ));
            }
        }
        if b.contains_key("file") && !b.get("file").is_some_and(Value::is_null) {
            match b.get("file").and_then(Value::as_str) {
                Some(s) if !s.is_empty() => {}
                _ => {
                    return Err(contract_err(
                        "token.bundle.file must be a non-empty string when present.",
                    ));
                }
            }
            match b.get("diskHash").and_then(Value::as_str) {
                Some(s) if !s.is_empty() => {}
                _ => {
                    return Err(contract_err(
                        "token.bundle.diskHash must be a non-empty string when file is set.",
                    ));
                }
            }
        }
        if b.contains_key("via") && !b.get("via").is_some_and(Value::is_null) {
            let Some(via) = b.get("via") else {
                return Err(contract_err(
                    "token.bundle.via must be an object when present.",
                ));
            };
            if !via.is_object() {
                return Err(contract_err(
                    "token.bundle.via must be an object when present.",
                ));
            }
            let v = via.as_object().expect("invariant: via object");
            match v.get("file").and_then(Value::as_str) {
                Some(s) if !s.is_empty() => {}
                _ => {
                    return Err(contract_err(
                        "token.bundle.via.file must be a non-empty string.",
                    ));
                }
            }
            match v.get("selector").and_then(Value::as_str) {
                Some(s) if !s.is_empty() => {}
                _ => {
                    return Err(contract_err(
                        "token.bundle.via.selector must be a non-empty string.",
                    ));
                }
            }
        }
    }
    if let Some(diagnostics) = map.get("diagnostics") {
        let Some(arr) = diagnostics.as_array() else {
            return Err(contract_err("diagnostics must be an array."));
        };
        for d in arr {
            if d.is_null() || !d.is_object() {
                return Err(contract_err("each diagnostic must be an object."));
            }
            let diag = d.as_object().expect("invariant: diagnostic");
            if !is_string_field(diag.get("code")) || !is_string_field(diag.get("message")) {
                return Err(contract_err(
                    "each diagnostic needs string code and message.",
                ));
            }
        }
    } else {
        return Err(contract_err("diagnostics must be an array."));
    }
    if map.contains_key("warnings") {
        let Some(arr) = map.get("warnings").and_then(Value::as_array) else {
            return Err(contract_err(
                "warnings, when present, must be an array of strings.",
            ));
        };
        if arr.iter().any(|w| !w.is_string()) {
            return Err(contract_err("warnings must contain only strings."));
        }
    }

    // DL138 J3: leftover coords are ignored, not part of the contract.
    if let Some(tokens) = obj.get_mut("tokens").and_then(Value::as_array_mut) {
        for t in tokens {
            if let Some(b) = t.get_mut("bundle").and_then(Value::as_object_mut) {
                b.remove("coords");
                normalize_source_line(b.get_mut("line"), "token.bundle.line")?;
                if let Some(via) = b.get_mut("via").and_then(Value::as_object_mut) {
                    normalize_source_line(via.get_mut("line"), "token.bundle.via.line")?;
                }
            }
        }
    }

    serde_json::from_value(obj)
        .map_err(|e| contract_err(format!("Preview response failed to deserialize: {e}")))
}

#[derive(Clone, Debug, Default)]
pub struct LiveRenderOptions {
    pub file_path: Option<PathBuf>,
    pub layouts_dir: Option<PathBuf>,
    pub overlay_layouts_dir: Option<PathBuf>,
    pub system_layouts_dir: Option<PathBuf>,
    /// `.lq/cache/raster` for Magick figure PNGs (031). `None` → derive from cwd/state.
    pub raster_dir: Option<PathBuf>,
}

pub struct LiveHtml<T = Vec<LiveToken>, C = Vec<LiveChangeEntry>> {
    pub html: String,
    pub warnings: Vec<String>,
    pub diagnostics: Vec<LiveDiagnostic>,
    pub outline: Vec<LiveOutlineEntry>,
    pub navigate: LiveNavigate,
    pub changes: C,
    pub tokens: T,
}

// Ordinary pages stay on the caller's stack. Deep documents and child
// files can nest a whole flow renderer inside one paragraph. Reserve a
// larger stack for that render, keeping its non-Send state on one thread.
pub(crate) fn with_render_stack<T: Send>(
    ast: &Document,
    render: impl FnOnce() -> Result<T, PreviewError> + Send,
) -> Result<T, PreviewError> {
    if ast.source_depth <= 40 && !ast.includes_children {
        return render();
    }
    std::thread::scope(|scope| {
        let worker = std::thread::Builder::new()
            .stack_size(16 * 1024 * 1024)
            .spawn_scoped(scope, render)
            .map_err(|err| PreviewError::new("PREVIEW_ERROR",
                format!("Could not start a renderer for this document ({err}). Close unused applications and try again.")))?;
        worker
            .join()
            .unwrap_or_else(|err| std::panic::resume_unwind(err))
    })
}

pub fn render_live_html(
    ast: &Document,
    options: LiveRenderOptions,
) -> Result<LiveHtml, PreviewError> {
    with_render_stack(ast, || {
        render_html(
            ast,
            options,
            PreviewSourceOptions::default(),
            PreviewAssetOutput::Embedded,
        )
    })
}

#[derive(Default)]
pub(crate) struct PreviewSourceOptions {
    pub share_icons: bool,
    pub source_lines: bool,
    pub structure_recovered: bool,
}

/// Temporary render generations are siblings inside a single Preview root.
pub(crate) fn render_generation(name: &str) -> bool {
    name.strip_prefix("render-")
        .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric()))
}

pub(crate) enum PreviewAssetOutput<'a> {
    Embedded,
    Directory(&'a Path),
    Stream {
        dir: &'a Path,
        previous: Option<&'a str>,
        checks: &'a mut String,
        toolbar: Option<(&'a str, &'a mut Vec<ToolbarImage>)>,
        send: &'a mut dyn FnMut(&str),
    },
    LegacyCache(&'a Path),
}

fn render_html<T: From<PreviewTokens>, C: From<PreviewChanges>>(
    ast: &Document,
    options: LiveRenderOptions,
    source: PreviewSourceOptions,
    asset_output: PreviewAssetOutput<'_>,
) -> Result<LiveHtml<T, C>, PreviewError> {
    let (search_paths, system_layouts_dir) = if options.overlay_layouts_dir.is_none()
        && options.system_layouts_dir.is_none()
        && let Some(dir) = options.layouts_dir
    {
        (vec![dir.clone()], Some(dir))
    } else {
        let roots = resolve_layout_search_paths(&LayoutSearchOptions {
            overlay_layouts_dir: options.overlay_layouts_dir.clone(),
            system_layouts_dir: options.system_layouts_dir.clone(),
        });
        (roots.search_paths, Some(roots.system))
    };
    let loaded_layouts = load_layout_html(ast, &search_paths)?;
    let system_ref = system_layouts_dir.as_deref();
    let system_bind = bind_dir_from_layouts(system_ref);
    let user_layouts = get_lyx_user_layouts_dir(system_ref);
    let user_bind = bind_dir_from_layouts(user_layouts.as_deref());
    let (bindings, bind_warnings) = Bindings::load(system_bind.as_deref(), user_bind.as_deref());
    let mut warnings = Warnings::default();
    for message in loaded_layouts.warnings.into_iter().chain(bind_warnings) {
        warnings.add(message);
    }
    let body = find_body(ast);
    let master_branches = crate::text_utils::document_branches(ast);
    let system_docs = system_ref.map(|path| path.join("..").join("doc"));
    let query_index = crate::address::build_query_index(ast, ast.root());
    // A reference may be in an included file or a collapsed note.
    // Use the complete address index before expanding any item names.
    let reference_names = [
        "CommandInset ref",
        "CommandInset nameref",
        "CommandInset formatted",
        "CommandInset include",
        "CommandInset input",
    ]
    .iter()
    .any(|kind| query_index.has_inset(kind));
    let numbers = crate::counters::number_document(
        ast,
        &body,
        &loaded_layouts.numbering,
        &master_branches,
        options.file_path.as_deref(),
        system_docs.as_deref(),
        crate::counters::IncludeMode::Preview { reference_names },
    );
    let raster_dir = options.raster_dir.clone().or_else(|| {
        let cwd = options
            .file_path
            .as_deref()
            .and_then(|p| p.parent())
            .unwrap_or_else(|| Path::new("."));
        crate::paths::resolve_state_paths(cwd, None).map(|s| s.cache.join("raster"))
    });
    let mut icons = graphics::Icons::new(images_dir_from_layouts(system_ref), source.share_icons);
    let mut table = None;
    let (rasters, send, checks) = match asset_output {
        PreviewAssetOutput::Stream {
            dir,
            previous,
            checks,
            toolbar,
            send,
        } => {
            if let Some((keys, out)) = toolbar {
                icons.offer(keys);
                table = Some(out);
            }
            let mut rasters = graphics::RasterImages::new(raster_dir, Some(dir));
            if let Some(leaf) = previous {
                rasters.reuse_previous(leaf, checks);
            }
            (rasters, Some(send), Some(checks))
        }
        PreviewAssetOutput::Directory(dir) => (
            graphics::RasterImages::new(raster_dir, Some(dir)),
            None,
            None,
        ),
        PreviewAssetOutput::Embedded | PreviewAssetOutput::LegacyCache(_) => {
            let mut rasters = graphics::RasterImages::new(raster_dir, None);
            if let PreviewAssetOutput::LegacyCache(cache) = asset_output
                && let Some(document) = options.file_path.as_deref()
            {
                rasters.enable_legacy_output(cache, document);
            }
            (rasters, None, None)
        }
    };
    let mut ctx = RenderCtx {
        buffers: fragment::Buffers::default(),
        warnings,
        diagnostics: loaded_layouts.diagnostics,
        counters: crate::counters::CounterState::default(),
        in_title: false,
        in_wrap: false,
        in_nomencl: false,
        file_path: options.file_path.clone(),
        system_doc_dir: system_docs,
        icons,
        resources: resources::Resources::new(ast, system_layouts_dir),
        rasters,
        labels: labels::Labels::new(
            source.structure_recovered || crate::counters::requires_master(ast),
        ),
        bib: HashMap::new(),
        cited_keys: None,
        outline: Vec::new(),
        heading_rows: HashMap::new(),
        styles: styles::Styles::new(loaded_layouts.map, loaded_layouts.alignments),
        numbering: loaded_layouts.numbering,
        numbers,
        justify: mapping::document_justified(ast),
        bindings,
        math_cache: Default::default(),
        catalog: catalog::Catalog::default(),
        float_caption: None,
        extra_captions: HashMap::new(),
        longtable_number: None,
        float_number_stack: Vec::new(),
        float_stack: Vec::new(),
        float_list_entries: Vec::new(),
        nav_equations: Vec::new(),
        authors: crate::tracked_changes::document_authors(ast),
        changes: PreviewChanges::default(),
        tokens: PreviewTokens::default(),
        addresses: Default::default(),
        source_lines: source.source_lines,
        query_index,
        tok_seq: 0,
        current_layout: None,
        current_inset: None,
        foreign: None,
        named_ids: HashSet::new(),
        bibitem: 0,
        include_stack: options
            .file_path
            .as_ref()
            .and_then(|path| path.canonicalize().ok())
            .into_iter()
            .collect(),
        master_branches,
        master_settings: mapping::FileSettings::read(ast),
        crossrefs: references::Package::read(ast),
        quote_style: quotes::document_style(ast),
        par_indent: mapping::document_par_indent(ast),
        ast,
    };
    index::load_bibliography(&body, &mut ctx);
    index::index_document(&body, &mut ctx);
    let mut page = fragment::Page {
        buffer: format!("<article{}>", article_par_attrs(ast, ctx.par_indent)).into(),
        send,
    };
    let body_start = page.buffer.tail.len();
    flow::write_flow(&flow::flatten_flow(&ctx, &body), &mut ctx, None, &mut page);
    let mut html = ctx.rasters.finish(page.buffer.finish(), body_start);
    if let Some(checks) = checks {
        *checks = ctx.rasters.take_checks();
    }
    let images = ctx.icons.finish(&mut html);
    if let Some(out) = table {
        *out = images;
    }
    html.push_str("</article>");
    if let Some(send) = page.send {
        send(&html);
        html = String::new();
    }
    let navigate = index::build_navigate(ctx.float_list_entries, ctx.nav_equations, ctx.labels);
    Ok(LiveHtml {
        html,
        warnings: ctx.warnings.finish(),
        diagnostics: ctx.diagnostics,
        outline: ctx.outline,
        navigate,
        changes: ctx.changes.into(),
        tokens: ctx.tokens.into(),
    })
}

pub fn build_live_response(
    file_path: &Path,
    ast: &Document,
    text: &str,
    overlay_layouts_dir: Option<&Path>,
    system_layouts_dir: Option<&Path>,
    disk_hash: Option<&str>,
) -> Result<LiveRenderResult, PreviewError> {
    with_render_stack(ast, || {
        build_live_response_with_options(
            file_path,
            ast,
            text,
            disk_hash,
            LiveRenderOptions {
                overlay_layouts_dir: overlay_layouts_dir.map(Path::to_path_buf),
                system_layouts_dir: system_layouts_dir.map(Path::to_path_buf),
                ..Default::default()
            },
            PreviewSourceOptions::default(),
            PreviewAssetOutput::Embedded,
        )
    })
}

pub(crate) fn build_live_response_with_options<T: From<PreviewTokens>, C: From<PreviewChanges>>(
    file_path: &Path,
    ast: &Document,
    text: &str,
    disk_hash: Option<&str>,
    mut options: LiveRenderOptions,
    source: PreviewSourceOptions,
    asset_output: PreviewAssetOutput<'_>,
) -> Result<LiveRenderResult<T, C>, PreviewError> {
    let resolved = resolve_path(file_path);
    options.file_path = Some(resolved.clone());
    let hash = match disk_hash {
        Some(h) => h.to_string(),
        None => hash_file(&resolved).unwrap_or_else(|_| crate::cache::hash_text(text)),
    };
    let (line_ending, line_count) = source_lines(text);
    let rendered = render_html(ast, options, source, asset_output)?;
    let response = LivePreviewResponse {
        contract: LIVE_CONTRACT.into(),
        projection: LIVE_PROJECTION.into(),
        html: rendered.html,
        source: LiveSourceIdentity {
            path: resolved.to_string_lossy().into_owned(),
            hash_algorithm: LIVE_HASH_ALGORITHM.into(),
            hash_input: LIVE_HASH_INPUT.into(),
            disk_hash: hash,
            line_ending,
            line_count,
            fresh: true,
        },
        capabilities: LIVE_CAPABILITIES,
        diagnostics: rendered.diagnostics,
        outline: rendered.outline,
        navigate: rendered.navigate,
        changes: rendered.changes,
        tokens: rendered.tokens,
    };
    Ok(LiveRenderResult {
        response,
        warnings: rendered.warnings,
    })
}

pub(crate) struct ForeignInclude {
    depth: usize,
    settings: mapping::FileSettings,
    pub occurrence: std::rc::Rc<str>,
    pub master_line: Option<i32>,
    origin: std::rc::Rc<tokens::Origin>,
    pub source: std::sync::Arc<crate::counters::ChildSource>,
    pub numbers: std::sync::Arc<crate::counters::DocumentNumbers>,
}

#[derive(Clone, Debug)]
pub(crate) struct FloatListEntry {
    pub type_: String,
    pub number: String,
    pub text: String,
    pub id: String,
    pub line: Option<i32>,
    pub children: Option<Vec<FloatListEntry>>,
}

/// Preserve the order of the first occurrence without keeping two copies
/// of every message or scanning every preceding warning for a duplicate.
#[derive(Default)]
pub(crate) struct Warnings {
    positions: HashMap<String, usize>,
}

impl Warnings {
    fn add(&mut self, message: String) -> bool {
        let next = self.positions.len();
        *self.positions.entry(message).or_insert(next) == next
    }

    fn finish(self) -> Vec<String> {
        let mut result = vec![String::new(); self.positions.len()];
        for (message, position) in self.positions {
            result[position] = message;
        }
        result
    }
}

pub(crate) struct RenderCtx<'a> {
    buffers: fragment::Buffers,
    pub warnings: Warnings,
    pub diagnostics: Vec<LiveDiagnostic>,
    pub counters: crate::counters::CounterState,
    pub in_title: bool,
    pub in_wrap: bool,
    pub in_nomencl: bool,
    pub file_path: Option<PathBuf>,
    pub system_doc_dir: Option<PathBuf>,
    pub icons: graphics::Icons,
    resources: resources::Resources<'a>,
    pub rasters: graphics::RasterImages,
    labels: labels::Labels,
    pub bib: HashMap<String, Citation>,
    pub cited_keys: Option<HashSet<&'a str>>,
    pub outline: Vec<LiveOutlineEntry>,
    heading_rows: HashMap<NodeId, usize>,
    styles: styles::Styles,
    pub numbering: crate::schema::OutlineLayout,
    pub numbers: crate::counters::DocumentNumbers,
    pub justify: bool,
    pub bindings: Bindings,
    pub math_cache: crate::latex_math::MathCache,
    catalog: catalog::Catalog,
    /// Prefixes keyed by the actual caption in the innermost float.
    float_caption: Option<HashMap<NodeId, String>>,
    extra_captions: HashMap<NodeId, floats::ExtraCaption>,
    /// Number taken for the current multi-page table (LyX steps once per longtable).
    pub longtable_number: Option<String>,
    pub float_number_stack: Vec<String>,
    float_stack: Vec<floats::OpenFloat>,
    pub float_list_entries: Vec<FloatListEntry>,
    pub nav_equations: Vec<LiveNavEntry>,
    pub authors: HashMap<i32, String>,
    pub changes: PreviewChanges,
    pub tokens: PreviewTokens,
    addresses: crate::address::Addresses,
    source_lines: bool,
    pub query_index: crate::address::QueryIndex,
    pub tok_seq: u32,
    pub current_layout: Option<mapping::TokenOwner>,
    pub current_inset: Option<mapping::TokenOwner>,
    pub foreign: Option<ForeignInclude>,
    named_ids: HashSet<String>,
    pub bibitem: u32,
    pub include_stack: Vec<PathBuf>,
    master_settings: mapping::FileSettings,
    crossrefs: references::Package,
    quote_style: char,
    pub master_branches: HashMap<String, bool>,
    pub par_indent: bool,
    pub ast: &'a Document,
}

impl RenderCtx<'_> {
    fn inset_anchor(&self, kind: &str, node: NodeId) -> String {
        match &self.foreign {
            Some(child) => format!("{kind}-{}-{}", child.occurrence, node.index()),
            None => format!("{kind}-{}", node.index()),
        }
    }

    // The raw editor for this preview shows the master, including the input line.
    fn master_line(&self, node: NodeId) -> Option<i32> {
        if let Some(child) = &self.foreign {
            return child.master_line;
        }
        self.doc()
            .line(node)
            .and_then(|n| i32::try_from(n - 1).ok())
    }

    fn source_line(&self, node: NodeId) -> Option<u32> {
        self.source_lines.then(|| self.doc().line(node)).flatten()
    }

    pub(crate) fn number_at(&self, node: NodeId) -> Option<&crate::counters::NodeNumber> {
        self.document_numbers().get(&node)
    }

    pub(crate) fn document_numbers(&self) -> &crate::counters::DocumentNumbers {
        match &self.foreign {
            Some(foreign) => &foreign.numbers,
            None => &self.numbers,
        }
    }

    pub(crate) fn doc(&self) -> &Document {
        match &self.foreign {
            Some(f) => &f.source.doc,
            None => self.ast,
        }
    }

    fn settings(&self) -> mapping::FileSettings {
        self.foreign
            .as_ref()
            .map_or(self.master_settings, |f| f.settings)
    }

    pub(crate) fn branches(&self) -> &HashMap<String, bool> {
        match &self.foreign {
            Some(f) => &f.source.branches,
            None => &self.master_branches,
        }
    }
}

pub(crate) struct FlowItem {
    pub style: std::rc::Rc<styles::Style>,
    pub depth: i32,
    pub node: NodeId,
}

fn article_par_attrs(ast: &Document, indent: bool) -> String {
    if indent {
        match mapping::document_par_indent_css(ast) {
            Some(len) => {
                format!(r#" class="lyx-live" data-par-sep="indent" style="--par-indent: {len}""#)
            }
            None => r#" class="lyx-live" data-par-sep="indent""#.to_string(),
        }
    } else {
        r#" class="lyx-live" data-par-sep="skip""#.to_string()
    }
}

pub(crate) use crate::text_utils::find_body;

#[derive(Debug)]
struct LoadedLayoutHtml {
    map: HashMap<String, LayoutHtml>,
    alignments: HashMap<String, LayoutAlignment>,
    numbering: crate::schema::OutlineLayout,
    warnings: Vec<String>,
    diagnostics: Vec<LiveDiagnostic>,
}

fn load_layout_html(
    ast: &Document,
    search_paths: &[PathBuf],
) -> Result<LoadedLayoutHtml, PreviewError> {
    let ctx = extract_document_layout_context(ast);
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

    let mut warnings = Vec::new();
    let mut diagnostics = Vec::new();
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
    let modules: Vec<&str> = ctx.modules.iter().map(String::as_str).collect();
    let metadata = get_layout_render_metadata(load_name, search_paths, &modules, Some(&ctx.local));
    Ok(LoadedLayoutHtml {
        map: metadata.html,
        alignments: metadata.alignments,
        numbering: metadata.outline,
        warnings,
        diagnostics,
    })
}

fn resolve_path(file_path: &Path) -> PathBuf {
    std::path::absolute(file_path).unwrap_or_else(|_| file_path.to_path_buf())
}

fn contract_err(message: impl Into<String>) -> LiveContractError {
    LiveContractError {
        message: message.into(),
    }
}

fn normalize_source_line(value: Option<&mut Value>, field: &str) -> Result<(), LiveContractError> {
    let Some(value) = value else { return Ok(()) };
    let Some(line) = json_as_i64(Some(value))
        .and_then(|line| u32::try_from(line).ok())
        .filter(|&line| line > 0)
    else {
        return Err(contract_err(format!(
            "{field} must be an integer from 1 to 4,294,967,295."
        )));
    };
    *value = Value::from(line);
    Ok(())
}

fn is_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn json_is_integer(v: Option<&Value>) -> bool {
    let Some(Value::Number(n)) = v else {
        return false;
    };
    n.as_i64().is_some() || n.as_u64().is_some() || n.as_f64().is_some_and(|f| f.fract() == 0.0)
}

fn json_as_i64(v: Option<&Value>) -> Option<i64> {
    v.and_then(Value::as_i64)
        .or_else(|| {
            v.and_then(Value::as_u64)
                .and_then(|u| i64::try_from(u).ok())
        })
        .or_else(|| {
            v.and_then(Value::as_f64)
                .filter(|f| f.fract() == 0.0)
                .map(|f| f as i64)
        })
}

fn is_string_field(v: Option<&Value>) -> bool {
    v.is_some_and(Value::is_string)
}

fn check_cap(
    c: &serde_json::Map<String, Value>,
    key: &str,
    expected: bool,
) -> Result<(), LiveContractError> {
    if c.get(key) != Some(&Value::Bool(expected)) {
        return Err(contract_err(format!(
            "capabilities.{key} must be {expected} in this slice."
        )));
    }
    Ok(())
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
        let err = load_layout_html(&ast, &[]).unwrap_err();
        assert_eq!(err.code, "LAYOUT_NOT_FOUND");
        assert!(
            err.message.contains("no layout search paths"),
            "{}",
            err.message
        );
    }
}
