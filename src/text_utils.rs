//! Flat-model text walkers (Deno `text_utils.ts`).

use crate::ast::{Document, NodeId, Syntax};
use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::{ControlFlow, Range};

pub(crate) mod branches;
pub(crate) mod direct;
pub(crate) mod literal;
mod special;
pub(crate) use special::{push_display, special_char, special_char_spans};

/// LyX stores reference targets and citation keys as comma-separated lists.
pub(crate) fn split_keys(keys: &str) -> impl Iterator<Item = &str> {
    keys.split(',').map(str::trim).filter(|key| !key.is_empty())
}

/// A reference list can mix local and external labels. LyX stores
/// label@file pairs separately, with only the first @ acting as a separator.
pub(crate) fn external_references(filenames: &str) -> HashMap<&str, &str> {
    split_keys(filenames)
        .filter_map(|pair| pair.split_once('@'))
        .map(|(key, path)| (key.trim(), path.trim()))
        .filter(|(key, path)| !key.is_empty() && !path.is_empty())
        .collect()
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TextRegion {
    Deleted,
    Inserted,
    Current,
}

/// A flat marker replaces the local state. Its closer restores the
/// surrounding inset's change, if any.
pub(crate) fn advance_region(current: TextRegion, inherited: TextRegion, key: &str) -> TextRegion {
    match key {
        "change_inserted" => TextRegion::Inserted,
        "change_deleted" => TextRegion::Deleted,
        "change_unchanged" => inherited,
        _ => current,
    }
}

/// Read-only walks need the local marker and the change on the
/// enclosing inset. Counters distinguish a deleted formula from a
/// live formula inside a deleted float. Neither requires a copy of
/// the author's timestamp or the paragraph's font properties.
#[derive(Clone, Copy)]
pub(crate) struct ChangeContext {
    outer: TextRegion,
    local: TextRegion,
}

impl ChangeContext {
    pub const CURRENT: Self = Self::within(TextRegion::Current);

    pub const fn within(outer: TextRegion) -> Self {
        Self {
            outer,
            local: TextRegion::Current,
        }
    }

    pub fn enter(self) -> Self {
        Self::within(self.region())
    }

    pub fn advance(&mut self, key: &str) {
        self.local = advance_region(self.local, TextRegion::Current, key);
    }

    pub fn region(self) -> TextRegion {
        if self.local == TextRegion::Current {
            self.outer
        } else {
            self.local
        }
    }

    pub fn locally_deleted(self) -> bool {
        self.local == TextRegion::Deleted
    }

    pub fn deleted(self) -> bool {
        self.outer == TextRegion::Deleted || self.locally_deleted()
    }
}

pub fn invisible_inset_type(tag: &str, args: Option<&str>) -> Option<&'static str> {
    if tag != "inset" {
        return None;
    }
    match args.unwrap_or("").trim() {
        "Note Note" => Some("Note"),
        "Note Comment" => Some("Comment"),
        _ => None,
    }
}

pub fn is_invisible_inset(tag: &str, args: Option<&str>) -> bool {
    invisible_inset_type(tag, args).is_some()
}

pub(crate) fn args_match_selector(node_args: Option<&str>, arg: &str) -> bool {
    node_args
        .map(str::trim)
        .is_some_and(|args| args == arg || args.split(' ').next() == Some(arg))
}

/// Only direct header properties are document settings. Nested blocks such
/// as the LaTeX preamble contain their own language and commands.
pub(crate) fn header_value<'a>(doc: &'a Document, name: &str) -> Option<&'a str> {
    doc.children(crate::tracked_changes::get_header(doc)?)
        .iter()
        .find_map(|&id| match doc.kind(id) {
            Syntax::Property { key, value } if key == name => value,
            _ => None,
        })
}

pub(crate) fn document_branches(doc: &Document) -> HashMap<String, bool> {
    let Some(header) = crate::tracked_changes::get_header(doc) else {
        return HashMap::new();
    };
    doc.children(header)
        .iter()
        .filter_map(|&id| match doc.kind(id) {
            Syntax::Block {
                tag: "branch",
                args: Some(name),
                ..
            } => {
                let selected = doc.children(id).iter().any(|&child| {
                    matches!(
                        doc.kind(child),
                        Syntax::Property { key, value } if key == "selected"
                            && value.is_some_and(lyx_bool)
                    )
                });
                Some((name.trim().to_owned(), selected))
            }
            _ => None,
        })
        .collect()
}

pub(crate) fn lyx_bool(value: &str) -> bool {
    let value = value.trim();
    value == "1" || value.eq_ignore_ascii_case("true")
}

pub(crate) fn listing_param(params: &str, key: &str) -> String {
    let mut start = 0;
    let mut depth = 0usize;
    for (index, ch) in params
        .char_indices()
        .chain(std::iter::once((params.len(), ',')))
    {
        match ch {
            '{' => depth += 1,
            '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                let option = params[start..index].trim();
                if let Some((name, value)) = option.split_once('=')
                    && name.trim().eq_ignore_ascii_case(key)
                {
                    let value = value.trim();
                    return value
                        .strip_prefix('{')
                        .and_then(|inner| inner.strip_suffix('}'))
                        .unwrap_or(value)
                        .trim()
                        .to_owned();
                }
                start = index + 1;
            }
            _ => {}
        }
    }
    String::new()
}

pub(crate) fn is_non_output_inset(
    doc: &Document,
    node: NodeId,
    branches: &HashMap<String, bool>,
) -> bool {
    inset_args(doc, node).is_some_and(|name| hidden_inset(doc, node, name, branches))
}

pub(crate) fn hidden_inset(
    doc: &Document,
    node: NodeId,
    kind: &str,
    branches: &HashMap<String, bool>,
) -> bool {
    if let Some(name) = kind.strip_prefix("Branch ") {
        let selected = branches.get(name.trim()).copied().unwrap_or(false);
        let inverted = inset_param(doc, node, "inverted").is_some_and(lyx_bool);
        return selected == inverted;
    }
    is_invisible_inset("inset", Some(kind))
}

/// Links each hidden node to its closest non-output inset, including itself.
#[derive(Default)]
pub(crate) struct NonOutputIndex {
    closest: HashMap<NodeId, NodeId>,
    outer: HashMap<NodeId, NodeId>,
}

impl NonOutputIndex {
    pub(crate) fn new(doc: &Document, root: NodeId) -> Self {
        Self::with_branches(doc, root, &document_branches(doc))
    }

    pub(crate) fn with_branches(
        doc: &Document,
        root: NodeId,
        branches: &HashMap<String, bool>,
    ) -> Self {
        fn walk(
            doc: &Document,
            node: NodeId,
            boundary: Option<NodeId>,
            branches: &HashMap<String, bool>,
            index: &mut NonOutputIndex,
        ) {
            let data = doc.view(node);
            let hidden = data
                .kind
                .inset_args()
                .is_some_and(|name| hidden_inset(doc, node, name, branches));
            let boundary = index.record(node, boundary, hidden);
            for &child in data.children {
                walk(doc, child, boundary, branches, index);
            }
        }
        let mut index = Self::default();
        if doc.source_features().is_none_or(|f| f.hidden_candidates) {
            walk(doc, root, None, branches, &mut index);
        }
        index
    }

    /// Record the boundary in the same preorder pass as source addresses
    /// when the caller needs both. Return the context for the children.
    pub(crate) fn record(
        &mut self,
        node: NodeId,
        mut boundary: Option<NodeId>,
        hidden: bool,
    ) -> Option<NodeId> {
        if hidden {
            if let Some(outer) = boundary {
                self.outer.insert(node, outer);
            }
            boundary = Some(node);
        }
        if let Some(inset) = boundary {
            self.closest.insert(node, inset);
        }
        boundary
    }

    pub(crate) fn is_visible(&self, node: NodeId) -> bool {
        !self.closest.contains_key(&node)
    }

    pub(crate) fn enclosing(&self, node: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        std::iter::successors(self.closest.get(&node).copied(), |id| {
            self.outer.get(id).copied()
        })
    }
}

#[derive(Clone, Default)]
pub(crate) struct NonOutputScope<'a> {
    pub(crate) insets: Vec<&'a str>,
}

impl NonOutputScope<'_> {
    pub(crate) fn permits(
        &self,
        doc: &Document,
        visibility: &NonOutputIndex,
        node: NodeId,
    ) -> bool {
        visibility.enclosing(node).all(|inset| {
            let kind = inset_args(doc, inset);
            self.insets.iter().any(|arg| args_match_selector(kind, arg))
        })
    }
}

pub(crate) fn find_body(ast: &Document) -> Vec<NodeId> {
    let root_kids = ast.children(ast.root());
    let doc = root_kids.iter().copied().find(|&id| {
        matches!(
            ast.kind(id),
            Syntax::Block {
                tag: "document",
                ..
            }
        )
    });
    let search = doc.map(|id| ast.children(id)).unwrap_or(root_kids);
    if let Some(body) = search
        .iter()
        .copied()
        .find(|&id| matches!(ast.kind(id), Syntax::Block { tag: "body", .. }))
    {
        return ast.children(body).to_vec();
    }
    search.to_vec()
}

impl<'a> Syntax<'a> {
    pub(crate) fn inset_args(self) -> Option<&'a str> {
        match self {
            Syntax::Block {
                tag: "inset", args, ..
            } => Some(args.unwrap_or("").trim()),
            _ => None,
        }
    }
}

pub(crate) fn inset_args(doc: &Document, node: NodeId) -> Option<&str> {
    doc.kind(node).inset_args()
}

pub(crate) fn inset_kind(args: &str) -> &str {
    if args.split_whitespace().next() == Some("Formula") {
        "Formula"
    } else {
        args
    }
}

pub(crate) fn has_status_param(doc: &Document, inset: NodeId) -> bool {
    let Some(args) = inset_args(doc, inset) else {
        return false;
    };
    if inset_kind(args) == "Formula" {
        return false;
    }
    for &child in doc.children(inset) {
        match doc.kind(child) {
            Syntax::Block { .. } => break,
            Syntax::Text(text) => {
                let line = text.trim();
                if args == "ERT" && line.starts_with("\\begin_layout") {
                    break;
                }
                if matches!(line, "status open" | "status collapsed") {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

pub(crate) fn formula_source(doc: &Document, node: NodeId) -> Cow<'_, str> {
    formula_source_parts(doc, node, false).0
}

pub(crate) fn formula_source_parts(
    doc: &Document,
    node: NodeId,
    retain_spans: bool,
) -> (Cow<'_, str>, Vec<(Range<usize>, NodeId)>) {
    let args = inset_args(doc, node).unwrap_or("");
    let header = args
        .strip_prefix("FormulaMacro")
        .or_else(|| args.strip_prefix("Formula"))
        .unwrap_or("")
        .trim();

    // The usual one-line formula already lives in the inset header.
    // A single opaque body line can be borrowed in exactly the same way.
    let mut text = Cow::Borrowed(header);
    let mut spans = Vec::new();
    if retain_spans && !header.is_empty() {
        spans.push((0..header.len(), node));
    }
    let mut has_body = false;
    for &child in doc.children(node) {
        let kind = match doc.kind(child) {
            Syntax::Text(line) if !has_body => {
                let line = line.trim_start();
                if line.is_empty() {
                    continue;
                }
                Syntax::Text(line)
            }
            kind @ (Syntax::Text(_) | Syntax::Property { .. }) => kind,
            _ => continue,
        };
        if !text.is_empty() {
            text.to_mut().push('\n');
        }
        let start = text.len();
        match kind {
            Syntax::Text(line) if start == 0 => text = Cow::Borrowed(line),
            Syntax::Text(line) => text.to_mut().push_str(line),
            Syntax::Property { key, value } => {
                let out = text.to_mut();
                out.push('\\');
                out.push_str(key);
                if let Some(value) = value {
                    out.push(' ');
                    out.push_str(value);
                }
            }
            _ => unreachable!(),
        }
        has_body = true;
        if retain_spans && start < text.len() {
            spans.push((start..text.len(), child));
        }
    }
    // A trailing run can include empty physical lines. Drop their
    // locations as well, keeping separators outside the adjacent spans.
    if has_body {
        let end = text.trim_end().len();
        match &mut text {
            Cow::Borrowed(line) => *line = &line[..end],
            Cow::Owned(lines) => lines.truncate(end),
        }
        while spans.last().is_some_and(|(span, _)| span.start >= end) {
            spans.pop();
        }
        if let Some((span, _)) = spans.last_mut() {
            span.end = end;
        }
    }
    (text, spans)
}

pub(crate) fn tex_source_node_at(
    spans: &[(Range<usize>, NodeId)],
    offset: usize,
) -> Option<NodeId> {
    let index = spans.partition_point(|(span, _)| span.end <= offset);
    let (span, node) = spans.get(index)?;
    span.contains(&offset).then_some(*node)
}

pub(crate) fn is_paragraph_block(doc: &Document, node: NodeId) -> bool {
    matches!(doc.kind(node), Syntax::Block { tag, .. } if matches!(tag, "layout" | "deeper"))
}

pub(crate) fn separate_paragraph(
    out: &mut String,
    start: usize,
    is_paragraph: bool,
    after_paragraph: &mut bool,
) {
    if out[start..].trim().is_empty() {
        return;
    }
    if is_paragraph && *after_paragraph {
        let end = out[..start].trim_end().len();
        out.replace_range(end..start, "\n");
    }
    *after_paragraph = is_paragraph;
}

fn text_parameter<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let value = line.trim().strip_prefix(key)?;
    if !value.starts_with(char::is_whitespace) {
        return None;
    }
    let value = value.trim();
    Some(
        value
            .strip_prefix('"')
            .and_then(|v| v.strip_suffix('"'))
            .unwrap_or(value),
    )
}

/// Only the parameter prefix of an inset can contain settings. A blank
/// value also ends the lookup, even if a later line uses the same key.
pub(crate) fn inset_parameter<'a>(kind: Syntax<'a>, key: &str) -> ControlFlow<Option<&'a str>> {
    match kind {
        Syntax::Block { .. } => ControlFlow::Break(None),
        Syntax::Property { key: k, value } if k == key => ControlFlow::Break(value),
        Syntax::Text(text) if let Some(value) = text_parameter(text, key) => {
            ControlFlow::Break((!value.is_empty()).then_some(value))
        }
        _ => ControlFlow::Continue(()),
    }
}

pub(crate) fn inset_param<'a>(doc: &'a Document, node: NodeId, key: &str) -> Option<&'a str> {
    doc.children(node)
        .iter()
        .try_for_each(|&child| inset_parameter(doc.kind(child), key))
        .break_value()
        .flatten()
}

/// Each owner is searched independently. Insets contribute child paragraphs only.
pub(crate) fn visit_prose_owners(
    doc: &Document,
    target: NodeId,
    branches: &HashMap<String, bool>,
    mut visit: impl FnMut(NodeId),
) {
    fn walk(
        doc: &Document,
        node: NodeId,
        branches: &HashMap<String, bool>,
        visit: &mut dyn FnMut(NodeId),
    ) {
        for &child in doc.children(node) {
            match doc.kind(child) {
                Syntax::Block { tag, .. } => match tag {
                    "layout" => visit(child),
                    "deeper" => {}
                    "inset"
                        if !has_status_param(doc, child)
                            && !is_non_output_inset(doc, child, branches) => {}
                    _ => continue,
                },
                _ => continue,
            }
            walk(doc, child, branches, visit);
        }
    }

    if inset_args(doc, target).is_none() {
        visit(target);
    }
    walk(doc, target, branches, &mut visit);
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TraversalState {
    pub deleted_depth: i32,
    pub inserted_depth: i32,
    pub deleted_author: i32,
    pub deleted_ts: String,
    pub inserted_author: i32,
    pub inserted_ts: String,
    pub outer_deleted_depth: i32,
    pub outer_inserted_depth: i32,
    pub outer_deleted_author: i32,
    pub outer_deleted_ts: String,
    pub outer_inserted_author: i32,
    pub outer_inserted_ts: String,
    pub properties: HashMap<String, Option<String>>,
}

pub(crate) fn create_traversal_state() -> TraversalState {
    TraversalState {
        deleted_depth: 0,
        inserted_depth: 0,
        deleted_author: 0,
        deleted_ts: String::new(),
        inserted_author: 0,
        inserted_ts: String::new(),
        outer_deleted_depth: 0,
        outer_inserted_depth: 0,
        outer_deleted_author: 0,
        outer_deleted_ts: String::new(),
        outer_inserted_author: 0,
        outer_inserted_ts: String::new(),
        properties: HashMap::new(),
    }
}

pub(crate) fn clone_traversal_state(state: &TraversalState) -> TraversalState {
    state.clone()
}

pub(crate) fn traversal_region(state: &TraversalState) -> TextRegion {
    if state.deleted_depth > 0 {
        TextRegion::Deleted
    } else if state.inserted_depth > 0 {
        TextRegion::Inserted
    } else if state.outer_deleted_depth > 0 {
        TextRegion::Deleted
    } else if state.outer_inserted_depth > 0 {
        TextRegion::Inserted
    } else {
        TextRegion::Current
    }
}

pub(crate) fn traversal_change(state: &TraversalState) -> (i32, String) {
    if state.deleted_depth > 0 {
        (state.deleted_author, state.deleted_ts.clone())
    } else if state.inserted_depth > 0 {
        (state.inserted_author, state.inserted_ts.clone())
    } else if state.outer_deleted_depth > 0 {
        (state.outer_deleted_author, state.outer_deleted_ts.clone())
    } else if state.outer_inserted_depth > 0 {
        (state.outer_inserted_author, state.outer_inserted_ts.clone())
    } else {
        (0, String::new())
    }
}

pub(crate) fn enter_traversal_state(parent: &TraversalState) -> TraversalState {
    let mut child = create_traversal_state();
    let region = traversal_region(parent);
    let (author, ts) = traversal_change(parent);
    match region {
        TextRegion::Deleted => {
            child.outer_deleted_depth = 1;
            child.outer_deleted_author = author;
            child.outer_deleted_ts = ts;
        }
        TextRegion::Inserted => {
            child.outer_inserted_depth = 1;
            child.outer_inserted_author = author;
            child.outer_inserted_ts = ts;
        }
        TextRegion::Current => {}
    }
    child.properties = parent.properties.clone();
    child
}

pub(crate) fn change_fields(value: Option<&str>) -> (i32, &str) {
    let mut words = value.unwrap_or_default().split_whitespace();
    let author = words
        .next()
        .and_then(|s| s.parse().ok())
        .unwrap_or_default();
    (author, words.next().unwrap_or("0"))
}

pub(crate) fn advance_traversal_state(state: &mut TraversalState, key: &str, value: Option<&str>) {
    if key == "change_deleted" || key == "change_inserted" || key == "change_unchanged" {
        let previous_deleted_depth = state.deleted_depth;
        let previous_inserted_depth = state.inserted_depth;
        let (deleted_depth, inserted_depth) =
            advance_change_depths(key, previous_deleted_depth, previous_inserted_depth);
        state.deleted_depth = deleted_depth;
        state.inserted_depth = inserted_depth;

        if key == "change_deleted" {
            let (author, ts) = change_fields(value);
            state.deleted_author = author;
            state.deleted_ts = ts.to_string();
            state.inserted_author = 0;
            state.inserted_ts.clear();
        } else if key == "change_inserted" {
            let (author, ts) = change_fields(value);
            state.inserted_author = author;
            state.inserted_ts = ts.to_string();
            state.deleted_author = 0;
            state.deleted_ts.clear();
        } else {
            if previous_deleted_depth > 0 && state.deleted_depth == 0 {
                state.deleted_author = 0;
                state.deleted_ts.clear();
            }
            if previous_inserted_depth > 0 && state.inserted_depth == 0 {
                state.inserted_author = 0;
                state.inserted_ts.clear();
            }
        }
        return;
    }

    state
        .properties
        .insert(key.to_string(), value.map(str::to_string));
}

#[derive(Clone, Debug)]
pub struct TextSegment {
    pub child_index: usize,
    pub text: String,
    pub owner: Option<NodeId>,
    pub state: TraversalState,
}

pub fn advance_change_depths(key: &str, deleted_depth: i32, inserted_depth: i32) -> (i32, i32) {
    // Each LyX marker sets the active change for subsequent text in this paragraph.
    match key {
        "change_deleted" => (1, 0),
        "change_inserted" => (0, 1),
        "change_unchanged" => (0, 0),
        _ => (deleted_depth, inserted_depth),
    }
}

pub(crate) fn is_change_marker_key(key: &str) -> bool {
    key == "change_deleted" || key == "change_inserted" || key == "change_unchanged"
}

#[derive(Clone, Debug)]
pub struct ConcatOpts {
    pub recurse_layouts: bool,
    pub top_level_is_layout: bool,
    pub include_deleted: bool,
    pub inherited_state: Option<TraversalState>,
    pub skip_invisible_notes: bool,
}

impl Default for ConcatOpts {
    fn default() -> Self {
        Self {
            recurse_layouts: false,
            top_level_is_layout: true,
            include_deleted: false,
            inherited_state: None,
            skip_invisible_notes: false,
        }
    }
}

pub fn concatenate_text_nodes(
    doc: &Document,
    parent: NodeId,
    opts: &ConcatOpts,
) -> (Vec<TextSegment>, String) {
    let mut segments = Vec::new();
    let inherited = opts
        .inherited_state
        .clone()
        .unwrap_or_else(create_traversal_state);
    walk(
        doc,
        parent,
        opts.top_level_is_layout,
        &inherited,
        opts,
        &mut segments,
    );
    let full_text = segments.iter().map(|s| s.text.as_str()).collect::<String>();
    (segments, full_text)
}

fn walk(
    doc: &Document,
    list_owner: NodeId,
    collect_text: bool,
    inherited_state: &TraversalState,
    opts: &ConcatOpts,
    segments: &mut Vec<TextSegment>,
) {
    let ids = doc.children(list_owner);
    let mut state = enter_traversal_state(inherited_state);
    for (i, &id) in ids.iter().enumerate() {
        match doc.kind(id) {
            kind if let Some(text) = kind.prose_text() => {
                if collect_text
                    && (opts.include_deleted || traversal_region(&state) != TextRegion::Deleted)
                {
                    let segment_state = clone_traversal_state(&state);
                    segments.push(TextSegment {
                        child_index: i,
                        text: text.to_owned(),
                        owner: if opts.recurse_layouts {
                            Some(list_owner)
                        } else {
                            None
                        },
                        state: segment_state,
                    });
                }
            }
            Syntax::Property { key, value } => {
                advance_traversal_state(&mut state, key, value);
            }
            Syntax::Block { tag, args, .. } if opts.recurse_layouts => {
                if tag == "layout" {
                    walk(doc, id, true, &state, opts, segments);
                } else if tag == "inset" {
                    if opts.skip_invisible_notes && is_invisible_inset(tag, args) {
                        continue;
                    }
                    walk(doc, id, false, &state, opts, segments);
                }
            }
            _ => {}
        }
    }
}

pub fn map_pos_to_segment(segments: &[TextSegment], pos: usize) -> (usize, usize) {
    let mut remaining = pos;
    for (i, seg) in segments.iter().enumerate() {
        if remaining < seg.text.len() {
            return (i, remaining);
        }
        remaining -= seg.text.len();
    }
    let last = segments
        .last()
        .expect("invariant: map_pos_to_segment on non-empty segments");
    (segments.len() - 1, last.text.len())
}

pub(crate) const REJECTED_TEXT_HINT: &str = " The phrase exists in \\change_deleted text. Add ':change(deleted)' to the selector to target rejected text.";

pub(crate) fn rejected_text_contains(
    doc: &Document,
    owner: NodeId,
    needle: &str,
    inherited: Option<&TraversalState>,
) -> bool {
    let mut state = inherited.map_or_else(create_traversal_state, enter_traversal_state);
    let mut span = String::new();
    for &child in doc.children(owner) {
        match doc.kind(child) {
            kind if let Some(text) = kind.prose_text()
                && traversal_region(&state) == TextRegion::Deleted =>
            {
                span.push_str(text);
            }
            Syntax::Property { key, value } => {
                advance_traversal_state(&mut state, key, value);
            }
            _ => {
                if span.contains(needle) {
                    return true;
                }
                span.clear();
            }
        }
    }
    span.contains(needle)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse;
    use proptest::prelude::*;

    proptest! {
        #[test]
        fn address_and_scope_walks_preserve_each_enclosing_private_inset(
            choices in prop::collection::vec((any::<u8>(), 0..7usize), 1..80),
            reverse in any::<bool>(),
        ) {
            use crate::ast::{alloc_block, alloc_text};
            let mut doc = parse(
                "#LyX\n\\begin_document\n\\begin_header\n\\branch Draft\n\\selected 1\n\\end_branch\n\\end_header\n\\end_document",
                false,
            ).unwrap();
            let mut nodes = vec![doc.root()];
            let mut expected = vec![Vec::new()];
            let mut leaves = Vec::new();
            for (parent, choice) in choices {
                let at = usize::from(parent) % nodes.len();
                let (kind, private) = match choice {
                    0 => ("Note Note", true),
                    1 => ("Note Comment", true),
                    2 => ("Note Greyedout", false),
                    3 => ("Branch Draft", false),
                    4 => ("Branch Draft", true),
                    5 => ("Branch Missing", true),
                    _ => ("Foot", false),
                };
                let inset = alloc_block(&mut doc, "inset", Some(kind));
                if choice == 4 {
                    let inverted = alloc_text(&mut doc, "inverted 1");
                    doc.push_child(inset, inverted);
                }
                let layout = alloc_block(&mut doc, "layout", Some("Plain Layout"));
                let text = alloc_text(&mut doc, "word");
                doc.push_child(layout, text);
                doc.push_child(inset, layout);
                doc.push_child(nodes[at], inset);
                let mut path = expected[at].clone();
                if private {
                    path.insert(0, inset);
                }
                nodes.push(layout);
                expected.push(path);
                leaves.push((inset, layout, text));
            }
            if reverse {
                for &node in &nodes {
                    doc.node_mut(node).children.reverse();
                }
            }
            let addresses = crate::address::build_query_index(&doc, doc.root());
            let scope = NonOutputIndex::new(&doc, doc.root());
            for ((inset, layout, text), path) in leaves.into_iter().zip(&expected[1..]) {
                for node in [inset, layout, text] {
                    for index in [&scope, &addresses.visibility] {
                        prop_assert_eq!(index.is_visible(node), path.is_empty());
                        prop_assert!(index.enclosing(node).eq(path.iter().copied()));
                    }
                }
            }
        }

        #[test]
        fn nested_marker_visibility_matches_the_full_edit_state(
            actions in prop::collection::vec(0..8usize, 1..180),
        ) {
            let mut stack = Vec::new();
            let mut reader = ChangeContext::CURRENT;
            let mut editor = create_traversal_state();
            for event in actions {
                match event {
                    0 | 1 => {
                        let inner = enter_traversal_state(&editor);
                        stack.push((editor, reader));
                        editor = inner;
                        reader = reader.enter();
                    }
                    2 => {
                        if let Some(pair) = stack.pop() {
                            (editor, reader) = pair;
                        }
                    }
                    _ => {
                        let key = ["change_deleted", "change_inserted", "change_unchanged",
                            "family", "color"][event - 3];
                        advance_traversal_state(&mut editor, key, Some("3 123"));
                        reader.advance(key);
                    }
                }
                prop_assert_eq!(reader.region(), traversal_region(&editor));
                prop_assert_eq!(reader.locally_deleted(), editor.deleted_depth > 0);
                prop_assert_eq!(reader.deleted(), crate::counters::is_deleted(&editor));
            }
        }

        #[test]
        fn formula_bytes_keep_their_physical_owner_after_trimming(
            kind in prop::sample::select(vec!["Formula", "FormulaMacro"]),
            first in prop::sample::select(vec!["", " \t", "  f_{字}  ", "$x$", "\\begin{align}"]),
            lines in prop::collection::vec(
                prop::sample::select(vec![
                    ("", false),
                    (" ", false),
                    ("\t ", false),
                    ("  λΩ  ", false),
                    ("\\ref{λ}", false),
                    ("abc", false),
                    ("\u{a0}x\u{2003}", false),
                    ("label", true),
                    ("ref", true),
                    ("", true),
                ]),
                0..14,
            ),
            value in prop::sample::select(vec![None, Some(""), Some("   "), Some("{αβ} ")]),
        ) {
            use crate::ast::{alloc_block, alloc_prop, alloc_text};
            let mut doc = Document::new();
            let block = alloc_block(&mut doc, "inset", Some(&format!("{kind} {first}")));
            let mut physical = String::new();
            let mut owners = Vec::new();
            for (line, property) in lines {
                let (node, run) = if property {
                    let suffix = value.map(|s| format!(" {s}")).unwrap_or_default();
                    (
                        alloc_prop(&mut doc, line, value),
                        format!("\\{line}{suffix}"),
                    )
                } else {
                    (alloc_text(&mut doc, line), line.to_owned())
                };
                doc.push_child(block, node);
                physical.push_str(&run);
                physical.push('\n');
                owners.extend(std::iter::repeat_n(Some(node), run.len()));
                owners.push(None);
            }
            let mut expected = first.trim().to_owned();
            let mut map = vec![Some(block); expected.len()];
            let body = physical.trim();
            if !body.is_empty() {
                if !expected.is_empty() {
                    expected.push('\n');
                    map.push(None);
                }
                let from = physical.len() - physical.trim_start().len();
                expected.push_str(body);
                map.extend_from_slice(&owners[from..from + body.len()]);
            }
            let (source, spans) = formula_source_parts(&doc, block, true);
            prop_assert_eq!(&*source, expected.as_str());
            prop_assert_eq!(formula_source(&doc, block), expected);
            let actual: Vec<_> = (0..source.len())
                .map(|i| tex_source_node_at(&spans, i))
                .collect();
            prop_assert_eq!(actual, map);
            prop_assert_eq!(tex_source_node_at(&spans, source.len()), None);
        }

    }

    #[test]
    fn change_depths_zero_opposite() {
        assert_eq!(advance_change_depths("change_deleted", 0, 3), (1, 0));
        assert_eq!(advance_change_depths("change_inserted", 2, 0), (0, 1));
        assert_eq!(advance_change_depths("change_unchanged", 0, 1), (0, 0));
        assert_eq!(advance_change_depths("change_unchanged", 1, 0), (0, 0));
    }

    #[test]
    fn private_notes_only() {
        assert_eq!(
            invisible_inset_type("inset", Some("Note Note")),
            Some("Note")
        );
        assert_eq!(
            invisible_inset_type("inset", Some("Note Comment")),
            Some("Comment")
        );
        assert!(!is_invisible_inset("inset", Some("Note Greyedout")));
        assert!(!is_invisible_inset("layout", Some("Note Note")));
    }

    #[test]
    fn status_must_be_an_inset_parameter() {
        for (snippet, expected) in [
            (
                "\\begin_inset Float table\nwide false\n status open \n\\end_inset",
                true,
            ),
            (
                "\\begin_inset Flex Code\nstatus collapsed\n\\end_inset",
                true,
            ),
            (
                "\\begin_inset script superscript\n\\begin_layout Plain Layout\nstatus open\n\\end_layout\nstatus collapsed\n\\end_inset",
                false,
            ),
            ("\\begin_inset Formula\nstatus open\n\\end_inset", false),
            (
                "\\begin_inset ERT\n\\begin_layout Plain Layout\nstatus open\n\\end_layout\n\\end_inset",
                false,
            ),
            (
                "\\begin_inset ERT\nstatus collapsed\n\\begin_layout Plain Layout\nstatus open\n\\end_layout\n\\end_inset",
                true,
            ),
            ("\\begin_layout Standard\nstatus open\n\\end_layout", false),
        ] {
            let doc = parse(snippet, true).unwrap();
            assert_eq!(
                has_status_param(&doc, doc.children(doc.root())[0]),
                expected,
                "{snippet}"
            );
        }
    }

    #[test]
    fn concatenate_skips_deleted_by_default() {
        let src = "\\begin_layout Standard\nkeep\n\\change_deleted 1 1\ngone\n\\change_unchanged\nmore\n\\end_layout";
        let doc = parse(src, true).unwrap();
        let layout = doc.children(doc.root())[0];
        let (_segs, full) = concatenate_text_nodes(&doc, layout, &ConcatOpts::default());
        assert_eq!(full, "keepmore");
        let (_segs, all) = concatenate_text_nodes(
            &doc,
            layout,
            &ConcatOpts {
                include_deleted: true,
                ..ConcatOpts::default()
            },
        );
        assert_eq!(all, "keepgonemore");
    }
}
