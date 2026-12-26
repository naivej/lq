//! The editable JSON view of a physical LyX table cell.

use super::TableError;
use crate::address::{QueryIndex, node_selector};
use crate::ast::{Document, NodeId, NodeKind, alloc_block, alloc_text};
use crate::excerpt::{extract_all_text, inset_excerpt};
use crate::inline_inset::{
    CITE_CMDS, DEFAULT_CITE_CMD, DEFAULT_REF_CMD, REF_CMDS, build_citation, build_formula,
    build_label, build_ref, prose_nodes, unescape_param, valid_inset_key, validate_formula,
};
use crate::query::{group_non_output_scope, parse_selector};
use crate::text_utils::{
    formula_source, has_status_param, inset_args, inset_param, special_char_spans,
};
use crate::tracked_changes::RegionState;
use serde_json::{Map, Value};
use std::cell::OnceCell;
use std::collections::HashMap;

pub(super) const INSET_KEYS: &[&str] = &[
    "formula",
    "ref",
    "citation",
    "label",
    "graphics",
    "superscript",
    "subscript",
    "inset",
];

pub(crate) type Cell = Vec<Run>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Run<I = Inline> {
    Text(String),
    Inline(I),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Inline {
    pub(super) key: &'static str,
    pub(super) fields: Map<String, Value>,
    pub(super) at: Option<String>,
}

impl Inline {
    fn new(key: &'static str, value: impl Into<String>) -> Self {
        Self {
            key,
            fields: [(key.into(), Value::String(value.into()))]
                .into_iter()
                .collect(),
            at: None,
        }
    }

    fn field(&self, key: &str) -> Option<&str> {
        self.fields.get(key).and_then(Value::as_str)
    }

    fn value(&self) -> &str {
        self.field(self.key)
            .expect("inline inset has a primary field")
    }

    pub(super) fn opaque(&self) -> bool {
        self.key == "inset"
    }

    pub(super) fn validate_edit(&self) -> Result<(), TableError> {
        let value = self.value();
        if self.key == "formula" {
            return validate_formula(value)
                .map(|_| ())
                .map_err(|message| TableError::new("INVALID_DATA", message));
        }
        if !valid_inset_key(value)
            || self
                .fields
                .values()
                .filter_map(Value::as_str)
                .any(|value| value.contains(['\0', '\n', '\r']))
        {
            return Err(TableError::new(
                "INVALID_DATA",
                format!("Use a non-empty, single-line value for '{}'.", self.key),
            ));
        }
        if let Some(cmd) = self.field("cmd") {
            let allowed = if self.key == "ref" {
                REF_CMDS
            } else {
                CITE_CMDS
            };
            if !allowed.contains(&cmd) {
                return Err(TableError::new(
                    "INVALID_DATA",
                    format!(
                        "Unknown {} command '{cmd}'. Use one of {}.",
                        self.key,
                        allowed.join(", ")
                    ),
                ));
            }
        }
        if self.key == "label" && value.contains('"') {
            return Err(TableError::new(
                "INVALID_DATA",
                "Use a label key without quotation marks.",
            ));
        }
        Ok(())
    }

    pub(super) fn build(&self, doc: &mut Document, previous: Option<NodeId>) -> NodeId {
        let value = self.value();
        match self.key {
            "formula" => build_formula(doc, value),
            "ref" => build_ref(doc, self.field("cmd").unwrap_or(DEFAULT_REF_CMD), value),
            "citation" => build_citation(
                doc,
                self.field("cmd").unwrap_or(DEFAULT_CITE_CMD),
                value,
                self.field("before"),
                self.field("after"),
            ),
            "label" => build_label(doc, value),
            "graphics" => {
                let inset = previous.map_or_else(
                    || None,
                    |node| (inset_args(doc, node) == Some("Graphics")).then_some(node),
                );
                let inset = if let Some(node) = inset {
                    doc.clone_subtree(node)
                } else {
                    alloc_block(doc, "inset", Some("Graphics"))
                };
                let filename = format!("\tfilename {value}");
                if let Some(child) = doc.node(inset).children.iter().copied().find(|&child| {
                    matches!(&doc.node(child).kind, NodeKind::Text { text }
                        if text.trim_start().starts_with("filename "))
                }) {
                    doc.set_kind(child, NodeKind::Text { text: filename });
                } else {
                    let child = alloc_text(doc, &filename);
                    doc.node_mut(inset).children.insert(0, child);
                }
                inset
            }
            "superscript" | "subscript" => {
                let inset = alloc_block(doc, "inset", Some(&format!("script {}", self.key)));
                let layout = alloc_block(doc, "layout", Some("Plain Layout"));
                let children = prose_nodes(doc, value);
                doc.set_children(layout, children);
                doc.push_child(inset, layout);
                inset
            }
            _ => unreachable!("pass-through insets come from the destination cell"),
        }
    }
}

fn parse_inline(value: &Value) -> Result<Inline, TableError> {
    let invalid = || {
        TableError::new(
            "INVALID_DATA",
            "Use an inline inset object with one field such as {\"formula\":\"$x$\"}.",
        )
    };
    let object = value.as_object().ok_or_else(invalid)?;
    let mut keys = INSET_KEYS
        .iter()
        .copied()
        .filter(|key| object.contains_key(*key));
    let key = keys.next().ok_or_else(invalid)?;
    if keys.next().is_some() {
        return Err(invalid());
    }
    let options = match key {
        "ref" => &["cmd", "at"][..],
        "citation" => &["cmd", "before", "after", "at"],
        "inset" => &["text", "at"],
        _ => &["at"],
    };
    if object.iter().any(|(name, value)| {
        (name != key && !options.contains(&name.as_str())) || !value.is_string()
    }) {
        return Err(invalid());
    }
    let mut fields = object.clone();
    let at = fields
        .remove("at")
        .and_then(|value| value.as_str().map(str::to_owned));
    if key == "formula" {
        fields.insert(
            key.into(),
            Value::String(
                object[key]
                    .as_str()
                    .unwrap_or("")
                    .trim()
                    .replace("\r\n", "\n"),
            ),
        );
    }
    normalize_options(key, &mut fields);
    Ok(Inline { key, fields, at })
}

fn normalize_options(key: &str, fields: &mut Map<String, Value>) {
    let default_cmd = match key {
        "ref" => DEFAULT_REF_CMD,
        "citation" => DEFAULT_CITE_CMD,
        _ => "",
    };
    if fields.get("cmd").and_then(Value::as_str) == Some(default_cmd) {
        fields.remove("cmd");
    }
    for field in ["before", "after"] {
        if fields.get(field).and_then(Value::as_str) == Some("") {
            fields.remove(field);
        }
    }
}

pub(super) fn parse_cell(value: &Value) -> Result<Cell, TableError> {
    let mut runs = Vec::new();
    let mut append = |value: &Value| {
        if let Some(text) = value.as_str() {
            if text.contains('\0') || text.replace("\r\n", "").contains('\r') {
                return Err(TableError::new(
                    "INVALID_DATA",
                    "Use ordinary prose with \\n for paragraph breaks.",
                ));
            }
            push_text(&mut runs, &text.replace("\r\n", "\n"));
        } else {
            runs.push(Run::Inline(parse_inline(value)?));
        }
        Ok(())
    };
    if let Some(items) = value.as_array() {
        for value in items {
            append(value)?;
        }
        if runs.iter().all(|run| matches!(run, Run::Text(_))) {
            return Err(TableError::new(
                "INVALID_DATA",
                "Use a string for prose alone. A cell's run array includes at least one inset.",
            ));
        }
    } else {
        append(value)?;
    }
    Ok(runs)
}

pub(super) fn validate_new(runs: &Cell) -> Result<(), TableError> {
    for run in runs {
        if let Run::Inline(inset) = run {
            if inset.opaque() || inset.at.is_some() {
                return Err(TableError::new(
                    "INVALID_CONTEXT",
                    "This inset selector refers to an existing cell. Use prose or a new inline inset to fill this cell.",
                ));
            }
            inset.validate_edit()?;
        }
    }
    Ok(())
}

pub(super) fn paragraphs(runs: Cell) -> Vec<Cell> {
    let mut paragraphs = vec![Vec::new()];
    for run in runs {
        match run {
            Run::Text(text) => {
                for (index, part) in text.split('\n').enumerate() {
                    if index != 0 {
                        paragraphs.push(Vec::new());
                    }
                    push_text(paragraphs.last_mut().unwrap(), part);
                }
            }
            run => paragraphs.last_mut().unwrap().push(run),
        }
    }
    paragraphs
}

fn push_text<I>(runs: &mut Vec<Run<I>>, text: &str) {
    if !text.is_empty() {
        if let Some(Run::Text(previous)) = runs.last_mut() {
            previous.push_str(text);
        } else {
            runs.push(Run::Text(text.to_owned()));
        }
    }
}

pub(super) struct CellSource {
    pub(super) layouts: Vec<NodeId>,
    pub(super) paragraphs: Vec<Paragraph>,
    pub(super) last_state: RegionState,
}

#[derive(Default)]
pub(super) struct Paragraph {
    pub(super) atoms: Vec<SourceAtom>,
    pub(super) next: Option<SourceAtom>,
}

#[derive(Clone)]
pub(super) struct SourceAtom {
    pub(super) state: RegionState,
    pub(super) kind: SourceKind,
}

#[derive(Clone)]
pub(super) enum SourceKind {
    Text { text: String, node: Option<NodeId> },
    Inset(SeenInset),
    Property(NodeId),
    Break(NodeId),
}

#[derive(Clone)]
pub(super) struct SeenInset {
    pub(super) node: NodeId,
    pub(super) kind: String,
    pub(super) inline: Option<Inline>,
    pub(super) at: String,
    pub(super) fragment: Option<String>,
}

#[derive(Clone, Copy)]
struct LiveInset<'a> {
    value: &'a Inline,
    inset: &'a SeenInset,
    state: &'a RegionState,
}

impl CellSource {
    pub(super) fn read(doc: &Document, cell: NodeId, addresses: &QueryIndex) -> Self {
        let mut layouts = Vec::new();
        collect_layouts(doc, cell, &mut layouts);
        let mut paragraphs = vec![Paragraph::default()];
        let mut state = RegionState::Current;
        for (index, &layout) in layouts.iter().enumerate() {
            if index != 0 {
                let split = SourceAtom {
                    state: state.clone(),
                    kind: SourceKind::Break(layout),
                };
                let paragraph = paragraphs.last_mut().unwrap();
                if state.is_deleted() {
                    paragraph.atoms.push(split);
                } else {
                    paragraph.next = Some(split);
                    paragraphs.push(Paragraph::default());
                }
            }
            state = RegionState::Current;
            let atoms = &mut paragraphs.last_mut().unwrap().atoms;
            let leaves = OnceCell::new();
            for (i, &node) in doc.node(layout).children.iter().enumerate() {
                scan_child(doc, addresses, node, &mut state, atoms, |target| {
                    leaves
                        .get_or_init(|| LeafRanks::new(doc, addresses, layout))
                        .at(i, target)
                });
            }
        }
        Self {
            layouts,
            paragraphs,
            last_state: state,
        }
    }

    fn runs(&self) -> Vec<Run<LiveInset<'_>>> {
        let mut runs = Vec::new();
        for (index, paragraph) in self.paragraphs.iter().enumerate() {
            if index != 0 {
                push_text(&mut runs, "\n");
            }
            for atom in paragraph
                .atoms
                .iter()
                .filter(|atom| !atom.state.is_deleted())
            {
                match &atom.kind {
                    SourceKind::Text { text, .. } => push_text(&mut runs, text),
                    SourceKind::Inset(inset) => {
                        if let Some(value) = &inset.inline {
                            runs.push(Run::Inline(LiveInset {
                                value,
                                inset,
                                state: &atom.state,
                            }));
                        }
                    }
                    _ => {}
                }
            }
        }
        runs
    }

    pub(super) fn unchanged(&self, requested: &Cell) -> bool {
        let current = self.runs();
        current.len() == requested.len()
            && current
                .iter()
                .zip(requested)
                .all(|(old, new)| match (old, new) {
                    (Run::Text(old), Run::Text(new)) => old == new,
                    (Run::Inline(old), Run::Inline(new)) => {
                        old.value.fields == new.fields
                            && new
                                .at
                                .as_ref()
                                .is_none_or(|expected| expected == &old.inset.at)
                    }
                    _ => false,
                })
    }

    pub(super) fn json(&self, doc: &Document) -> Value {
        let mut runs = self.runs();
        // Adjacent prose is joined, including across omitted insets.
        if runs.is_empty() || matches!(&runs[..], [Run::Text(_)]) {
            return Value::String(match runs.pop() {
                Some(Run::Text(text)) => text,
                _ => String::new(),
            });
        }

        // An address is needed for every instance of a value as soon as
        // two instances differ in settings or authorship.
        let mut groups = HashMap::new();
        for run in &runs {
            if let Run::Inline(old) = run
                && !old.value.opaque()
            {
                let group = groups.entry(&old.value.fields).or_insert(Some(*old));
                if let Some(first) = *group
                    && (first.state != old.state
                        || !same_subtree(doc, first.inset.node, old.inset.node))
                {
                    *group = None;
                }
            }
        }
        Value::Array(
            runs.into_iter()
                .map(|run| match run {
                    Run::Text(text) => Value::String(text),
                    Run::Inline(old) => {
                        let mut fields = old.value.fields.clone();
                        if old.value.opaque() || groups[&old.value.fields].is_none() {
                            fields.insert("at".into(), Value::String(old.inset.at.clone()));
                        }
                        Value::Object(fields)
                    }
                })
                .collect(),
        )
    }

    pub(super) fn insets(&self) -> impl Iterator<Item = (&SourceAtom, &SeenInset)> {
        self.paragraphs.iter().flat_map(|paragraph| {
            paragraph.atoms.iter().filter_map(|atom| match &atom.kind {
                SourceKind::Inset(inset) => Some((atom, inset)),
                _ => None,
            })
        })
    }

    pub(super) fn changes(&self) -> (Option<String>, Option<String>) {
        let mut deleted = String::new();
        let mut inserted = String::new();
        for paragraph in &self.paragraphs {
            for atom in paragraph.atoms.iter().chain(&paragraph.next) {
                let target = match atom.state {
                    RegionState::Current => continue,
                    RegionState::Deleted { .. } => &mut deleted,
                    RegionState::Inserted { .. } => &mut inserted,
                };
                match &atom.kind {
                    SourceKind::Text { text, .. } => target.push_str(text),
                    SourceKind::Inset(inset) => {
                        target.push_str(&format!(" inset[{}]", inset.kind));
                        if let Some(inline) = &inset.inline {
                            let value = if inline.opaque() {
                                inline.field("text")
                            } else {
                                Some(inline.value())
                            };
                            if let Some(value) = value {
                                target.push_str(&format!(" ({value})"));
                            }
                        }
                        target.push(' ');
                    }
                    SourceKind::Break(_) => target.push('\n'),
                    _ => {}
                }
            }
        }
        let nonempty = |value: String| (!value.trim().is_empty()).then(|| value.trim().to_owned());
        (nonempty(deleted), nonempty(inserted))
    }
}

pub(super) fn same_subtree(doc: &Document, a: NodeId, b: NodeId) -> bool {
    if a == b {
        return true;
    }
    let a = doc.node(a);
    let b = doc.node(b);
    a.kind == b.kind
        && a.children.len() == b.children.len()
        && a.children
            .iter()
            .zip(&b.children)
            .all(|(&a, &b)| same_subtree(doc, a, b))
}

fn collect_layouts(doc: &Document, root: NodeId, out: &mut Vec<NodeId>) {
    for &node in &doc.node(root).children {
        if let NodeKind::Block { tag, .. } = &doc.node(node).kind {
            match tag.as_str() {
                "layout" => out.push(node),
                "deeper" => collect_layouts(doc, node, out),
                _ => {}
            }
        }
    }
}

fn scan_child(
    doc: &Document,
    addresses: &QueryIndex,
    node: NodeId,
    state: &mut RegionState,
    atoms: &mut Vec<SourceAtom>,
    leaf_selector: impl Fn(&str) -> String,
) {
    let mut push = |kind| {
        atoms.push(SourceAtom {
            state: state.clone(),
            kind,
        })
    };
    match &doc.node(node).kind {
        NodeKind::Text { text } => {
            let mut spans = special_char_spans(text).peekable();
            if spans.peek().is_none() {
                push(SourceKind::Text {
                    text: text.clone(),
                    node: Some(node),
                });
                return;
            }
            let at = leaf_selector("text");
            let mut cursor = 0;
            for (start, end, value) in spans {
                if start > cursor {
                    push(SourceKind::Text {
                        text: text[cursor..start].to_owned(),
                        node: None,
                    });
                }
                let kind = format!("SpecialChar {value}");
                push(SourceKind::Inset(SeenInset {
                    node,
                    inline: Some(Inline::new("inset", &kind)),
                    kind,
                    at: at.clone(),
                    fragment: Some(value.to_owned()),
                }));
                cursor = end;
            }
            if cursor < text.len() {
                push(SourceKind::Text {
                    text: text[cursor..].to_owned(),
                    node: None,
                });
            }
        }
        NodeKind::Property { key, value } => {
            if let Some(region) = RegionState::from_marker(key, value.as_deref()) {
                *state = region;
            } else if key == "backslash" {
                push(SourceKind::Text {
                    text: "\\".into(),
                    node: Some(node),
                });
            } else if key == "SpecialChar" {
                let kind = format!("SpecialChar {}", value.as_deref().unwrap_or(""));
                push(SourceKind::Inset(SeenInset {
                    node,
                    inline: Some(Inline::new("inset", &kind)),
                    kind,
                    at: leaf_selector("property[SpecialChar]"),
                    fragment: None,
                }));
            } else {
                push(SourceKind::Property(node));
            }
        }
        NodeKind::Block { tag, args, .. } if tag == "inset" => {
            let kind = args.as_deref().unwrap_or("");
            let inline = (!has_status_param(doc, node)).then(|| read_inline(doc, node, kind));
            push(SourceKind::Inset(SeenInset {
                node,
                kind: crate::text_utils::inset_kind(kind).to_string(),
                inline,
                at: node_selector(doc, node, addresses),
                fragment: None,
            }));
        }
        _ => push(SourceKind::Property(node)),
    }
}

// A pass-through symbol can occupy its own property or sit in a line
// of prose. Their selectors use different ranks and only the prose
// rank skips hidden text. Nested insets can affect both ranks.
struct LeafRanks {
    selector: String,
    ranks: Vec<usize>,
}

impl LeafRanks {
    fn new(doc: &Document, addresses: &QueryIndex, layout: NodeId) -> Self {
        fn count(
            doc: &Document,
            node: NodeId,
            visible: &impl Fn(NodeId) -> bool,
            text: &mut usize,
            special: &mut usize,
        ) -> usize {
            match &doc.node(node).kind {
                NodeKind::Text { .. } => {
                    if visible(node) {
                        *text += 1;
                    }
                    *text
                }
                NodeKind::Property { key, .. } if key == "SpecialChar" => {
                    *special += 1;
                    *special
                }
                _ => {
                    for &child in &doc.node(node).children {
                        count(doc, child, visible, text, special);
                    }
                    0
                }
            }
        }

        let selector = node_selector(doc, layout, addresses);
        let groups = parse_selector(&selector).expect("the address index produces valid selectors");
        let scope = group_non_output_scope(&groups[0]);
        let visible = |node| scope.permits(doc, &addresses.visibility, node);
        let (mut text, mut special) = (0, 0);
        let ranks = doc
            .node(layout)
            .children
            .iter()
            .map(|&child| count(doc, child, &visible, &mut text, &mut special))
            .collect();
        Self { selector, ranks }
    }

    fn at(&self, index: usize, target: &str) -> String {
        format!(
            "{} {target}:nth-match({})",
            self.selector, self.ranks[index]
        )
    }
}

fn read_inline(doc: &Document, node: NodeId, args: &str) -> Inline {
    let param = |name| inset_param(doc, node, name).map(unescape_param);
    let mut inline = match args {
        "CommandInset ref" => param("reference").map(|value| Inline::new("ref", value)),
        "CommandInset citation" => param("key").map(|value| Inline::new("citation", value)),
        "CommandInset label" => param("name").map(|value| Inline::new("label", value)),
        "Graphics" => inset_param(doc, node, "filename").map(|value| Inline::new("graphics", value)),
        "script superscript" | "script subscript" => {
            script_text(doc, node).map(|text| {
                Inline::new(if args == "script superscript" { "superscript" } else { "subscript" }, text)
            })
        }
        other if crate::text_utils::inset_kind(other) == "Formula" => {
            Some(Inline::new("formula", formula_source(doc, node)))
        }
        _ => None,
    }.unwrap_or_else(|| {
        let mut inline = Inline::new("inset", args);
        let kind = args.split_whitespace().next().unwrap_or("");
        if !matches!(kind, "Quotes" | "Space" | "space" | "SpecialChar") {
            let excerpt = inset_excerpt(doc, node, args, 512, |doc, node, limit| {
                doc.node(node).children.iter().filter_map(|&child| {
                    if matches!(&doc.node(child).kind, NodeKind::Block { tag, .. } if tag == "layout") {
                        Some(extract_all_text(doc, child, limit, false))
                    } else {
                        None
                    }
                }).collect::<Vec<_>>().join("\n")
            });
            if let Some(value) = excerpt.trim().strip_prefix(&format!("inset[{args}] ("))
                .and_then(|value| value.strip_suffix(')'))
            {
                inline.fields.insert("text".into(), Value::String(value.into()));
            }
        }
        inline
    });
    if matches!(inline.key, "ref" | "citation") {
        for (field, name) in [
            ("cmd", "LatexCommand"),
            ("before", "before"),
            ("after", "after"),
        ] {
            if (inline.key == "citation" || field == "cmd")
                && let Some(value) = param(name)
            {
                inline.fields.insert(field.into(), Value::String(value));
            }
        }
        normalize_options(inline.key, &mut inline.fields);
    }
    inline
}

fn script_text(doc: &Document, node: NodeId) -> Option<String> {
    let mut layouts = doc.node(node).children.iter().copied().filter(
        |&child| matches!(&doc.node(child).kind, NodeKind::Block { tag, .. } if tag == "layout"),
    );
    let layout = layouts.next()?;
    if layouts.next().is_some() {
        return None;
    }
    let mut text = String::new();
    for &child in &doc.node(layout).children {
        match &doc.node(child).kind {
            NodeKind::Text { text: part } if special_char_spans(part).next().is_none() => {
                text.push_str(part)
            }
            NodeKind::Property { key, .. } if key == "backslash" => text.push('\\'),
            _ => return None,
        }
    }
    Some(text)
}
