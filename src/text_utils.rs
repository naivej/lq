//! Flat-model text walkers (Deno `text_utils.ts`).

use crate::ast::{Document, NodeId, NodeKind};
use std::collections::HashMap;
use std::ops::Range;

/// LyX stores reference targets and citation keys as comma-separated lists.
pub(crate) fn split_keys(keys: &str) -> impl Iterator<Item = &str> {
    keys.split(',').map(str::trim).filter(|key| !key.is_empty())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TextRegion {
    Deleted,
    Inserted,
    Current,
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

pub(crate) fn document_branches(doc: &Document) -> HashMap<String, bool> {
    let Some(header) = crate::tracked_changes::get_header(doc) else {
        return HashMap::new();
    };
    doc.node(header)
        .children
        .iter()
        .filter_map(|&id| match &doc.node(id).kind {
            NodeKind::Block {
                tag,
                args: Some(name),
                ..
            } if tag == "branch" => {
                let selected = doc.node(id).children.iter().any(|&child| {
                    matches!(
                        &doc.node(child).kind,
                        NodeKind::Property { key, value } if key == "selected"
                            && value.as_deref().is_some_and(lyx_bool)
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
    let Some(kind) = inset_args(doc, node) else {
        return false;
    };
    if let Some(name) = kind.strip_prefix("Branch ") {
        let selected = branches.get(name.trim()).copied().unwrap_or(false);
        let inverted = inset_param(doc, node, "inverted").is_some_and(lyx_bool);
        return selected == inverted;
    }
    is_invisible_inset("inset", Some(kind))
}

/// Links each hidden node to its closest non-output inset, including itself.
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
            mut boundary: Option<NodeId>,
            branches: &HashMap<String, bool>,
            index: &mut NonOutputIndex,
        ) {
            if is_non_output_inset(doc, node, branches) {
                if let Some(outer) = boundary {
                    index.outer.insert(node, outer);
                }
                boundary = Some(node);
            }
            if let Some(inset) = boundary {
                index.closest.insert(node, inset);
            }
            for &child in &doc.node(node).children {
                walk(doc, child, boundary, branches, index);
            }
        }
        let mut index = Self {
            closest: HashMap::new(),
            outer: HashMap::new(),
        };
        walk(doc, root, None, branches, &mut index);
        index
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
    let root_kids = &ast.node(ast.root()).children;
    let doc = root_kids
        .iter()
        .copied()
        .find(|&id| matches!(&ast.node(id).kind, NodeKind::Block { tag, .. } if tag == "document"));
    let search = doc
        .map(|id| ast.node(id).children.as_slice())
        .unwrap_or(root_kids);
    if let Some(body) = search
        .iter()
        .copied()
        .find(|&id| matches!(&ast.node(id).kind, NodeKind::Block { tag, .. } if tag == "body"))
    {
        return ast.node(body).children.clone();
    }
    search.to_vec()
}

pub(crate) fn inset_args(doc: &Document, node: NodeId) -> Option<&str> {
    match &doc.node(node).kind {
        NodeKind::Block { tag, args, .. } if tag == "inset" => {
            Some(args.as_deref().unwrap_or("").trim())
        }
        _ => None,
    }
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
    for &child in &doc.node(inset).children {
        match &doc.node(child).kind {
            NodeKind::Block { .. } => break,
            NodeKind::Text { text } => {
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

pub(crate) fn special_char_spans(text: &str) -> Vec<(usize, usize, String)> {
    let mut out = Vec::new();
    let needle = "\\SpecialChar";
    let mut i = 0;
    while let Some(rel) = text[i..].find(needle) {
        let start = i + rel;
        let after = start + needle.len();
        let Some(c) = text[after..].chars().next() else {
            break;
        };
        if !c.is_whitespace() {
            i = after;
            continue;
        }
        let rest = text[after..].trim_start();
        let name_start = text.len() - rest.len();
        let name_end = rest
            .find(|ch: char| ch.is_whitespace())
            .map(|n| name_start + n)
            .unwrap_or(text.len());
        out.push((start, name_end, text[name_start..name_end].to_string()));
        i = name_end;
    }
    out
}

pub(crate) fn formula_source(doc: &Document, node: NodeId) -> String {
    formula_source_parts(doc, node, false).0
}

pub(crate) fn formula_source_parts(
    doc: &Document,
    node: NodeId,
    retain_spans: bool,
) -> (String, Vec<(Range<usize>, NodeId)>) {
    let args = inset_args(doc, node).unwrap_or("");
    let from_args = args
        .strip_prefix("FormulaMacro")
        .or_else(|| args.strip_prefix("Formula"))
        .unwrap_or("")
        .trim();
    let mut children = String::new();
    let mut spans = Vec::new();
    for &child in &doc.node(node).children {
        let start = children.len();
        match &doc.node(child).kind {
            NodeKind::Text { text } => children.push_str(text),
            NodeKind::Property { key, value } => {
                children.push('\\');
                children.push_str(key);
                if let Some(value) = value {
                    children.push(' ');
                    children.push_str(value);
                }
            }
            _ => continue,
        }
        if retain_spans {
            spans.push((start..children.len(), child));
        }
        children.push('\n');
    }
    let body = children.trim();
    let prefix = if from_args.is_empty() || body.is_empty() {
        0
    } else {
        from_args.len() + 1
    };
    if retain_spans {
        let leading = children.len() - children.trim_start().len();
        let body_end = leading + body.len();
        for (span, _) in &mut spans {
            span.start = prefix + span.start.min(body_end).saturating_sub(leading);
            span.end = prefix + span.end.min(body_end).saturating_sub(leading);
        }
        spans.retain(|(span, _)| !span.is_empty());
        if !from_args.is_empty() {
            spans.insert(0, (0..from_args.len(), node));
        }
    }
    let text = match (from_args, body) {
        ("", content) | (content, "") => content.to_string(),
        (args, content) => format!("{args}\n{content}"),
    };
    (text, spans)
}

pub(crate) fn formula_source_node_at(
    spans: &[(Range<usize>, NodeId)],
    offset: usize,
) -> Option<NodeId> {
    let index = spans.partition_point(|(span, _)| span.end <= offset);
    let (span, node) = spans.get(index)?;
    span.contains(&offset).then_some(*node)
}

pub(crate) fn is_paragraph_block(doc: &Document, node: NodeId) -> bool {
    matches!(&doc.node(node).kind, NodeKind::Block { tag, .. } if matches!(tag.as_str(), "layout" | "deeper"))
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

pub(crate) fn inset_param<'a>(doc: &'a Document, node: NodeId, key: &str) -> Option<&'a str> {
    for &child in &doc.node(node).children {
        match &doc.node(child).kind {
            NodeKind::Block { .. } => break,
            NodeKind::Property { key: k, value } if k == key => return value.as_deref(),
            NodeKind::Text { text } => {
                if let Some(value) = text.trim().strip_prefix(key)
                    && value.starts_with(char::is_whitespace)
                {
                    let value = value.trim();
                    let value = value
                        .strip_prefix('"')
                        .and_then(|v| v.strip_suffix('"'))
                        .unwrap_or(value);
                    return (!value.is_empty()).then_some(value);
                }
            }
            _ => {}
        }
    }
    None
}

fn tabular_excerpt(
    doc: &Document,
    tabular: NodeId,
    max_len: usize,
    extract_prose: impl Fn(&Document, NodeId, usize) -> String,
) -> String {
    let mut grid = String::new();
    let mut first_cell = true;
    let mut new_row = false;
    for &child in &doc.node(tabular).children {
        if grid.len() >= max_len {
            break;
        }
        match &doc.node(child).kind {
            NodeKind::Text { text } if text.trim_start().starts_with("<row") => new_row = true,
            _ if inset_args(doc, child) == Some("Text") => {
                if !first_cell {
                    grid.push_str(if new_row { "; " } else { " | " });
                }
                grid.push_str(extract_prose(doc, child, max_len.saturating_sub(grid.len())).trim());
                new_row = false;
                first_cell = false;
            }
            _ => {}
        }
    }
    grid
}

pub(crate) fn inset_excerpt(
    doc: &Document,
    node: NodeId,
    args: &str,
    max_len: usize,
    extract_prose: impl Fn(&Document, NodeId, usize) -> String,
) -> String {
    let kind = inset_kind(args);
    let mut label = format!(" inset[{kind}]");
    if label.len() < max_len && !has_status_param(doc, node) {
        let param = |key| inset_param(doc, node, key).unwrap_or("");
        let remaining = max_len - label.len();
        let value = match kind {
            "Formula" => formula_source(doc, node),
            "CommandInset ref" => param("reference").into(),
            "CommandInset label" => param("name").into(),
            "CommandInset citation" | "CommandInset bibitem" => param("key").into(),
            "CommandInset include" | "Graphics" => param("filename").into(),
            "CommandInset bibtex" => param("bibfiles").into(),
            "CommandInset nomencl" => param("symbol").into(),
            "CommandInset href" => {
                let (name, target) = (param("name"), param("target"));
                if !target.is_empty() && !name.is_empty() && name != target {
                    format!("{name} -> {target}")
                } else {
                    target.into()
                }
            }
            "Tabular" => tabular_excerpt(doc, node, remaining, extract_prose),
            _ => extract_prose(doc, node, remaining),
        };
        let value = value.trim();
        if !value.is_empty() {
            label.push_str(" (");
            label.push_str(value);
            label.push(')');
        }
    }
    label.push(' ');
    let end = label.floor_char_boundary(label.len().min(max_len));
    label.truncate(end);
    label
}

/// Each owner is searched independently. Insets contribute child paragraphs only.
pub(crate) fn prose_owners(
    doc: &Document,
    target: NodeId,
    branches: &HashMap<String, bool>,
) -> Vec<NodeId> {
    fn walk(
        doc: &Document,
        node: NodeId,
        branches: &HashMap<String, bool>,
        owners: &mut Vec<NodeId>,
    ) {
        for &child in &doc.node(node).children {
            match &doc.node(child).kind {
                NodeKind::Block { tag, .. } => match tag.as_str() {
                    "layout" => owners.push(child),
                    "deeper" => {}
                    "inset"
                        if !has_status_param(doc, child)
                            && !is_non_output_inset(doc, child, branches) => {}
                    _ => continue,
                },
                _ => continue,
            }
            walk(doc, child, branches, owners);
        }
    }

    let mut owners = Vec::new();
    if inset_args(doc, target).is_none() {
        owners.push(target);
    }
    walk(doc, target, branches, &mut owners);
    owners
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

fn parse_author_id(s: &str) -> i32 {
    s.parse::<i32>().unwrap_or(0)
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
            let parts: Vec<&str> = value.unwrap_or("").split_whitespace().collect();
            state.deleted_author = parse_author_id(parts.first().copied().unwrap_or(""));
            state.deleted_ts = parts.get(1).unwrap_or(&"0").to_string();
            state.inserted_author = 0;
            state.inserted_ts.clear();
        } else if key == "change_inserted" {
            let parts: Vec<&str> = value.unwrap_or("").split_whitespace().collect();
            state.inserted_author = parse_author_id(parts.first().copied().unwrap_or(""));
            state.inserted_ts = parts.get(1).unwrap_or(&"0").to_string();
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

/// Region of `parent`'s child at `index` from sibling change markers only.
pub(crate) fn region_at(doc: &Document, parent: NodeId, index: usize) -> TextRegion {
    let mut deleted_depth = 0i32;
    let mut inserted_depth = 0i32;
    for &id in doc.node(parent).children.iter().take(index) {
        if let NodeKind::Property { key, .. } = &doc.node(id).kind
            && is_change_marker_key(key)
        {
            let (d, ins) = advance_change_depths(key, deleted_depth, inserted_depth);
            deleted_depth = d;
            inserted_depth = ins;
        }
    }
    if deleted_depth > 0 {
        TextRegion::Deleted
    } else if inserted_depth > 0 {
        TextRegion::Inserted
    } else {
        TextRegion::Current
    }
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
    let ids = &doc.node(list_owner).children;
    let mut state = enter_traversal_state(inherited_state);
    for (i, &id) in ids.iter().enumerate() {
        match &doc.node(id).kind {
            NodeKind::Property { key, value } => {
                advance_traversal_state(&mut state, key, value.as_deref());
            }
            NodeKind::Text { text } => {
                if collect_text
                    && (opts.include_deleted || traversal_region(&state) != TextRegion::Deleted)
                {
                    let segment_state = clone_traversal_state(&state);
                    segments.push(TextSegment {
                        child_index: i,
                        text: text.clone(),
                        owner: if opts.recurse_layouts {
                            Some(list_owner)
                        } else {
                            None
                        },
                        state: segment_state,
                    });
                }
            }
            NodeKind::Block { tag, args, .. } if opts.recurse_layouts => {
                if tag == "layout" {
                    walk(doc, id, true, &state, opts, segments);
                } else if tag == "inset" {
                    if opts.skip_invisible_notes && is_invisible_inset(tag, args.as_deref()) {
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
    for &child in &doc.node(owner).children {
        match &doc.node(child).kind {
            NodeKind::Property { key, value } => {
                advance_traversal_state(&mut state, key, value.as_deref());
            }
            NodeKind::Text { text } if traversal_region(&state) == TextRegion::Deleted => {
                span.push_str(text);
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

/// A literal hit retains only the runs it intersects. All offsets are byte
/// offsets in the same projected paragraph, including matches across styles.
pub(crate) struct TextMatch<'a> {
    pub bytes: Range<usize>,
    pub runs: &'a [TextSegment],
    pub crossed_block: bool,
    first_byte: usize,
}

impl TextMatch<'_> {
    pub fn locate(&self, pos: usize) -> (&TextSegment, usize) {
        debug_assert!(self.bytes.contains(&pos));
        let (i, offset) = map_pos_to_segment(self.runs, pos - self.first_byte);
        (&self.runs[i], offset)
    }
}

#[derive(Default)]
struct SegmentCursor {
    index: usize,
    offset: usize,
}

impl SegmentCursor {
    fn advance(&mut self, runs: &[TextSegment], byte: usize) {
        while self.offset + runs[self.index].text.len() <= byte {
            self.offset += runs[self.index].text.len();
            self.index += 1;
        }
    }
}

/// Search one owner's direct text, reporting hits interrupted by a child block.
/// A fixed-size needle advances both endpoints monotonically, even if a rejected
/// candidate overlaps the next one. Neither cursor revisits a run.
pub(crate) fn direct_text_matches<'a>(
    doc: &'a Document,
    owner: NodeId,
    segments: &'a [TextSegment],
    text: &'a str,
    needle: &'a str,
    in_scope: impl Fn(&[TextSegment]) -> bool + 'a,
) -> impl Iterator<Item = TextMatch<'a>> + 'a {
    let mut pos = 0;
    let mut first = SegmentCursor::default();
    let mut last = SegmentCursor::default();
    std::iter::from_fn(move || {
        while !needle.is_empty() {
            let start = pos + text[pos..].find(needle)?;
            let end = start + needle.len();
            first.advance(segments, start);
            last.advance(segments, end - 1);
            let runs = &segments[first.index..=last.index];
            let crossed_block = doc.node(owner).children
                [segments[first.index].child_index..segments[last.index].child_index]
                .iter()
                .any(|&child| matches!(doc.node(child).kind, NodeKind::Block { .. }));
            let accepted = !crossed_block && in_scope(runs);
            pos = if accepted {
                end
            } else {
                text.ceil_char_boundary(start + 1)
            };
            if accepted || crossed_block {
                return Some(TextMatch {
                    bytes: start..end,
                    runs,
                    crossed_block,
                    first_byte: first.offset,
                });
            }
        }
        None
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse;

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
                has_status_param(&doc, doc.node(doc.root()).children[0]),
                expected,
                "{snippet}"
            );
        }
    }

    #[test]
    fn concatenate_skips_deleted_by_default() {
        let src = "\\begin_layout Standard\nkeep\n\\change_deleted 1 1\ngone\n\\change_unchanged\nmore\n\\end_layout";
        let doc = parse(src, true).unwrap();
        let layout = doc.node(doc.root()).children[0];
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
