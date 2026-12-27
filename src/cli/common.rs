//! Typed flags, JSON envelope, selector guards.

use crate::ast::{Document, NodeId};
use crate::parser::stream::{self, ScanError, Window};
use crate::parser::{ParseError, parse_saved};
use crate::paths::{StatePaths, TextReadError, read_text_file};
use crate::query::{Combinator, PseudoName, group_non_output_scope, parse_selector, query_groups};
use crate::schema::{LayoutSearchOptions, LayoutSearchResolved, resolve_layout_search_paths};
use crate::text_utils::{NonOutputIndex, NonOutputScope};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process;
use std::sync::{Arc, Mutex};

static WARNINGS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// CLI failure. `code` / `message` are the JSON envelope. `details` stays empty today.
#[must_use]
pub struct CliError {
    pub code: String,
    pub message: String,
    pub details: Map<String, Value>,
}

impl CliError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        let code = code.into();
        let message = message.into();
        debug_assert!(!code.trim().is_empty(), "CliError code must be non-empty");
        debug_assert!(
            !message.trim().is_empty(),
            "CliError message must be non-empty"
        );
        Self {
            code,
            message,
            details: Map::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Flag {
    Bool(bool),
    Str(String),
}

#[derive(Clone, Debug, Default)]
pub struct ParsedArgs {
    pub positional: Vec<String>,
    pub flags: HashMap<String, Flag>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layouts_dir: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track_changes: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_lines: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_cache_entries: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author_name: Option<String>,
}

pub(crate) fn author_name_problem(name: &str) -> Option<&'static str> {
    if name.trim().is_empty() {
        Some("must be a non-empty string")
    } else if name.contains(['"', '\r', '\n']) {
        Some("must be on one line and contain no double quotes")
    } else {
        None
    }
}

impl ParsedArgs {
    pub fn bool(&self, name: &str) -> bool {
        matches!(self.flags.get(name), Some(Flag::Bool(true)))
    }

    pub fn str(&self, name: &str) -> Option<&str> {
        match self.flags.get(name) {
            Some(Flag::Str(s)) => Some(s.as_str()),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub enum FlagKind {
    Switch,
    Value,
}

#[derive(Clone, Copy, Debug)]
pub struct FlagDef {
    pub name: &'static str,
    pub kind: FlagKind,
}

pub const INIT_SPEC: &[FlagDef] = &[
    FlagDef {
        name: "global",
        kind: FlagKind::Switch,
    },
    FlagDef {
        name: "layouts-dir",
        kind: FlagKind::Value,
    },
    FlagDef {
        name: "refresh",
        kind: FlagKind::Value,
    },
    FlagDef {
        name: "track-changes",
        kind: FlagKind::Value,
    },
    FlagDef {
        name: "source-lines",
        kind: FlagKind::Value,
    },
    FlagDef {
        name: "max-cache-entries",
        kind: FlagKind::Value,
    },
    FlagDef {
        name: "author-name",
        kind: FlagKind::Value,
    },
];

pub const DUMP_SPEC: &[FlagDef] = &[FlagDef {
    name: "depth",
    kind: FlagKind::Value,
}];

pub const OUTLINE_SPEC: &[FlagDef] = &[
    FlagDef {
        name: "lists",
        kind: FlagKind::Switch,
    },
    FlagDef {
        name: "nth",
        kind: FlagKind::Value,
    },
    FlagDef {
        name: "number",
        kind: FlagKind::Value,
    },
    FlagDef {
        name: "depth",
        kind: FlagKind::Value,
    },
    FlagDef {
        name: "filter",
        kind: FlagKind::Value,
    },
    FlagDef {
        name: "scope",
        kind: FlagKind::Value,
    },
];

pub const BIB_SPEC: &[FlagDef] = &[FlagDef {
    name: "search",
    kind: FlagKind::Value,
}];

pub const READ_SPEC: &[FlagDef] = &[
    FlagDef {
        name: "count",
        kind: FlagKind::Switch,
    },
    FlagDef {
        name: "text-only",
        kind: FlagKind::Switch,
    },
];

pub const FIND_SPEC: &[FlagDef] = &[
    FlagDef {
        name: "regex",
        kind: FlagKind::Switch,
    },
    FlagDef {
        name: "ignore-case",
        kind: FlagKind::Switch,
    },
    FlagDef {
        name: "word",
        kind: FlagKind::Switch,
    },
    FlagDef {
        name: "count",
        kind: FlagKind::Switch,
    },
    FlagDef {
        name: "scope",
        kind: FlagKind::Value,
    },
];

pub const SET_SPEC: &[FlagDef] = &[
    FlagDef {
        name: "replace-all",
        kind: FlagKind::Switch,
    },
    FlagDef {
        name: "find",
        kind: FlagKind::Value,
    },
];

pub const INSERT_SPEC: &[FlagDef] = &[
    FlagDef {
        name: "layout",
        kind: FlagKind::Value,
    },
    FlagDef {
        name: "text",
        kind: FlagKind::Value,
    },
    FlagDef {
        name: "raw-file",
        kind: FlagKind::Value,
    },
    FlagDef {
        name: "cite",
        kind: FlagKind::Value,
    },
    FlagDef {
        name: "cite-cmd",
        kind: FlagKind::Value,
    },
    FlagDef {
        name: "ref",
        kind: FlagKind::Value,
    },
    FlagDef {
        name: "ref-cmd",
        kind: FlagKind::Value,
    },
    FlagDef {
        name: "label",
        kind: FlagKind::Value,
    },
    FlagDef {
        name: "footnote",
        kind: FlagKind::Value,
    },
    FlagDef {
        name: "table",
        kind: FlagKind::Value,
    },
    FlagDef {
        name: "table-file",
        kind: FlagKind::Value,
    },
    FlagDef {
        name: "formula",
        kind: FlagKind::Value,
    },
];

pub const TABLE_SPEC: &[FlagDef] = &[
    FlagDef {
        name: "data",
        kind: FlagKind::Value,
    },
    FlagDef {
        name: "data-file",
        kind: FlagKind::Value,
    },
    FlagDef {
        name: "index",
        kind: FlagKind::Value,
    },
    FlagDef {
        name: "nth",
        kind: FlagKind::Value,
    },
    FlagDef {
        name: "number",
        kind: FlagKind::Value,
    },
    FlagDef {
        name: "scope",
        kind: FlagKind::Value,
    },
];

pub const EMPTY_SPEC: &[FlagDef] = &[];

fn lookup_kind(spec: &[FlagDef], name: &str) -> Option<FlagKind> {
    spec.iter().find(|d| d.name == name).map(|d| d.kind)
}

fn unknown_long_flag(command_name: &str, key: &str, peeked_value: Option<&str>) -> CliError {
    if command_name == "dump" && key == "toc" {
        return CliError::new(
            "INVALID_FLAG",
            "'--toc' moved to 'lq outline FILE'. Run 'lq outline --help'.",
        );
    }
    if command_name != "init" && INIT_ONLY_FLAGS.contains(&key) {
        if let Some(value) = peeked_value.filter(|v| !v.is_empty() && !v.starts_with("--")) {
            return CliError::new(
                "INVALID_FLAG",
                format!(
                    "--{key} is an 'init' flag, not a '{command_name}' flag. Change it with 'lq init --{key} {value}', then re-run this command."
                ),
            );
        }
        let placeholder = match key {
            "source-lines" | "track-changes" => "on|off",
            "refresh" => "<mode>",
            "author-name" => "<name>",
            "layouts-dir" => "<path>",
            "max-cache-entries" => "<n>",
            _ => "<value>",
        };
        return CliError::new(
            "INVALID_FLAG",
            format!(
                "--{key} is an 'init' flag, not a '{command_name}' flag. Change it with 'lq init --{key} {placeholder}', then re-run this command."
            ),
        );
    }
    CliError::new(
        "INVALID_FLAG",
        format!(
            "Unknown flag for '{command_name}': --{key}. Run 'lq {command_name} --help' to list valid flags."
        ),
    )
}

/// Typed flags (A-1 / A-3). Unknown `--name` does not consume the next token.
pub fn parse_typed(
    args: &[String],
    spec: &[FlagDef],
    command_name: &str,
) -> Result<ParsedArgs, CliError> {
    let mut out = ParsedArgs::default();
    for def in spec {
        if matches!(def.kind, FlagKind::Switch) {
            out.flags.insert(def.name.to_string(), Flag::Bool(false));
        }
    }
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if a == "--" {
            out.positional.extend_from_slice(&args[i + 1..]);
            break;
        }
        if let Some(rest) = a.strip_prefix("--") {
            if let Some((key, value)) = rest.split_once('=') {
                match lookup_kind(spec, key) {
                    Some(FlagKind::Switch) => {
                        return Err(CliError::new(
                            "INVALID_FLAG",
                            format!(
                                "'--{key}' does not take a value. Run 'lq {command_name} --help'."
                            ),
                        ));
                    }
                    Some(FlagKind::Value) => {
                        out.flags
                            .insert(key.to_string(), Flag::Str(value.to_string()));
                    }
                    None => return Err(unknown_long_flag(command_name, key, Some(value))),
                }
            } else {
                match lookup_kind(spec, rest) {
                    Some(FlagKind::Switch) => {
                        out.flags.insert(rest.to_string(), Flag::Bool(true));
                    }
                    Some(FlagKind::Value) => {
                        let next = args.get(i + 1);
                        if next.is_some_and(|n| !n.starts_with("--")) {
                            i += 1;
                            out.flags
                                .insert(rest.to_string(), Flag::Str(args[i].clone()));
                        } else {
                            return Err(CliError::new(
                                "INVALID_FLAG",
                                format!(
                                    "'--{rest}' requires a value. Run 'lq {command_name} --help'."
                                ),
                            ));
                        }
                    }
                    None => {
                        let peeked = args.get(i + 1).map(String::as_str);
                        return Err(unknown_long_flag(command_name, rest, peeked));
                    }
                }
            }
        } else {
            out.positional.push(a.clone());
        }
        i += 1;
    }
    Ok(out)
}

pub struct HelpScan {
    pub show_help: bool,
    pub rich: Option<String>,
    pub remainder: Vec<String>,
}

/// Pull `--help` / `-h` / `--rich` without treating other `--` tokens as unknown.
pub fn scan_help_flags(args: &[String]) -> Result<HelpScan, CliError> {
    let mut show_help = false;
    let mut rich = None;
    let mut remainder = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if a == "--" {
            remainder.extend_from_slice(&args[i..]);
            break;
        }
        if a == "--help" || a == "-h" {
            show_help = true;
        } else if a.starts_with("--help=") {
            return Err(CliError::new(
                "INVALID_FLAG",
                "'--help' does not take a value. Run 'lq --help'.",
            ));
        } else if let Some(value) = a.strip_prefix("--rich=") {
            rich = Some(value.to_string());
        } else if a == "--rich" {
            let next = args.get(i + 1);
            if next.is_some_and(|n| !n.starts_with("--")) {
                i += 1;
                rich = Some(args[i].clone());
            } else {
                return Err(CliError::new(
                    "INVALID_FLAG",
                    "'--rich' requires a value. Run 'lq --help'.",
                ));
            }
        } else {
            remainder.push(a.clone());
        }
        i += 1;
    }
    Ok(HelpScan {
        show_help,
        rich,
        remainder,
    })
}

pub fn reject_unexpected_args(
    positionals: &[String],
    skip: usize,
    command: &str,
) -> Result<(), CliError> {
    if let Some(token) = positionals.get(skip) {
        return Err(CliError::new(
            "INVALID_FLAG",
            format!("Unexpected argument '{token}' for '{command}'. Run 'lq {command} --help'."),
        ));
    }
    Ok(())
}

fn warnings_lock() -> std::sync::MutexGuard<'static, Vec<String>> {
    WARNINGS.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn push_warning(message: impl Into<String>) {
    warnings_lock().push(message.into());
}

fn take_warnings() -> Vec<String> {
    std::mem::take(&mut *warnings_lock())
}

fn clear_warnings() {
    warnings_lock().clear();
}

pub(super) fn with_line(mut object: Value, line: Option<u32>) -> Value {
    if let Some(line) = line {
        object["line"] = json!(line);
    }
    object
}

/// Build the result iterator at serialization time. Its per-pass state
/// need not be clonable or held in memory with a second array of results.
pub(super) struct Sequence<F>(pub F);

impl<I: Iterator<Item: Serialize>, F: Fn() -> I> Serialize for Sequence<F> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq((self.0)())
    }
}

#[derive(Serialize)]
struct Response<T> {
    #[serde(flatten)]
    data: T,
    warnings: Vec<String>,
}

pub fn print_json(data: impl Serialize) {
    write_response(|out| {
        serde_json::to_writer_pretty(
            out,
            &Response {
                data,
                warnings: take_warnings(),
            },
        )
    })
}

/// Preview's extension host consumes the response over a byte-capped pipe.
pub fn print_compact_json(data: impl Serialize) {
    write_response(|out| {
        serde_json::to_writer(
            out,
            &Response {
                data,
                warnings: take_warnings(),
            },
        )
    })
}

fn write_response(
    serialize: impl FnOnce(&mut BufWriter<io::StdoutLock<'_>>) -> serde_json::Result<()>,
) {
    let mut out = BufWriter::with_capacity(64 * 1024, io::stdout().lock());
    let result = serialize(&mut out)
        .map_err(io::Error::from)
        .and_then(|()| out.write_all(b"\n"))
        .and_then(|()| out.flush());
    check_output(result);
}

pub(super) fn write_preview_chunk(bytes: &[u8]) {
    check_output(io::stdout().lock().write_all(bytes));
}

fn check_output(result: io::Result<()>) {
    if let Err(error) = result {
        if error.kind() != io::ErrorKind::BrokenPipe {
            eprintln!(
                "Could not write lq output ({error}). Check the output destination and retry."
            );
        }
        process::exit(1);
    }
}

pub fn print_error(err: CliError) -> ! {
    clear_warnings();
    let mut obj = Map::new();
    obj.insert("code".into(), json!(err.code));
    obj.insert("message".into(), json!(err.message));
    let mut details = err.details;
    obj.append(&mut details);
    print_json(Value::Object(obj));
    process::exit(1);
}

pub(crate) const INIT_ONLY_FLAGS: &[&str] = &[
    "global",
    "layouts-dir",
    "refresh",
    "track-changes",
    "source-lines",
    "max-cache-entries",
    "author-name",
];

pub(super) fn scoped_nodes(
    doc: &Document,
    selector: &str,
    visibility: &NonOutputIndex,
) -> Result<HashSet<NodeId>, CliError> {
    fn collect(
        doc: &Document,
        node: NodeId,
        visibility: &NonOutputIndex,
        scope: &NonOutputScope<'_>,
        visited: &mut HashSet<NodeId>,
    ) {
        if scope.permits(doc, visibility, node) && visited.insert(node) {
            for &child in doc.children(node) {
                collect(doc, child, visibility, scope, visited);
            }
        }
    }

    assert_no_selector_mistakes(Some(selector))?;
    let invalid_selector =
        |e: crate::query::QueryError| CliError::new("INVALID_SELECTOR", e.message);
    let groups = parse_selector(selector).map_err(invalid_selector)?;
    let roots = query_groups(doc, &groups, visibility).map_err(invalid_selector)?;
    let mut selected = HashSet::new();
    for (group, roots) in groups.iter().zip(roots) {
        let scope = group_non_output_scope(group);
        let mut visited = HashSet::new();
        for root in roots {
            collect(doc, root, visibility, &scope, &mut visited);
        }
        selected.extend(visited);
    }
    Ok(selected)
}

pub fn assert_no_selector_mistakes(selector: Option<&str>) -> Result<(), CliError> {
    let Some(selector) = selector else {
        return Ok(());
    };
    let Ok(groups) = parse_selector(selector) else {
        return Ok(());
    };
    for group in groups {
        for part in group {
            if part
                .pseudos
                .iter()
                .any(|pseudo| pseudo.name == PseudoName::Until)
                && part.combinator != Some(Combinator::Sibling)
            {
                return Err(CliError::new(
                    "INVALID_SELECTOR",
                    ":until() has no effect here: it only bounds the target of a ~ sibling range. \
Move it after a ~ (e.g. 'layout[A] ~ layout[B]:until(layout[C])') or drop ':until'.",
                ));
            }
            if part.tag.as_deref() == Some("text")
                && part
                    .pseudos
                    .iter()
                    .any(|pseudo| pseudo.name == PseudoName::Contains)
            {
                return Err(CliError::new(
                    "INVALID_SELECTOR",
                    "text:contains(...) never matches — text nodes are not returned for :contains. \
Select the block instead (e.g. 'layout[Standard]:contains(foo)') or do content work \
with 'set --find' / 'insert split-after'.",
                ));
            }
        }
    }
    Ok(())
}

#[derive(Clone, Debug, Default)]
pub struct LoadedUserConfig {
    pub config: UserConfig,
    pub exists: bool,
    pub unreadable: bool,
}

pub fn load_user_config(state: &StatePaths) -> LoadedUserConfig {
    match fs::metadata(&state.config) {
        Ok(metadata) if metadata.is_file() => {}
        _ => {
            return LoadedUserConfig {
                config: UserConfig::default(),
                exists: false,
                unreadable: false,
            };
        }
    }
    match read_text_file(&state.config)
        .map_err(|_| std::io::Error::other("config unreadable"))
        .and_then(|text| serde_json::from_str::<UserConfig>(&text).map_err(std::io::Error::other))
    {
        Ok(config) => LoadedUserConfig {
            config,
            exists: true,
            unreadable: false,
        },
        Err(_) => LoadedUserConfig {
            config: UserConfig::default(),
            exists: true,
            unreadable: true,
        },
    }
}

pub fn resolve_document_layout_roots(config: &UserConfig) -> LayoutSearchResolved {
    resolve_layout_search_paths(&LayoutSearchOptions {
        overlay_layouts_dir: config.layouts_dir.as_ref().map(PathBuf::from),
        system_layouts_dir: None,
    })
}

pub struct LoadedLyx {
    pub ast: Document,
    pub text: Arc<String>,
    pub structure_recovered: bool,
}

/// Read a path as UTF-8. Missing/unreadable → `FILE_NOT_FOUND`. Existing but
/// not UTF-8 → `PARSE_ERROR` (intended deviation #3). Deno `readTextFile` is
/// lossy and then fails at the `#` header.
pub fn read_utf8_file(file_path: &str, missing_message: &str) -> Result<String, CliError> {
    read_text_file(Path::new(file_path)).map_err(|e| text_error(file_path, missing_message, e))
}

fn text_error(file_path: &str, missing_message: &str, error: TextReadError) -> CliError {
    match error {
        TextReadError::Io(_) => CliError::new("FILE_NOT_FOUND", missing_message),
        TextReadError::NotUtf8 => CliError::new(
            "PARSE_ERROR",
            format!("File exists but is not valid UTF-8: {file_path}"),
        ),
    }
}

/// A whole-file pass is cheaper for a small document. Keep a single read
/// for pipes too, since a query can need a second pass for branch metadata.
pub(super) fn visit_lyx_windows(
    file_path: &str,
    visibility: bool,
    accept: impl FnMut(Window<'_>) -> Result<(), ParseError>,
) -> Result<bool, CliError> {
    if !fs::metadata(file_path)
        .is_ok_and(|meta| meta.is_file() && meta.len() > stream::WINDOW_BYTES as u64)
    {
        return Ok(false);
    }
    let read_error = |error| {
        text_error(
            file_path,
            &format!("Could not read file: {file_path}"),
            error,
        )
    };
    let input = fs::File::open(file_path).map_err(|error| read_error(TextReadError::Io(error)))?;
    let needs_index =
        |text: &str| visibility && crate::text_utils::branches::HiddenInsets::needs_index(text);
    stream::windows(input, stream::WINDOW_BYTES, needs_index, accept).map_err(|error| match error {
        ScanError::Read(e) => read_error(e),
        ScanError::Parse(e) => CliError::new("PARSE_ERROR", e.message),
    })
}

pub(super) fn read_payload<'a>(
    flags: &'a ParsedArgs,
    inline: &str,
    file: &str,
) -> Result<Option<Cow<'a, str>>, CliError> {
    match (flags.str(inline), flags.str(file)) {
        (Some(_), Some(_)) => Err(CliError::new(
            "FLAG_CONFLICT",
            format!("Use either --{inline} or --{file}."),
        )),
        (Some(value), None) => Ok(Some(Cow::Borrowed(value))),
        (None, Some("-")) => std::io::read_to_string(std::io::stdin().lock())
            .map(|text| Some(Cow::Owned(text)))
            .map_err(|error| {
                CliError::new(
                    "INVALID_DATA",
                    format!("Could not read UTF-8 JSON from stdin ({error}). Pipe a UTF-8 JSON payload or pass its file path to --{file}."),
                )
            }),
        (None, Some(path)) => read_utf8_file(
            path, &format!("Could not read --{file} '{path}'. Check the file path and read permissions."),
        ).map(|text| Some(Cow::Owned(text))).map_err(|mut error| {
            if error.code == "PARSE_ERROR" {
                error.message.push_str(" Save the payload as UTF-8 and retry.");
            }
            error
        }),
        (None, None) => Ok(None),
    }
}

pub(super) fn read_lyx_source(file_path: &str) -> Result<String, CliError> {
    read_utf8_file(file_path, &format!("Could not read file: {file_path}"))
}

pub fn load_lyx_full(file_path: &str, recover_structure: bool) -> Result<LoadedLyx, CliError> {
    let text = Arc::new(read_lyx_source(file_path)?);
    let parsed = parse_saved(Arc::clone(&text), recover_structure)
        .map_err(|error| CliError::new("PARSE_ERROR", error.message))?;
    Ok(LoadedLyx {
        structure_recovered: parsed.structure_recovered(),
        ast: parsed.document,
        text,
    })
}
