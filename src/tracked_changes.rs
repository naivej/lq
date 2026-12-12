//! Tracked-change machinery for LyX's flat change model (Deno `tracked_changes.ts`).

use crate::ast::{Document, NodeId, NodeKind};
use crate::query::ScopePredicate;
use crate::registry::is_inline_style_key;
use crate::text_utils::{
    ConcatOpts, TextRegion, TextSegment, TraversalState, advance_change_depths,
    advance_traversal_state, concatenate_text_nodes, create_traversal_state, direct_text_matches,
    enter_traversal_state, inset_args, inset_excerpt, is_paragraph_block, map_pos_to_segment,
    separate_paragraph, traversal_change, traversal_region,
};
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

pub fn is_change_opener(key: &str) -> bool {
    key == "change_deleted" || key == "change_inserted"
}

pub fn is_change_closer(key: &str) -> bool {
    key == "change_unchanged"
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangeMarker {
    pub author_id: i32,
    pub ts: String,
}

/// JS `parseInt(s, 10)` for a decimal prefix. `None` is JS `NaN`.
fn js_parse_int(s: &str) -> Option<i32> {
    let s = s.trim_start();
    if s.is_empty() {
        return None;
    }
    let bytes = s.as_bytes();
    let mut i = 0;
    if bytes[0] == b'+' || bytes[0] == b'-' {
        i = 1;
    }
    if i >= bytes.len() || !bytes[i].is_ascii_digit() {
        return None;
    }
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    s[..i].parse().ok()
}

fn js_int_gt(a: &str, b: &str) -> bool {
    match (js_parse_int(a), js_parse_int(b)) {
        (Some(x), Some(y)) => x > y,
        _ => false,
    }
}

pub fn parse_change_marker(value: Option<&str>) -> ChangeMarker {
    let parts: Vec<&str> = value.unwrap_or("").split(' ').collect();
    let author_id = js_parse_int(parts.first().copied().unwrap_or("")).unwrap_or(0);
    let ts = parts
        .get(1)
        .copied()
        .filter(|s| !s.is_empty())
        .unwrap_or("0")
        .to_string();
    ChangeMarker { author_id, ts }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RegionEnd {
    pub closer: Option<usize>,
    pub next_opener: Option<usize>,
}

pub fn scan_region_end(
    doc: &Document,
    children: &[NodeId],
    start: usize,
    marker_key: &str,
    terminate_at_different_type: bool,
) -> RegionEnd {
    if terminate_at_different_type {
        let open_id = children[start
            .checked_sub(1)
            .expect("invariant: scan_region_end start > 0 when terminate_at_different_type")];
        let open = match &doc.node(open_id).kind {
            NodeKind::Property { value, .. } => parse_change_marker(value.as_deref()),
            _ => ChangeMarker {
                author_id: 0,
                ts: "0".into(),
            },
        };
        for (j, &id) in children.iter().enumerate().skip(start) {
            let NodeKind::Property { key, value } = &doc.node(id).kind else {
                continue;
            };
            if is_change_opener(key) {
                let cand = parse_change_marker(value.as_deref());
                if key.as_str() != marker_key || cand.author_id != open.author_id {
                    return RegionEnd {
                        closer: None,
                        next_opener: Some(j),
                    };
                }
            } else if is_change_closer(key) {
                return RegionEnd {
                    closer: Some(j),
                    next_opener: None,
                };
            }
        }
        return RegionEnd {
            closer: None,
            next_opener: None,
        };
    }
    let mut depth = 1;
    for (j, &id) in children.iter().enumerate().skip(start) {
        let NodeKind::Property { key, .. } = &doc.node(id).kind else {
            continue;
        };
        if is_change_opener(key) {
            depth += 1;
        } else if is_change_closer(key) {
            depth -= 1;
            if depth == 0 {
                return RegionEnd {
                    closer: Some(j),
                    next_opener: None,
                };
            }
        }
    }
    RegionEnd {
        closer: None,
        next_opener: None,
    }
}

pub fn get_header(doc: &Document) -> Option<NodeId> {
    let document = doc.node(doc.root()).children.iter().copied().find(|&id| {
        matches!(
            &doc.node(id).kind,
            NodeKind::Block { tag, .. } if tag == "document"
        )
    })?;
    doc.node(document).children.iter().copied().find(|&id| {
        matches!(
            &doc.node(id).kind,
            NodeKind::Block { tag, .. } if tag == "header"
        )
    })
}

fn parse_author_line(value: &str) -> Option<(i32, Option<&str>)> {
    let is_space = |c: char| c.is_ascii_whitespace();
    let mut parts = value.splitn(2, is_space);
    let id = parts.next()?.parse().ok()?;
    let name = parts
        .next()
        .and_then(|rest| rest.trim_start_matches(is_space).strip_prefix('"'))
        .and_then(|rest| rest.split_once('"'))
        .filter(|(name, tail)| {
            !name.trim().is_empty()
                && (tail.is_empty() || tail.starts_with(is_space))
                // LyX saves an optional unquoted email. Another quote makes
                // this record indistinguishable from an older name with quotes.
                && !tail.contains('"')
        })
        .map(|(name, _)| name);
    Some((id, name))
}

fn author_records(doc: &Document, header: NodeId) -> impl Iterator<Item = (i32, Option<&str>)> {
    doc.node(header)
        .children
        .iter()
        .filter_map(|&id| match &doc.node(id).kind {
            NodeKind::Property { key, value } if key == "author" => {
                parse_author_line(value.as_deref()?)
            }
            _ => None,
        })
}

fn author_names(doc: &Document, header: NodeId) -> HashMap<i32, Option<&str>> {
    let mut authors = HashMap::new();
    for (id, name) in author_records(doc, header) {
        authors
            .entry(id)
            .and_modify(|previous| {
                if *previous != name {
                    *previous = None;
                }
            })
            .or_insert(name);
    }
    authors
}

pub(crate) fn document_authors(doc: &Document) -> HashMap<i32, String> {
    let Some(header) = get_header(doc) else {
        return HashMap::new();
    };
    author_names(doc, header)
        .into_iter()
        .filter_map(|(id, name)| Some((id, name?.to_owned())))
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AuthorError {
    MissingHeader,
    Ambiguous { name: String, ids: Vec<i32> },
    IdInUse { id: i32, name: Option<String> },
    OrphanedChange(i32),
}

impl fmt::Display for AuthorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingHeader => write!(
                f,
                "This document has no '\\begin_header' block to hold the author record."
            ),
            Self::Ambiguous { name, ids } => write!(
                f,
                "The name '{name}' matches author IDs {ids:?} in this document."
            ),
            Self::IdInUse {
                id,
                name: Some(owner),
            } => write!(
                f,
                "The generated author ID {id} already belongs to '{owner}' in this document."
            ),
            Self::IdInUse { id, name: None } => write!(
                f,
                "The generated author ID {id} has conflicting or unreadable author records in this document."
            ),
            Self::OrphanedChange(id) => write!(
                f,
                "The generated author ID {id} is already used by tracked changes with no author record in this document."
            ),
        }
    }
}

impl std::error::Error for AuthorError {}

/// A saved ID takes precedence over the ID a new author would receive.
/// Repeated records for one ID are already collapsed by `author_names`.
fn matching_author_id(
    authors: &HashMap<i32, Option<&str>>,
    author_name: &str,
) -> Result<Option<i32>, AuthorError> {
    let mut ids: Vec<_> = authors
        .iter()
        .filter_map(|(&id, &name)| (name == Some(author_name)).then_some(id))
        .collect();
    match ids.as_slice() {
        [] => Ok(None),
        [id] => Ok(Some(*id)),
        _ => {
            ids.sort_unstable();
            Err(AuthorError::Ambiguous {
                name: author_name.to_owned(),
                ids,
            })
        }
    }
}

/// Selective undo cannot infer ownership from a name hash.
pub(crate) fn saved_author_id(
    doc: &Document,
    author_name: &str,
) -> Result<Option<i32>, AuthorError> {
    let Some(header) = get_header(doc) else {
        return Ok(None);
    };
    matching_author_id(&author_names(doc, header), author_name)
}

/// LyX 2.5.1 Author.cpp computeHash(name, empty email). Fix the signed
/// UTF-8 byte convention used by LyX on Windows across all lq platforms.
fn lyx_author_id(name: &str) -> i32 {
    name.bytes().fold(5381_i32, |hash, byte| {
        hash.wrapping_mul(33).wrapping_add(i32::from(byte as i8))
    })
}

/// Resolve or register a tracked author. On error the document is unchanged.
pub fn resolve_author_id(doc: &mut Document, author_name: &str) -> Result<i32, AuthorError> {
    let (id, new_author_header) = prepare_author_id(doc, author_name)?;
    if let Some(header) = new_author_header {
        register_author(doc, header, id, author_name);
    }
    Ok(id)
}

/// Plan an identity before changing the document. Register it only if the edit is saved.
pub(crate) fn prepare_author_id(
    doc: &Document,
    author_name: &str,
) -> Result<(i32, Option<NodeId>), AuthorError> {
    let header = get_header(doc).ok_or(AuthorError::MissingHeader)?;
    let authors = author_names(doc, header);
    if let Some(id) = matching_author_id(&authors, author_name)? {
        return Ok((id, None));
    }

    let id = lyx_author_id(author_name);
    if let Some(&name) = authors.get(&id) {
        return Err(AuthorError::IdInUse {
            id,
            name: name.map(str::to_owned),
        });
    }
    // A missing author record does not make the IDs of old changes available.
    if change_uses_author(doc, doc.root(), id) {
        return Err(AuthorError::OrphanedChange(id));
    }
    Ok((id, Some(header)))
}

pub(crate) fn register_author(doc: &mut Document, header: NodeId, id: i32, name: &str) {
    let record = doc.alloc(NodeKind::Property {
        key: "author".into(),
        value: Some(format!("{id} \"{name}\"")),
    });
    doc.push_child(header, record);
}

fn change_uses_author(doc: &Document, parent: NodeId, author_id: i32) -> bool {
    let tabular = crate::table::is_tabular(doc, parent);
    doc.node(parent)
        .children
        .iter()
        .any(|&id| match &doc.node(id).kind {
            NodeKind::Block { .. } => change_uses_author(doc, id, author_id),
            NodeKind::Property { key, value } if is_change_opener(key) => {
                parse_change_marker(value.as_deref()).author_id == author_id
            }
            NodeKind::Text { text } if tabular && is_tabular_line_change_text(text) => {
                text.lines().any(|line| {
                    crate::table::parse_change_attr(line)
                        .is_some_and(|(_, author)| author == author_id)
                })
            }
            _ => false,
        })
}

pub fn ensure_tracking_changes_in_header(doc: &mut Document) {
    let Some(header) = get_header(doc) else {
        return;
    };
    let children = doc.node(header).children.clone();
    for id in children {
        if let NodeKind::Property { key, .. } = &doc.node(id).kind
            && key == "tracking_changes"
        {
            if let NodeKind::Property { value, .. } = &mut doc.node_mut(id).kind {
                *value = Some("true".into());
            }
            return;
        }
    }
    let prop = doc.alloc(NodeKind::Property {
        key: "tracking_changes".into(),
        value: Some("true".into()),
    });
    doc.push_child(header, prop);
}

fn property_json(key: &str, value: Option<&str>) -> Value {
    let mut m = Map::new();
    m.insert("type".into(), json!("property"));
    m.insert("key".into(), json!(key));
    if let Some(v) = value {
        m.insert("value".into(), json!(v));
    }
    Value::Object(m)
}

fn annotate_walk(doc: &Document, node: NodeId, state: &TraversalState) -> Value {
    match &doc.node(node).kind {
        NodeKind::Text { text } => {
            let mut m = Map::new();
            m.insert("type".into(), json!("text"));
            m.insert("text".into(), json!(text));
            if traversal_region(state) == TextRegion::Deleted {
                m.insert("changeStatus".into(), json!("deleted"));
            } else if traversal_region(state) == TextRegion::Inserted {
                m.insert("changeStatus".into(), json!("inserted"));
            }
            Value::Object(m)
        }
        NodeKind::Property { key, value } => property_json(key, value.as_deref()),
        NodeKind::Block {
            tag,
            args,
            is_begin_variant,
        } => {
            let tag = tag.clone();
            let args = args.clone();
            let is_begin_variant = *is_begin_variant;
            let children = annotate_children(doc, node, state);
            let mut m = Map::new();
            m.insert("type".into(), json!("block"));
            m.insert("tag".into(), json!(tag));
            if let Some(a) = args {
                m.insert("args".into(), json!(a));
            }
            m.insert("isBeginVariant".into(), json!(is_begin_variant));
            m.insert("children".into(), Value::Array(children));
            Value::Object(m)
        }
        NodeKind::Document => {
            let children = annotate_children(doc, node, state);
            let mut m = Map::new();
            m.insert("type".into(), json!("document"));
            m.insert("children".into(), Value::Array(children));
            Value::Object(m)
        }
    }
}

fn annotate_children(doc: &Document, node: NodeId, inherited: &TraversalState) -> Vec<Value> {
    let mut state = enter_traversal_state(inherited);
    let children_ids = doc.node(node).children.clone();
    let mut children = Vec::with_capacity(children_ids.len());
    for child in children_ids {
        children.push(annotate_walk(doc, child, &state));
        if let NodeKind::Property { key, value } = &doc.node(child).kind
            && (is_change_opener(key) || is_change_closer(key))
        {
            advance_traversal_state(&mut state, key, value.as_deref());
        }
    }
    children
}

pub(crate) fn annotate_changes_with_state(
    doc: &Document,
    root: NodeId,
    state: Option<&TraversalState>,
) -> Value {
    let default_state = create_traversal_state();
    annotate_walk(doc, root, state.unwrap_or(&default_state))
}

pub fn annotate_changes(doc: &Document, root: NodeId) -> Value {
    annotate_changes_with_state(doc, root, None)
}

pub fn annotate_changes_many(doc: &Document, nodes: &[NodeId]) -> Value {
    Value::Array(nodes.iter().map(|&n| annotate_changes(doc, n)).collect())
}

pub fn annotate_changes_in_place(
    doc: &Document,
    node: NodeId,
    mut deleted_depth: i32,
    mut inserted_depth: i32,
    out: &mut HashMap<NodeId, &'static str>,
) {
    match &doc.node(node).kind {
        NodeKind::Text { .. } => {
            if deleted_depth > 0 {
                out.insert(node, "deleted");
            } else if inserted_depth > 0 {
                out.insert(node, "inserted");
            }
        }
        NodeKind::Block { .. } => {
            let children = doc.node(node).children.clone();
            for child in children {
                annotate_changes_in_place(doc, child, deleted_depth, inserted_depth, out);
                if let NodeKind::Property { key, .. } = &doc.node(child).kind
                    && (is_change_opener(key) || is_change_closer(key))
                {
                    let depths = advance_change_depths(key, deleted_depth, inserted_depth);
                    deleted_depth = depths.0;
                    inserted_depth = depths.1;
                }
            }
        }
        _ => {}
    }
}

fn take_prefix(s: &str, max_len: usize) -> String {
    if s.len() <= max_len {
        s.to_string()
    } else {
        let mut end = max_len;
        while end > 0 && !s.is_char_boundary(end) {
            end -= 1;
        }
        s[..end].to_string()
    }
}

pub fn extract_all_text(doc: &Document, node: NodeId, max_len: usize, in_marker: bool) -> String {
    if max_len == 0 {
        return String::new();
    }
    match &doc.node(node).kind {
        NodeKind::Text { text } => take_prefix(text, max_len),
        NodeKind::Property { key, .. } => {
            if is_change_opener(key) {
                let close = if in_marker { "}" } else { "" };
                let open = format!("\\{key}{{");
                take_prefix(&(close.to_string() + &open), max_len)
            } else if is_change_closer(key) {
                if in_marker {
                    take_prefix("}", max_len)
                } else {
                    String::new()
                }
            } else {
                String::new()
            }
        }
        NodeKind::Block { .. } => match inset_args(doc, node) {
            Some(args) => inset_excerpt(doc, node, args, max_len, inset_prose),
            None => extract_children_text(
                doc,
                doc.node(node).children.iter().copied(),
                max_len,
                in_marker,
            ),
        },
        NodeKind::Document => String::new(),
    }
}

pub(crate) fn extract_children_text(
    doc: &Document,
    children: impl IntoIterator<Item = NodeId>,
    max_len: usize,
    in_marker: bool,
) -> String {
    let mut result = String::new();
    let mut after_paragraph = false;
    let mut marker_open = in_marker;
    for child in children {
        let remaining = max_len.saturating_sub(result.len());
        if remaining == 0 {
            break;
        }
        let start = result.len();
        let text = extract_all_text(doc, child, remaining, marker_open);
        let end = text.floor_char_boundary(text.len().min(remaining));
        result.push_str(&text[..end]);
        separate_paragraph(
            &mut result,
            start,
            is_paragraph_block(doc, child),
            &mut after_paragraph,
        );
        if result.len() > max_len {
            result.truncate(result.floor_char_boundary(max_len));
        }
        if let NodeKind::Property { key, .. } = &doc.node(child).kind {
            if is_change_opener(key) {
                marker_open = true;
            } else if is_change_closer(key) {
                marker_open = false;
            }
        }
    }
    if !in_marker && marker_open && result.len() < max_len {
        result.push('}');
    }
    result
}

fn inset_prose(doc: &Document, node: NodeId, max_len: usize) -> String {
    let layouts = doc
        .node(node)
        .children
        .iter()
        .copied()
        .filter(|&child| is_paragraph_block(doc, child));
    extract_children_text(doc, layouts, max_len, false)
}

/// True when a text node is a Tabular `<row>` / `<column>` line with `change=`.
pub(crate) fn is_tabular_line_change_text(text: &str) -> bool {
    text.lines().any(|line| {
        let t = line.trim_start();
        (t.starts_with("<row") || t.starts_with("<column")) && t.contains("change=\"")
    })
}

pub fn has_tracked_changes(doc: &Document, children: &[NodeId]) -> bool {
    for &c in children {
        match &doc.node(c).kind {
            NodeKind::Property { key, .. } if is_change_opener(key) => return true,
            NodeKind::Text { text } if is_tabular_line_change_text(text) => return true,
            NodeKind::Block { .. } if has_tracked_changes(doc, &doc.node(c).children) => {
                return true;
            }
            _ => {}
        }
    }
    false
}

pub fn has_direct_tracked_changes(doc: &Document, children: &[NodeId]) -> bool {
    children.iter().any(|&c| match &doc.node(c).kind {
        NodeKind::Property { key, .. } if is_change_opener(key) => true,
        NodeKind::Text { text } if is_tabular_line_change_text(text) => true,
        _ => false,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeKind {
    Inserted,
    Deleted,
}

impl ChangeKind {
    fn opener_key(self) -> &'static str {
        match self {
            Self::Inserted => "change_inserted",
            Self::Deleted => "change_deleted",
        }
    }
}

pub(crate) fn wrap_in_change_markers(
    doc: &mut Document,
    content: &[NodeId],
    kind: ChangeKind,
    author_id: i32,
    ts: &str,
) -> Vec<NodeId> {
    let mut out = Vec::with_capacity(content.len() + 2);
    out.push(doc.alloc(NodeKind::Property {
        key: kind.opener_key().into(),
        value: Some(format!("{author_id} {ts}")),
    }));
    out.extend_from_slice(content);
    out.push(doc.alloc(NodeKind::Property {
        key: "change_unchanged".into(),
        value: None,
    }));
    out
}

fn now_ts() -> String {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs().to_string())
        .unwrap_or_else(|_| "0".to_string())
}

pub fn flatten_nested_changes(doc: &mut Document, children: &[NodeId]) -> Vec<NodeId> {
    let children = children.to_vec();
    let mut result = Vec::new();
    let mut i = 0;
    while i < children.len() {
        let child = children[i];
        let opener_key = match &doc.node(child).kind {
            NodeKind::Property { key, .. } => Some(key.clone()),
            _ => None,
        };

        if opener_key.as_deref() == Some("change_deleted") {
            let scanned = scan_region_end(doc, &children, i + 1, "change_deleted", true);
            let (content, closer) = collect_region(&children, i + 1, scanned);
            result.push(child);
            result.extend_from_slice(&content);
            if let Some(closer) = closer {
                result.push(children[closer]);
                i = closer + 1;
            } else {
                i = i + 1 + content.len();
            }
            continue;
        }

        if opener_key.as_deref() == Some("change_inserted") {
            let outer = match &doc.node(child).kind {
                NodeKind::Property { value, .. } => parse_change_marker(value.as_deref()),
                _ => parse_change_marker(None),
            };
            let scanned = scan_region_end(doc, &children, i + 1, "change_inserted", true);
            let (content, end, closer) = collect_region_full(&children, i + 1, scanned);

            let mut segments: Vec<(i32, String, Vec<NodeId>)> = Vec::new();
            let mut outer_run: Vec<NodeId> = Vec::new();
            let mut outer_ts = outer.ts.clone();
            let mut k = 0;
            while k < content.len() {
                let n = content[k];
                let inner_opener = match &doc.node(n).kind {
                    NodeKind::Property { key, value } if is_change_opener(key) => {
                        Some((key.clone(), parse_change_marker(value.as_deref())))
                    }
                    _ => None,
                };
                if let Some((inner_key, inner)) = inner_opener {
                    let inner_scan = scan_region_end(doc, &content, k + 1, &inner_key, false);
                    let inner_end = inner_scan.closer.unwrap_or(content.len());
                    let inner_content: Vec<NodeId> = content[k + 1..inner_end].to_vec();
                    if inner_key == "change_inserted" {
                        if inner.author_id == outer.author_id {
                            if js_int_gt(&inner.ts, &outer_ts) {
                                outer_ts = inner.ts;
                            }
                            outer_run.extend(inner_content);
                        } else {
                            if !outer_run.is_empty() {
                                segments.push((
                                    outer.author_id,
                                    outer_ts.clone(),
                                    std::mem::take(&mut outer_run),
                                ));
                            }
                            segments.push((inner.author_id, inner.ts, inner_content));
                        }
                    }
                    k = inner_scan.closer.map(|c| c + 1).unwrap_or(content.len());
                } else {
                    outer_run.push(n);
                    k += 1;
                }
            }
            if !outer_run.is_empty() {
                segments.push((outer.author_id, outer_ts, outer_run));
            }

            for (author_id, ts, nodes) in segments {
                result.push(doc.alloc(NodeKind::Property {
                    key: "change_inserted".into(),
                    value: Some(format!("{author_id} {ts}")),
                }));
                result.extend(nodes);
            }
            if closer.is_some() || end == children.len() {
                result.push(doc.alloc(NodeKind::Property {
                    key: "change_unchanged".into(),
                    value: None,
                }));
            }
            i = closer.map(|c| c + 1).unwrap_or(end);
            continue;
        }

        result.push(child);
        i += 1;
    }
    result
}

fn collect_region(
    children: &[NodeId],
    start: usize,
    scanned: RegionEnd,
) -> (Vec<NodeId>, Option<usize>) {
    let (content, _end, closer) = collect_region_full(children, start, scanned);
    (content, closer)
}

fn collect_region_full(
    children: &[NodeId],
    start: usize,
    scanned: RegionEnd,
) -> (Vec<NodeId>, usize, Option<usize>) {
    let (end, closer) = if let Some(found) = scanned.closer {
        (found, Some(found))
    } else if let Some(next) = scanned.next_opener {
        (next, None)
    } else {
        (children.len(), None)
    };
    (children[start..end].to_vec(), end, closer)
}

pub fn wrap_with_tracking(
    doc: &mut Document,
    nodes: &[NodeId],
    kind: ChangeKind,
    author_id: i32,
    ts: Option<&str>,
) -> Vec<NodeId> {
    let tracking_ts = ts.map(str::to_string).unwrap_or_else(now_ts);
    let nodes = nodes.to_vec();
    let mut result = Vec::new();
    let mut text_buffer: Vec<NodeId> = Vec::new();

    for n in nodes {
        match &doc.node(n).kind {
            NodeKind::Text { .. } => {
                text_buffer.push(n);
            }
            NodeKind::Block { tag, .. } => {
                let tag = tag.clone();
                if !text_buffer.is_empty() {
                    result.extend(wrap_in_change_markers(
                        doc,
                        &text_buffer,
                        kind,
                        author_id,
                        &tracking_ts,
                    ));
                    text_buffer.clear();
                }
                if tag == "layout" {
                    let inner = doc.node(n).children.clone();
                    let wrapped =
                        wrap_with_tracking(doc, &inner, kind, author_id, Some(&tracking_ts));
                    doc.set_children(n, wrapped);
                    result.push(n);
                } else if tag == "inset" {
                    result.extend(wrap_in_change_markers(
                        doc,
                        &[n],
                        kind,
                        author_id,
                        &tracking_ts,
                    ));
                } else {
                    result.push(n);
                }
            }
            _ => {
                if !text_buffer.is_empty() {
                    result.extend(wrap_in_change_markers(
                        doc,
                        &text_buffer,
                        kind,
                        author_id,
                        &tracking_ts,
                    ));
                    text_buffer.clear();
                }
                result.push(n);
            }
        }
    }
    if !text_buffer.is_empty() {
        result.extend(wrap_in_change_markers(
            doc,
            &text_buffer,
            kind,
            author_id,
            &tracking_ts,
        ));
    }
    result
}

pub fn is_content_node(doc: &Document, n: NodeId) -> bool {
    match &doc.node(n).kind {
        NodeKind::Text { .. } => true,
        NodeKind::Block { tag, .. } => tag == "inset",
        _ => false,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RegionState {
    Current,
    Inserted { author: i32, ts: String },
    Deleted { author: i32, ts: String },
}

impl RegionState {
    pub(crate) fn from_marker(key: &str, value: Option<&str>) -> Option<Self> {
        if is_change_closer(key) {
            return Some(Self::Current);
        }
        if !is_change_opener(key) {
            return None;
        }
        let ChangeMarker {
            author_id: author,
            ts,
        } = parse_change_marker(value);
        Some(if key == "change_inserted" {
            Self::Inserted { author, ts }
        } else {
            Self::Deleted { author, ts }
        })
    }

    pub(crate) fn marker(&self, doc: &mut Document) -> NodeId {
        let (key, value) = match self {
            Self::Current => ("change_unchanged", None),
            Self::Inserted { author, ts } => ("change_inserted", Some(format!("{author} {ts}"))),
            Self::Deleted { author, ts } => ("change_deleted", Some(format!("{author} {ts}"))),
        };
        doc.alloc(NodeKind::Property {
            key: key.into(),
            value,
        })
    }

    pub(crate) fn is_deleted(&self) -> bool {
        matches!(self, Self::Deleted { .. })
    }
}

fn same_region(a: &RegionState, b: &RegionState) -> bool {
    match (a, b) {
        (RegionState::Current, RegionState::Current) => true,
        (RegionState::Inserted { author: a, .. }, RegionState::Inserted { author: b, .. }) => {
            a == b
        }
        (RegionState::Deleted { author: a, .. }, RegionState::Deleted { author: b, .. }) => a == b,
        _ => false,
    }
}

fn last_change(doc: &Document, children: &[NodeId]) -> Option<(NodeId, RegionState)> {
    children
        .iter()
        .rev()
        .find_map(|&child| match &doc.node(child).kind {
            NodeKind::Property { key, value } => {
                RegionState::from_marker(key, value.as_deref()).map(|state| (child, state))
            }
            _ => None,
        })
}

pub(crate) fn paragraph_break_marker(
    doc: &Document,
    layout: NodeId,
) -> Option<(NodeId, RegionState)> {
    let node = doc.node(layout);
    if matches!(&node.kind, NodeKind::Block { tag, .. } if tag == "layout") {
        return last_change(doc, &node.children)
            .filter(|(_, change)| *change != RegionState::Current);
    }
    None
}

pub(crate) fn paragraph_break_change(doc: &Document, layout: NodeId) -> Option<RegionState> {
    paragraph_break_marker(doc, layout).map(|(_, change)| change)
}

/// A layout's last change state also applies to its paragraph break in LyX.
pub(crate) fn restore_paragraph_break(
    doc: &mut Document,
    children: &mut Vec<NodeId>,
    change: &RegionState,
) {
    if last_change(doc, children).is_some_and(|(_, current)| same_region(&current, change)) {
        return;
    }
    let marker = change.marker(doc);
    if let Some(last) = children.last_mut()
        && matches!(&doc.node(*last).kind, NodeKind::Property { key, .. } if is_change_closer(key))
    {
        *last = marker;
    } else {
        children.push(marker);
    }
}

pub fn apply_tracked_delete_to_children(
    doc: &mut Document,
    children: &[NodeId],
    is_matched: impl Fn(&Document, NodeId) -> bool,
    deleter_id: i32,
    ts: &str,
    fold_properties: bool,
) -> Vec<NodeId> {
    let children = children.to_vec();
    if !children
        .iter()
        .any(|&n| is_content_node(doc, n) && is_matched(doc, n))
    {
        return children;
    }

    struct Item {
        state: RegionState,
        node: NodeId,
    }
    let mut items: Vec<Item> = Vec::new();
    let mut region_state = RegionState::Current;
    let mut pending_props: Vec<NodeId> = Vec::new();
    let mut last_state = RegionState::Current;

    fn push(items: &mut Vec<Item>, last_state: &mut RegionState, state: RegionState, node: NodeId) {
        last_state.clone_from(&state);
        items.push(Item { state, node });
    }
    fn flush_pending(
        items: &mut Vec<Item>,
        last_state: &mut RegionState,
        pending: &mut Vec<NodeId>,
        state: &RegionState,
    ) {
        for p in pending.drain(..) {
            last_state.clone_from(state);
            items.push(Item {
                state: state.clone(),
                node: p,
            });
        }
    }

    for child in children {
        if let NodeKind::Property { key, value } = &doc.node(child).kind {
            if is_change_opener(key) {
                let m = parse_change_marker(value.as_deref());
                region_state = if key == "change_inserted" {
                    RegionState::Inserted {
                        author: m.author_id,
                        ts: m.ts,
                    }
                } else {
                    RegionState::Deleted {
                        author: m.author_id,
                        ts: m.ts,
                    }
                };
                continue;
            }
            if is_change_closer(key) {
                region_state = RegionState::Current;
                continue;
            }
            if fold_properties {
                pending_props.push(child);
                continue;
            }
        }
        let is_content = is_content_node(doc, child);
        if is_content && is_matched(doc, child) {
            match region_state.clone() {
                RegionState::Current => {
                    let st = RegionState::Deleted {
                        author: deleter_id,
                        ts: ts.to_string(),
                    };
                    flush_pending(&mut items, &mut last_state, &mut pending_props, &st);
                    push(&mut items, &mut last_state, st, child);
                }
                RegionState::Inserted { author, .. } if author != deleter_id => {
                    let st = RegionState::Deleted {
                        author: deleter_id,
                        ts: ts.to_string(),
                    };
                    flush_pending(&mut items, &mut last_state, &mut pending_props, &st);
                    push(&mut items, &mut last_state, st, child);
                }
                RegionState::Inserted { .. } => {
                    let st = last_state.clone();
                    flush_pending(&mut items, &mut last_state, &mut pending_props, &st);
                }
                RegionState::Deleted { .. } => {
                    flush_pending(
                        &mut items,
                        &mut last_state,
                        &mut pending_props,
                        &region_state,
                    );
                    push(&mut items, &mut last_state, region_state.clone(), child);
                }
            }
        } else {
            flush_pending(
                &mut items,
                &mut last_state,
                &mut pending_props,
                &region_state,
            );
            push(&mut items, &mut last_state, region_state.clone(), child);
        }
    }
    let trailing = last_state.clone();
    flush_pending(&mut items, &mut last_state, &mut pending_props, &trailing);

    let mut runs: Vec<(RegionState, Vec<NodeId>)> = Vec::new();
    for item in items {
        if let Some(last) = runs.last_mut()
            && same_region(&last.0, &item.state)
        {
            last.1.push(item.node);
        } else {
            runs.push((item.state, vec![item.node]));
        }
    }

    let mut out = Vec::new();
    let mut prev = RegionState::Current;
    for (state, nodes) in runs {
        match &state {
            RegionState::Inserted { author, ts } => {
                out.push(doc.alloc(NodeKind::Property {
                    key: "change_inserted".into(),
                    value: Some(format!("{author} {ts}")),
                }));
            }
            RegionState::Deleted { author, ts } => {
                out.push(doc.alloc(NodeKind::Property {
                    key: "change_deleted".into(),
                    value: Some(format!("{author} {ts}")),
                }));
            }
            RegionState::Current if !matches!(prev, RegionState::Current) => {
                out.push(doc.alloc(NodeKind::Property {
                    key: "change_unchanged".into(),
                    value: None,
                }));
            }
            RegionState::Current => {}
        }
        out.extend(nodes);
        prev = state;
    }
    if matches!(region_state, RegionState::Current) && !matches!(prev, RegionState::Current) {
        out.push(doc.alloc(NodeKind::Property {
            key: "change_unchanged".into(),
            value: None,
        }));
    }
    out
}

pub fn has_layout_ancestor(doc: &Document, node: NodeId, root: NodeId) -> bool {
    fn walk(doc: &Document, list: &[NodeId], in_layout_text: bool, node: NodeId) -> Option<bool> {
        for &child in list {
            if child == node {
                if let NodeKind::Block { tag, .. } = &doc.node(child).kind {
                    return Some(tag == "layout");
                }
                return Some(in_layout_text);
            }
            if let NodeKind::Block { tag, .. } = &doc.node(child).kind {
                let next_in_layout = tag == "layout";
                let kids = doc.node(child).children.clone();
                if let Some(r) = walk(doc, &kids, next_in_layout, node) {
                    return Some(r);
                }
            }
        }
        None
    }
    walk(doc, &doc.node(root).children, false, node).unwrap_or(false)
}

pub(crate) struct TrimmedEdit<'a> {
    pub prefix_bytes: usize,
    pub old_mid: &'a str,
    pub new_mid: &'a str,
    pub suffix_bytes: usize,
}

pub(crate) fn trim_common_affixes<'a>(old: &'a str, new: &'a str) -> TrimmedEdit<'a> {
    let prefix_bytes = old
        .chars()
        .zip(new.chars())
        .take_while(|(a, b)| a == b)
        .map(|(c, _)| c.len_utf8())
        .sum();
    let suffix_bytes = old[prefix_bytes..]
        .chars()
        .rev()
        .zip(new[prefix_bytes..].chars().rev())
        .take_while(|(a, b)| a == b)
        .map(|(c, _)| c.len_utf8())
        .sum();
    TrimmedEdit {
        prefix_bytes,
        old_mid: &old[prefix_bytes..old.len() - suffix_bytes],
        new_mid: &new[prefix_bytes..new.len() - suffix_bytes],
        suffix_bytes,
    }
}

pub(crate) struct InsetPlacement {
    pub offset: usize,
    pub ambiguous: bool,
}

/// Map an inset's accepted-text offset into the new paragraph.
pub(crate) fn place_inset_in_rewrite(edit: &TrimmedEdit<'_>, offset: usize) -> InsetPlacement {
    let old_end = edit.prefix_bytes + edit.old_mid.len();
    let new_end = edit.prefix_bytes + edit.new_mid.len();
    let old_len = old_end + edit.suffix_bytes;
    let new_len = new_end + edit.suffix_bytes;
    let (offset, ambiguous) = if offset == 0 {
        (0, false)
    } else if offset == old_len {
        (new_len, false)
    } else if offset <= edit.prefix_bytes {
        (offset, false)
    } else if offset >= old_end {
        (new_end + (offset - old_end), false)
    } else {
        (new_len, true)
    };
    InsetPlacement { offset, ambiguous }
}

pub(crate) fn rewrite_layout_text(
    doc: &mut Document,
    layout: NodeId,
    new_text: &str,
    tracking: Option<(i32, &str)>,
    inherited: Option<&TraversalState>,
) -> (Vec<NodeId>, usize) {
    let opts = ConcatOpts {
        inherited_state: inherited.cloned(),
        ..ConcatOpts::default()
    };
    let (_, old_text) = concatenate_text_nodes(doc, layout, &opts);
    if old_text == new_text {
        return (doc.node(layout).children.clone(), 0);
    }
    let edit = trim_common_affixes(&old_text, new_text);
    let middle_start = edit.prefix_bytes;
    let middle_end = middle_start + edit.old_mid.len();
    let inserted = tracking.map_or(RegionState::Current, |(author, ts)| RegionState::Inserted {
        author,
        ts: ts.to_string(),
    });
    let mut replacement = (!edit.new_mid.is_empty()).then_some(edit.new_mid);
    let mut insert_replacement = |atoms: &mut Vec<Atom>| {
        if let Some(text) = replacement.take() {
            atoms.push(Atom::Text(text.to_string(), inserted.clone()));
        }
    };

    let mut offset = 0;
    let mut atoms = Vec::new();
    let mut moved = Vec::new();
    let mut moved_count = 0;
    let mut state = inherited.map_or_else(create_traversal_state, enter_traversal_state);
    for &child in &doc.node(layout).children {
        match &doc.node(child).kind {
            NodeKind::Property { key, value } => {
                advance_traversal_state(&mut state, key, value.as_deref());
                let obsolete_style = tracking.is_none()
                    && is_inline_style_key(key)
                    && edit.prefix_bytes == 0
                    && edit.suffix_bytes == 0
                    && traversal_region(&state) != TextRegion::Deleted;
                if !is_change_opener(key) && !is_change_closer(key) && !obsolete_style {
                    if tracking.is_none()
                        && is_inline_style_key(key)
                        && value.as_deref() == Some("default")
                        && matches!(
                            atoms.last(),
                            Some(Atom::Property(prev))
                                if matches!(&doc.node(*prev).kind, NodeKind::Property { key: prev_key, .. } if prev_key == key)
                        )
                    {
                        atoms.pop();
                    } else {
                        atoms.push(Atom::Property(child));
                    }
                }
            }
            NodeKind::Block { .. } => {
                let region = region_state(&state);
                if matches!(region, RegionState::Deleted { .. }) {
                    atoms.push(Atom::Existing(child, region));
                    continue;
                }
                let placement = place_inset_in_rewrite(&edit, offset);
                if placement.ambiguous {
                    moved.push(Atom::Existing(child, region));
                    moved_count += 1;
                    continue;
                }
                if placement.offset > middle_start {
                    insert_replacement(&mut atoms);
                }
                if offset != 0 && offset == old_text.len() {
                    atoms.append(&mut moved);
                }
                atoms.push(Atom::Existing(child, region));
            }
            NodeKind::Text { text } => {
                let region = region_state(&state);
                if matches!(region, RegionState::Deleted { .. }) || text.is_empty() {
                    atoms.push(Atom::Text(text.clone(), region));
                    continue;
                }
                let end = offset + text.len();
                let prefix_end = middle_start.clamp(offset, end);
                let suffix_start = middle_end.clamp(offset, end);
                if prefix_end > offset {
                    atoms.push(Atom::Text(
                        text[..prefix_end - offset].to_string(),
                        region.clone(),
                    ));
                }
                if let Some((author, ts)) = tracking
                    && prefix_end < suffix_start
                    && !matches!(region, RegionState::Inserted { author: owner, .. } if owner == author)
                {
                    atoms.push(Atom::Text(
                        text[prefix_end - offset..suffix_start - offset].to_string(),
                        RegionState::Deleted {
                            author,
                            ts: ts.to_string(),
                        },
                    ));
                }
                if suffix_start < end {
                    insert_replacement(&mut atoms);
                    atoms.push(Atom::Text(
                        text[suffix_start - offset..].to_string(),
                        region,
                    ));
                }
                offset = end;
            }
            NodeKind::Document => {}
        }
    }
    insert_replacement(&mut atoms);
    atoms.append(&mut moved);
    (write_atoms(doc, layout, atoms), moved_count)
}

struct EditSpan<'a> {
    start: usize,
    end: usize,
    start_child: usize,
    insert: &'a str,
}

fn range_touches_deleted(segments: &[TextSegment], start: usize, end: usize) -> bool {
    let mut offset = 0;
    segments.iter().any(|segment| {
        let next = offset + segment.text.len();
        let touches =
            next > start && offset < end && traversal_region(&segment.state) == TextRegion::Deleted;
        offset = next;
        touches
    })
}

#[derive(Clone, Debug)]
pub struct CrossNodeReplace {
    pub new_children: Vec<NodeId>,
    pub match_count: usize,
    pub crossed_inset_count: usize,
}

enum Atom {
    Text(String, RegionState),
    Existing(NodeId, RegionState),
    Property(NodeId),
}

fn region_state(state: &TraversalState) -> RegionState {
    let (author, ts) = traversal_change(state);
    match traversal_region(state) {
        TextRegion::Current => RegionState::Current,
        TextRegion::Deleted => RegionState::Deleted { author, ts },
        TextRegion::Inserted => RegionState::Inserted { author, ts },
    }
}

pub(crate) fn rewrite_tracked_text_node(
    doc: &mut Document,
    parent: NodeId,
    child_index: usize,
    new_value: &str,
    author_id: i32,
    ts: &str,
    inherited: Option<&TraversalState>,
) -> Vec<NodeId> {
    let opts = ConcatOpts {
        include_deleted: true,
        inherited_state: inherited.cloned(),
        ..ConcatOpts::default()
    };
    let (segments, _) = concatenate_text_nodes(doc, parent, &opts);
    let (position, segment) = segments
        .iter()
        .enumerate()
        .find(|(_, seg)| seg.child_index == child_index)
        .expect("direct text is present in its parent's segments");
    let offset: usize = segments[..position].iter().map(|seg| seg.text.len()).sum();
    let trimmed = trim_common_affixes(&segment.text, new_value);
    let (start, end, insert) = if traversal_region(&segment.state) == TextRegion::Deleted {
        (offset, offset + segment.text.len(), new_value)
    } else {
        (
            offset + trimmed.prefix_bytes,
            offset + segment.text.len() - trimmed.suffix_bytes,
            trimmed.new_mid,
        )
    };
    let edit = EditSpan {
        start,
        end,
        start_child: child_index,
        insert,
    };
    let inserted = RegionState::Inserted {
        author: author_id,
        ts: ts.to_string(),
    };
    let deleted = RegionState::Deleted {
        author: author_id,
        ts: ts.to_string(),
    };
    let atoms = replace_matched_text(
        doc,
        &doc.node(parent).children,
        &segments,
        &[edit],
        inherited,
        &inserted,
        &deleted,
    );
    write_atoms(doc, parent, atoms)
}

#[allow(clippy::too_many_arguments)] // Public editing interface.
pub fn apply_cross_node_replace(
    doc: &mut Document,
    parent: NodeId,
    find_str: &str,
    new_value: &str,
    tracked: bool,
    author_id: i32,
    ts: &str,
    scope: Option<&ScopePredicate>,
    inherited_state: Option<&TraversalState>,
) -> CrossNodeReplace {
    apply_cross_node_replace_in_selection(
        doc,
        parent,
        find_str,
        new_value,
        tracked,
        author_id,
        ts,
        scope,
        inherited_state,
        None,
    )
}

#[allow(clippy::too_many_arguments)] // The CLI can also restrict the matched text nodes.
pub(crate) fn apply_cross_node_replace_in_selection(
    doc: &mut Document,
    parent: NodeId,
    find_str: &str,
    new_value: &str,
    tracked: bool,
    author_id: i32,
    ts: &str,
    scope: Option<&ScopePredicate>,
    inherited_state: Option<&TraversalState>,
    selected_text: Option<&HashSet<NodeId>>,
) -> CrossNodeReplace {
    let include_deleted = scope.is_some_and(ScopePredicate::includes_deleted);
    let opts = ConcatOpts {
        include_deleted,
        inherited_state: inherited_state.cloned(),
        ..ConcatOpts::default()
    };
    let (segments, full_text) = concatenate_text_nodes(doc, parent, &opts);
    let mut edits = Vec::new();
    let mut crossed_inset_count = 0;
    let trimmed = trim_common_affixes(find_str, new_value);
    let in_scope = |start, end| {
        scope.is_none_or(|scope| scope.matches_span(&segments, start, end))
            && selected_text.is_none_or(|selected| {
                let (first, _) = map_pos_to_segment(&segments, start);
                let (last, _) = map_pos_to_segment(&segments, end - 1);
                let has_tracked_text = segments[first..=last]
                    .iter()
                    .any(|segment| traversal_region(&segment.state) != TextRegion::Current);
                has_tracked_text
                    && doc.node(parent).children
                        [segments[first].child_index..=segments[last].child_index]
                        .iter()
                        .all(|node| {
                            selected.contains(node)
                                || !matches!(&doc.node(*node).kind, NodeKind::Text { text } if !text.is_empty())
                        })
            })
    };
    for (span, crossed_block) in
        direct_text_matches(doc, parent, &segments, &full_text, find_str, in_scope)
    {
        if crossed_block {
            crossed_inset_count += 1;
            continue;
        }
        let touches_deleted =
            include_deleted && range_touches_deleted(&segments, span.start, span.end);
        let (start, end, insert) = if tracked && !touches_deleted && find_str != new_value {
            (
                span.start + trimmed.prefix_bytes,
                span.end - trimmed.suffix_bytes,
                trimmed.new_mid,
            )
        } else {
            (span.start, span.end, new_value)
        };
        // For an insertion after shared text, use that text's side of a formatting or inset boundary.
        let anchor = if start == end && start > span.start {
            start - 1
        } else {
            start
        };
        let (segment, _) = map_pos_to_segment(&segments, anchor);
        edits.push(EditSpan {
            start,
            end,
            start_child: segments[segment].child_index,
            insert,
        });
    }

    let children = doc.node(parent).children.clone();
    let match_count = edits.len();
    let new_children = if edits.is_empty() {
        children
    } else {
        let inserted = if tracked {
            RegionState::Inserted {
                author: author_id,
                ts: ts.to_string(),
            }
        } else {
            RegionState::Current
        };
        let deleted = RegionState::Deleted {
            author: author_id,
            ts: ts.to_string(),
        };
        let atoms = replace_matched_text(
            doc,
            &children,
            &segments,
            &edits,
            inherited_state,
            &inserted,
            &deleted,
        );
        write_atoms(doc, parent, atoms)
    };
    CrossNodeReplace {
        new_children,
        match_count,
        crossed_inset_count,
    }
}

fn replace_matched_text(
    doc: &Document,
    children: &[NodeId],
    segments: &[TextSegment],
    edits: &[EditSpan<'_>],
    inherited: Option<&TraversalState>,
    inserted: &RegionState,
    deleted: &RegionState,
) -> Vec<Atom> {
    let tracked = matches!(inserted, RegionState::Inserted { .. });
    let mut state = inherited.map_or_else(create_traversal_state, enter_traversal_state);
    let mut atoms = Vec::new();
    let mut offset = 0;
    let mut seg_idx = 0;
    let mut edit_idx = 0;
    for (i, &child) in children.iter().enumerate() {
        match &doc.node(child).kind {
            NodeKind::Property { key, value } if is_change_opener(key) || is_change_closer(key) => {
                advance_traversal_state(&mut state, key, value.as_deref());
            }
            NodeKind::Property { .. } => {
                let inside_edit = edits
                    .get(edit_idx)
                    .is_some_and(|e| e.start < offset && offset < e.end);
                if inside_edit {
                    // A property bordering skipped text can still affect its formatting.
                    let before = segments[seg_idx - 1].child_index;
                    let after = segments[seg_idx].child_index;
                    if !children[before + 1..after]
                        .iter()
                        .any(|&id| matches!(doc.node(id).kind, NodeKind::Text { .. }))
                    {
                        continue;
                    }
                }
                atoms.push(Atom::Property(child));
            }
            NodeKind::Block { .. } => atoms.push(Atom::Existing(child, region_state(&state))),
            NodeKind::Text { text } => {
                let original = region_state(&state);
                if !segments
                    .get(seg_idx)
                    .is_some_and(|seg| seg.child_index == i)
                {
                    atoms.push(Atom::Existing(child, original));
                    continue;
                }
                seg_idx += 1;
                let end = offset + text.len();
                if edits.get(edit_idx).is_none_or(|edit| edit.start_child > i) {
                    atoms.push(Atom::Existing(child, original));
                    offset = end;
                    continue;
                }
                let atom_start = atoms.len();
                let mut cursor = offset;
                while let Some(edit) = edits.get(edit_idx).filter(|edit| edit.start_child <= i) {
                    let from = edit.start.max(cursor);
                    if cursor < from {
                        atoms.push(Atom::Text(
                            text[cursor - offset..from - offset].to_string(),
                            original.clone(),
                        ));
                    }
                    if edit.start_child == i && !edit.insert.is_empty() {
                        let change = if tracked { inserted } else { &original };
                        atoms.push(Atom::Text(edit.insert.to_string(), change.clone()));
                    }
                    cursor = edit.end.min(end);
                    if tracked
                        && from < cursor
                        && !matches!((&original, inserted),
                            (RegionState::Inserted { author: old, .. }, RegionState::Inserted { author: new, .. })
                            if old == new)
                    {
                        let change = if matches!(original, RegionState::Deleted { .. }) {
                            &original
                        } else {
                            deleted
                        };
                        atoms.push(Atom::Text(
                            text[from - offset..cursor - offset].to_string(),
                            change.clone(),
                        ));
                    }
                    if edit.end > end {
                        break;
                    }
                    edit_idx += 1;
                }
                if cursor < end || text.is_empty() {
                    atoms.push(Atom::Text(
                        text[cursor - offset..].to_string(),
                        original.clone(),
                    ));
                }
                if !tracked && atoms.len() > atom_start + 1 {
                    // A parameter line or single prose run stays on one physical line.
                    let joined = atoms
                        .drain(atom_start..)
                        .map(|atom| match atom {
                            Atom::Text(text, _) => text,
                            _ => unreachable!("only text is emitted for a text node"),
                        })
                        .collect();
                    atoms.push(Atom::Text(joined, original));
                }
                offset = end;
            }
            NodeKind::Document => {}
        }
    }
    atoms
}

fn write_atoms(doc: &mut Document, parent: NodeId, atoms: Vec<Atom>) -> Vec<NodeId> {
    let mut result = Vec::new();
    let mut current = RegionState::Current;
    let mut opener = None;
    for atom in atoms {
        let (node, region) = match atom {
            Atom::Property(node) => {
                result.push(node);
                continue;
            }
            Atom::Text(text, _) if text.is_empty() => {
                result.push(doc.alloc(NodeKind::Text { text }));
                continue;
            }
            Atom::Text(text, state) => (doc.alloc(NodeKind::Text { text }), state),
            Atom::Existing(node, _) if matches!(&doc.node(node).kind, NodeKind::Text { text } if text.is_empty()) =>
            {
                result.push(node);
                continue;
            }
            Atom::Existing(node, state) => (node, state),
        };

        if let (
            RegionState::Inserted {
                author: previous,
                ts: old_ts,
            },
            RegionState::Inserted { author, ts },
        ) = (&current, &region)
            && previous == author
        {
            if js_int_gt(ts, old_ts)
                && let Some(marker) = opener
            {
                doc.node_mut(marker).kind = NodeKind::Property {
                    key: "change_inserted".into(),
                    value: Some(format!("{author} {ts}")),
                };
                current = region;
            }
        } else if current != region {
            let marker = region.marker(doc);
            result.push(marker);
            opener = Some(marker);
            current = region;
        }
        result.push(node);
    }
    if let Some(change) = paragraph_break_change(doc, parent) {
        if !same_region(&current, &change) {
            result.push(change.marker(doc));
        }
    } else if current != RegionState::Current {
        result.push(doc.alloc(NodeKind::Property {
            key: "change_unchanged".into(),
            value: None,
        }));
    }
    result
}
