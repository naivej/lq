//! Shared mutation CLI helpers (Deno `cli.ts` mutation preamble).

use super::common::{CliError, ParsedArgs, Sequence, print_json, push_warning};
use crate::ast::{Document, NodeId, NodeKind};
use crate::lyxserver::{RefreshMode, RefreshPreStep, refresh_post_step};
use crate::paths::{StatePaths, StateScope};
use crate::query::{group_non_output_scope, parse_selector, query};
use crate::registry::validate_inset_type;
use crate::serializer::SavedLines;
use crate::text_utils::{
    ConcatOpts, NonOutputIndex, NonOutputScope, TraversalState, args_match_selector,
    concatenate_text_nodes, direct_text_matches, inset_args,
};
use crate::tracked_changes::{self, AuthorError, extract_all_text, extract_children_text};
use crate::traversal::TraversalIndex;
use crate::undo::{SnapshotEntry, commit_mutation_with_lines};
use std::collections::HashMap;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

pub struct MutationEnv<'a> {
    pub file_path: &'a str,
    pub selector: Option<&'a str>,
    pub rest: &'a [String],
    pub flags: &'a ParsedArgs,
    pub state: &'a StatePaths,
    pub track_changes: bool,
    pub source_lines: bool,
    pub author_name: &'a str,
    pub refresh: RefreshMode,
    pub traversal: &'a TraversalIndex,
}

impl MutationEnv<'_> {
    // LyX properties are written directly, without a tracked change.
    pub fn content_tracking(
        &self,
        doc: &mut Document,
        nodes: &[NodeId],
    ) -> Result<Option<(i32, String)>, CliError> {
        if !self.track_changes
            || nodes
                .iter()
                .all(|&n| matches!(doc.node(n).kind, NodeKind::Property { .. }))
        {
            return Ok(None);
        }
        Ok(Some((self.resolve_author_id(doc)?, now_ts())))
    }

    pub fn resolve_author_id(&self, doc: &mut Document) -> Result<i32, CliError> {
        tracked_changes::resolve_author_id(doc, self.author_name)
            .map_err(|err| self.author_error(err))
    }

    pub fn author_error(&self, error: AuthorError) -> CliError {
        let name = self.author_name;
        let (code, problem) = match error {
            AuthorError::MissingHeader => {
                return CliError::new(
                    "TRACKING_HEADER_MISSING",
                    format!(
                        "{error} Restore the header or run 'lq init --track-changes off' to edit without tracking."
                    ),
                );
            }
            AuthorError::Ambiguous { .. } => (
                "AMBIGUOUS_AUTHOR",
                format!("{error} lq cannot tell which changes belong to you."),
            ),
            AuthorError::IdInUse { .. } | AuthorError::OrphanedChange(_) => (
                "AUTHOR_ID_COLLISION",
                format!("Cannot add '{name}' as an author. {error}"),
            ),
        };
        let example = if name == "Alex1" { "Alex2" } else { "Alex1" };
        let scope = if self.state.scope == StateScope::Global {
            " --global"
        } else {
            ""
        };
        CliError::new(
            code,
            format!(
                "{problem} Check the saved authors with lq read \"{}\" 'header property[author]'. \
For future edits, choose a distinct name, for example 'lq init --author-name {example}{scope}'. \
A new name does not give you access to earlier changes. \
You can also review and accept or reject the relevant changes in LyX, then save the document.",
                self.file_path
            ),
        )
    }
}

pub fn parse_refresh_mode(value: Option<&str>) -> RefreshMode {
    match value {
        Some("save-reload") => RefreshMode::SaveReload,
        Some("reload") => RefreshMode::Reload,
        Some("none") | None => RefreshMode::None,
        Some(_) => RefreshMode::Reload,
    }
}

pub fn now_ts() -> String {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs().to_string())
        .unwrap_or_else(|_| "0".into())
}

pub fn node_label(doc: &Document, node: NodeId) -> String {
    match &doc.node(node).kind {
        NodeKind::Block { tag, args, .. } => {
            format!("{tag}[{}]", args.as_deref().unwrap_or("").trim())
        }
        NodeKind::Property { key, .. } => format!("property[{key}]"),
        NodeKind::Text { .. } => "text".into(),
        NodeKind::Document => "document".into(),
    }
}

/// Extra bytes read past `max_len` so trimming leading/trailing spaces (e.g.
/// inline inset markers) and checking UTF-8 truncation still detect overflow.
const EXCERPT_OVERREAD_BYTES: usize = 4;

pub fn brief_text(doc: &Document, node: NodeId, max_len: usize) -> String {
    truncate_excerpt(
        &extract_all_text(doc, node, max_len + EXCERPT_OVERREAD_BYTES, false),
        max_len,
    )
}

pub fn brief_children_text(doc: &Document, children: &[NodeId], max_len: usize) -> String {
    truncate_excerpt(
        &extract_children_text(
            doc,
            children.iter().copied(),
            max_len + EXCERPT_OVERREAD_BYTES,
            false,
        ),
        max_len,
    )
}

fn truncate_excerpt(raw: &str, max_len: usize) -> String {
    let text = raw.trim();
    if text.len() <= max_len {
        text.to_string()
    } else {
        let end = text.floor_char_boundary(max_len);
        format!("{}...", &text[..end])
    }
}

pub fn validate_raw_insets(doc: &Document) -> Vec<String> {
    let mut warnings = Vec::new();
    fn walk(doc: &Document, nodes: &[NodeId], warnings: &mut Vec<String>) {
        for &id in nodes {
            if let NodeKind::Block {
                tag,
                args,
                is_begin_variant,
            } = &doc.node(id).kind
                && tag == "inset"
                && *is_begin_variant
                && let Some(w) = validate_inset_type(args.as_deref())
            {
                warnings.push(w);
            }
            if matches!(doc.node(id).kind, NodeKind::Block { .. }) {
                walk(doc, &doc.node(id).children, warnings);
            }
        }
    }
    walk(doc, &doc.node(doc.root()).children, &mut warnings);
    warnings
}

const HIDDEN_INSET_PATH_HINT: &str = " Name each enclosing hidden inset in the selector. Use 'inset[Branch <name>]' for inactive branches and ':note' for private notes.";

pub(crate) fn no_mutation_match(
    doc: &Document,
    env: &MutationEnv<'_>,
    action: &str,
    phrase: Option<&str>,
) -> CliError {
    let selector = env.selector.unwrap_or("");
    let phrase = phrase.filter(|phrase| !phrase.is_empty());
    if phrase.is_some() && query(doc, selector).is_ok_and(|nodes| !nodes.is_empty()) {
        return CliError::new(
            "NO_MATCH",
            format!(
                "The selector matched only content inside a non-output inset (a private note or an inactive branch).{HIDDEN_INSET_PATH_HINT}"
            ),
        );
    }
    let hint = phrase.and_then(|phrase| hidden_prose_hint(doc, env, phrase));
    CliError::new(
        "NO_MATCH",
        format!(
            "Selector matched no nodes to {action}. Run 'lq read {} \"{selector}\" --count' to verify or refine the selector.{}",
            env.file_path,
            hint.unwrap_or_default()
        ),
    )
}

pub(crate) fn hidden_prose_hint(
    doc: &Document,
    env: &MutationEnv<'_>,
    phrase: &str,
) -> Option<&'static str> {
    fn layout_has_phrase(
        doc: &Document,
        node: NodeId,
        phrase: &str,
        inherited: Option<&TraversalState>,
    ) -> bool {
        let opts = ConcatOpts {
            inherited_state: inherited.cloned(),
            ..ConcatOpts::default()
        };
        let (segments, full_text) = concatenate_text_nodes(doc, node, &opts);
        direct_text_matches(doc, node, &segments, &full_text, phrase, |_, _| true)
            .any(|(_, crossed)| !crossed)
    }
    fn walk(
        doc: &Document,
        node: NodeId,
        visibility: &NonOutputIndex,
        scopes: &[NonOutputScope<'_>],
        phrase: &str,
        traversal: &TraversalIndex,
        hidden: &mut (bool, bool),
    ) -> bool {
        let item = doc.node(node);
        if let NodeKind::Block { tag, .. } = &item.kind {
            if matches!(tag.as_str(), "header" | "preamble") {
                return false;
            }
            if tag == "layout" && layout_has_phrase(doc, node, phrase, traversal.get(&node)) {
                if scopes.iter().any(|s| s.permits(doc, visibility, node)) {
                    return true;
                }
                let mut missing_branch = false;
                let mut missing_note = false;
                for owner in visibility.enclosing(node) {
                    let kind = inset_args(doc, owner);
                    if !scopes
                        .iter()
                        .any(|s| s.insets.iter().any(|arg| args_match_selector(kind, arg)))
                    {
                        let kind = kind.unwrap_or("");
                        missing_branch |= kind.starts_with("Branch ");
                        missing_note |= kind.starts_with("Note ");
                    }
                }
                if !missing_branch && !missing_note {
                    for owner in visibility.enclosing(node) {
                        let kind = inset_args(doc, owner).unwrap_or("");
                        missing_branch |= kind.starts_with("Branch ");
                        missing_note |= kind.starts_with("Note ");
                    }
                }
                hidden.0 |= missing_branch;
                hidden.1 |= missing_note;
            }
        }
        item.children
            .iter()
            .any(|&child| walk(doc, child, visibility, scopes, phrase, traversal, hidden))
    }
    let parsed = parse_selector(env.selector.unwrap_or("")).ok()?;
    let scopes: Vec<_> = parsed.iter().map(|g| group_non_output_scope(g)).collect();
    let mut hidden = (false, false);
    if walk(
        doc,
        doc.root(),
        &NonOutputIndex::new(doc, doc.root()),
        &scopes,
        phrase,
        env.traversal,
        &mut hidden,
    ) {
        return None;
    }
    match hidden {
        (true, true) => Some(HIDDEN_INSET_PATH_HINT),
        (true, false) => Some(
            " The phrase exists only inside an inactive branch. Name each enclosing inactive branch in the selector with 'inset[Branch <name>]'.",
        ),
        (false, true) => Some(
            " The phrase exists only inside a private note (Note/Comment). Add ':note' to the selector to target note prose.",
        ),
        (false, false) => None,
    }
}

pub fn count_occurrences(text: &str, find_str: &str) -> usize {
    if find_str.is_empty() {
        return 0;
    }
    let mut count = 0;
    let mut pos = 0;
    while let Some(found) = text[pos..].find(find_str) {
        count += 1;
        pos += found + find_str.len();
    }
    count
}

pub fn is_core_node(doc: &Document, node: NodeId) -> bool {
    matches!(
        &doc.node(node).kind,
        NodeKind::Block { tag, .. } if tag == "body" || tag == "header" || tag == "document"
    )
}

pub fn blast_radius_warning(file_path: &str, selector: &str, n: usize) {
    if n > 1 {
        push_warning(format!(
            "Selector matches {n} nodes. If this is not intended, run 'lq read {file_path} \"{selector}\"' to inspect them, or 'lq undo {file_path}' to revert the last mutation."
        ));
    }
}

#[derive(serde::Serialize)]
struct Report<T> {
    #[serde(flatten)]
    summary: serde_json::Value,
    changes: T,
}

pub(super) fn report_edit(
    doc: &Document,
    nodes: &[NodeId],
    lines: Option<&SavedLines>,
    position: Option<&str>,
    summary: serde_json::Value,
) {
    #[derive(serde::Serialize)]
    struct Edit<'a> {
        label: String,
        text: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        line: Option<u32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        position: Option<&'a str>,
    }
    let changes = Sequence(nodes.iter().map(|&node| Edit {
        label: node_label(doc, node),
        text: brief_text(doc, node, 80),
        line: lines.and_then(|saved| saved.line(node)),
        position,
    }));
    print_json(Report { summary, changes });
}

pub(super) fn report_undo(
    labels: &[(NodeId, String)],
    lines: Option<&SavedLines>,
    method: &str,
    count: usize,
) {
    #[derive(serde::Serialize)]
    struct Reverted<'a> {
        label: &'a str,
        #[serde(skip_serializing_if = "Option::is_none")]
        line: Option<u32>,
    }
    let changes = Sequence(labels.iter().map(|(node, label)| Reverted {
        label,
        line: lines.and_then(|saved| saved.line(*node)),
    }));
    print_json(Report {
        summary: serde_json::json!({ "method": method, "undone_changes": count }),
        changes,
    });
}

pub(super) fn commit_and_refresh(
    doc: &Document,
    snaps: &[SnapshotEntry],
    env: &MutationEnv<'_>,
) -> Result<SavedLines, CliError> {
    let file_path = env.file_path;
    let (result, lines) = commit_mutation_with_lines(
        doc,
        Path::new(file_path),
        snaps,
        env.state,
        env.source_lines,
    )
    .map_err(|error| {
        CliError::new(
            "WRITE_ERROR",
            format!("Failed to write file: {error}. Check the file path and write permissions."),
        )
    })?;
    if !result.snapshot_ok {
        push_warning(format!(
            "The file was written, but its undo snapshot could not be saved. Check that '{}' is a writable directory before the next edit.",
            env.state.undo.display()
        ));
    }
    warn_refresh_post(file_path, env.refresh);
    Ok(lines)
}

pub fn warn_refresh_post(file_path: &str, mode: RefreshMode) {
    let Some(result) = refresh_post_step(file_path, mode) else {
        return;
    };
    let warning = if result.errored {
        format!(
            "LyX reported an error while switching to or reloading '{file_path}'. \
Select that document in LyX and run 'buffer-reload' to load the saved file."
        )
    } else if !result.sent {
        format!(
            "The reload command for '{file_path}' was not sent to LyX. \
Select that document in LyX and run 'buffer-reload' to load the saved file."
        )
    } else if !result.confirmed {
        format!(
            "LyX did not confirm the reload request for '{file_path}'. \
If LyX shows a reload or revert dialog, verify that it names this document before proceeding. \
Choose Cancel to keep unsaved edits, or Reload or Revert to discard them and load the saved file. \
If there is no dialog and the editor still shows the old text, select this document in LyX and run 'buffer-reload'."
        )
    } else {
        return;
    };
    push_warning(format!("The file was written successfully. {warning}"));
}

pub fn handle_refresh_pre(file_path: &str, mode: RefreshMode) -> Result<(), CliError> {
    if mode == RefreshMode::None {
        return Ok(());
    }
    let pre = crate::lyxserver::refresh_pre_step(file_path, mode);
    match pre {
        RefreshPreStep::Ok => Ok(()),
        RefreshPreStep::Disconnect => Err(CliError::new(
            "REFRESH_PRE_ERROR",
            "save-reload: Cannot connect to LyX or complete the document switch and send the save command.\n\
Open this document in LyX with LyXServer enabled (see 'lq help init'), then retry.",
        )),
        RefreshPreStep::Error => Err(CliError::new(
            "REFRESH_PRE_ERROR",
            "save-reload: LyX reported an error switching to or saving the document.\n\
Open the document in LyX and resolve any save errors, then retry this command.",
        )),
        RefreshPreStep::Unconfirmed => {
            push_warning(
                "save-reload: the save command was sent to LyX after it confirmed the document switch, \
but LyXServer returned no save confirmation. The edit will proceed. If this repeats, restart LyX.",
            );
            Ok(())
        }
    }
}

pub struct NodeContext {
    pub parent: NodeId,
    pub index: usize,
    pub ancestors: Vec<NodeId>,
}

pub fn find_node_context(doc: &Document, target: NodeId) -> Option<NodeContext> {
    fn walk(
        doc: &Document,
        owner: NodeId,
        ancestors: &[NodeId],
        target: NodeId,
    ) -> Option<NodeContext> {
        let kids = doc.node(owner).children.clone();
        for (i, &id) in kids.iter().enumerate() {
            if id == target {
                return Some(NodeContext {
                    parent: owner,
                    index: i,
                    ancestors: ancestors.to_vec(),
                });
            }
            if matches!(doc.node(id).kind, NodeKind::Block { .. }) {
                let mut next = ancestors.to_vec();
                next.push(id);
                if let Some(found) = walk(doc, id, &next, target) {
                    return Some(found);
                }
            }
        }
        None
    }
    walk(doc, doc.root(), &[], target)
}

pub fn block_tag(doc: &Document, id: NodeId) -> Option<&str> {
    match &doc.node(id).kind {
        NodeKind::Block { tag, .. } => Some(tag.as_str()),
        _ => None,
    }
}

pub fn block_args(doc: &Document, id: NodeId) -> Option<&str> {
    match &doc.node(id).kind {
        NodeKind::Block { args, .. } => args.as_deref(),
        _ => None,
    }
}

pub struct OpenRegion {
    pub key: String,
    pub author: i32,
    pub ts: String,
    pub opener: NodeId,
}

pub fn open_region_info(doc: &Document, parent: NodeId, index: usize) -> Option<OpenRegion> {
    let kids = &doc.node(parent).children;
    let mut deleted_depth = 0i32;
    let mut inserted_depth = 0i32;
    let mut deleted_info: Option<OpenRegion> = None;
    let mut inserted_info: Option<OpenRegion> = None;
    for &c in kids.iter().take(index) {
        let NodeKind::Property { key, value } = &doc.node(c).kind else {
            continue;
        };
        if !(crate::tracked_changes::is_change_opener(key)
            || crate::tracked_changes::is_change_closer(key))
        {
            continue;
        }
        let d = crate::text_utils::advance_change_depths(key, deleted_depth, inserted_depth);
        deleted_depth = d.0;
        inserted_depth = d.1;
        if key == "change_deleted" || key == "change_inserted" {
            let m = crate::tracked_changes::parse_change_marker(value.as_deref());
            let info = OpenRegion {
                key: key.clone(),
                author: m.author_id,
                ts: m.ts,
                opener: c,
            };
            if key == "change_deleted" {
                deleted_info = Some(info);
            } else {
                inserted_info = Some(info);
            }
        } else if key == "change_unchanged" {
            if inserted_depth == 0 {
                deleted_info = None;
            }
            if deleted_depth == 0 {
                inserted_info = None;
            }
        }
    }
    if deleted_depth > 0 {
        deleted_info
    } else if inserted_depth > 0 {
        inserted_info
    } else {
        None
    }
}

pub fn collect_text_parents(doc: &Document) -> HashMap<NodeId, (NodeId, usize)> {
    let mut map = HashMap::new();
    fn walk(doc: &Document, owner: NodeId, map: &mut HashMap<NodeId, (NodeId, usize)>) {
        for (i, &id) in doc.node(owner).children.iter().enumerate() {
            match &doc.node(id).kind {
                NodeKind::Text { .. } => {
                    map.insert(id, (owner, i));
                }
                NodeKind::Block { .. } => walk(doc, id, map),
                _ => {}
            }
        }
    }
    walk(doc, doc.root(), &mut map);
    map
}

pub(crate) use crate::ast::{alloc_block, alloc_prop, alloc_text};

pub fn set_text(doc: &mut Document, id: NodeId, text: &str) {
    doc.set_kind(
        id,
        NodeKind::Text {
            text: text.to_string(),
        },
    );
}

pub fn set_prop_value(doc: &mut Document, id: NodeId, key: &str, value: Option<&str>) {
    doc.set_kind(
        id,
        NodeKind::Property {
            key: key.to_string(),
            value: value.map(str::to_string),
        },
    );
}
