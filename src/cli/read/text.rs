//! The selector engine and the streaming structural reader share the
//! same excerpt formatter, count semantics and UTF-16 output warning.
use super::increment;
use crate::annotated::advance_region;
use crate::ast::{Document, NodeId, NodeKind};
use crate::cli::common::{CliError, print_json, push_warning};
use crate::cli::projection::visit_regions;
use crate::parser::TreeBuilder;
use crate::query::StructuralSelector;
use crate::text_utils::{TextRegion, is_change_marker_key, is_paragraph_block, separate_paragraph};
use crate::tracked_changes::extract_all_text;
use serde_json::{Map, Value, json};

pub(super) struct TextOutput {
    text: String,
    count: Option<Map<String, Value>>,
    matches: usize,
    line: Option<u32>,
}

impl TextOutput {
    pub(super) fn new(count: bool) -> Self {
        Self {
            text: String::new(),
            count: count.then(Map::new),
            matches: 0,
            line: None,
        }
    }

    pub(super) fn add(&mut self, doc: &Document, id: NodeId, region: TextRegion) {
        if let Some(tally) = &mut self.count {
            increment(tally, doc.node(id).kind.syntax());
        }
        self.matches += 1;
        self.line = doc.line(id);
        let text = text_of_node(doc, id, region);
        if !text.is_empty() {
            if !self.text.is_empty() {
                self.text.push_str("\n\n");
            }
            self.text.push_str(&text);
        }
    }

    pub(super) fn print(mut self, source_lines: bool) {
        self.text.push('\n');
        let units = self.text.encode_utf16().count();
        if units > 10 * 1024 {
            let size_kb = (units + 512) / 1024;
            push_warning(format!(
                "--text-only output is {size_kb}KB across {} nodes. Consider a more specific selector to reduce noise.",
                self.matches
            ));
        }
        let mut result = Map::new();
        result.insert("text".into(), Value::String(self.text));
        if let Some(count) = self.count {
            result.insert("count".into(), Value::Object(count));
        }
        if source_lines
            && self.matches == 1
            && let Some(line) = self.line
        {
            result.insert("line".into(), json!(line));
        }
        print_json(Value::Object(result));
    }
}

/// Retain only the current outermost matched subtree. Nested matches
/// share it and are emitted in preorder, before the next sibling.
pub(super) fn read_structural(
    source: &str,
    selector: &StructuralSelector,
    count: bool,
    source_lines: bool,
) -> Result<(), CliError> {
    let mut output = TextOutput::new(count);
    let mut tree = TreeBuilder::new();
    let mut selected_nodes = Vec::new();
    let mut root = None;
    visit_regions(source, usize::MAX, |depth, line, kind, region| {
        if root.is_some_and(|start| depth <= start) {
            for (id, region) in selected_nodes.drain(..) {
                output.add(&tree.doc, id, region);
            }
            tree.clear();
            root = None;
        }
        let selected = selector.matches(kind);
        if selected || root.is_some() {
            let start = *root.get_or_insert(depth);
            let id = tree.push(depth - start, line, kind);
            if selected {
                selected_nodes.push((id, region));
            }
        }
    })?;
    for (id, region) in selected_nodes {
        output.add(&tree.doc, id, region);
    }
    // Do not publish a prefix when a trailing delimiter was malformed.
    output.print(source_lines);
    Ok(())
}

fn block_prefix(doc: &Document, id: NodeId) -> String {
    if matches!(doc.node(id).kind, NodeKind::Block { .. }) {
        doc.node(id).kind.syntax().label()
    } else {
        String::new()
    }
}

fn set_inline_region(out: &mut String, open: &mut TextRegion, next: TextRegion) {
    if *open == next {
        return;
    }
    if *open != TextRegion::Current {
        out.push('}');
    }
    match next {
        TextRegion::Deleted => out.push_str("\\change_deleted{"),
        TextRegion::Inserted => out.push_str("\\change_inserted{"),
        TextRegion::Current => {}
    }
    *open = next;
}

fn append_contextual_children(
    doc: &Document,
    node: NodeId,
    inherited: TextRegion,
    out: &mut String,
    open: &mut TextRegion,
) {
    let mut state = inherited;
    let mut after_paragraph = false;
    for &child in &doc.node(node).children {
        let start = out.len();
        match &doc.node(child).kind {
            NodeKind::Property { key, .. } if is_change_marker_key(key) => {
                set_inline_region(out, open, TextRegion::Current);
                state = advance_region(state, inherited, key);
                set_inline_region(out, open, state);
            }
            NodeKind::Block { tag, .. } if tag != "inset" => {
                append_contextual_children(doc, child, state, out, open);
                set_inline_region(out, open, state);
            }
            _ => {
                set_inline_region(out, open, state);
                out.push_str(&extract_all_text(doc, child, usize::MAX, false));
            }
        }
        separate_paragraph(
            out,
            start,
            is_paragraph_block(doc, child),
            &mut after_paragraph,
        );
    }
}

fn selected_text(doc: &Document, node: NodeId) -> String {
    // ERT layouts are stored as opaque lines. Decode only a direct match,
    // leaving the compact inset marker in excerpts of its parent.
    if crate::text_utils::inset_args(doc, node) == Some("ERT") {
        let tex = crate::prose::ert_text(doc, node);
        if !tex.is_empty() {
            return format!(" inset[ERT] ({tex}) ");
        }
    }
    extract_all_text(doc, node, usize::MAX, false)
}

fn contextual_text(doc: &Document, node: NodeId, state: TextRegion) -> String {
    if matches!(
        doc.node(node).kind,
        NodeKind::Property { .. } | NodeKind::Document
    ) {
        return extract_all_text(doc, node, usize::MAX, false);
    }
    if state == TextRegion::Current {
        return selected_text(doc, node);
    }
    let mut text = String::new();
    let mut open = TextRegion::Current;
    set_inline_region(&mut text, &mut open, state);
    if matches!(&doc.node(node).kind, NodeKind::Block { tag, .. } if tag != "inset") {
        append_contextual_children(doc, node, state, &mut text, &mut open);
    } else {
        text.push_str(&selected_text(doc, node));
    }
    set_inline_region(&mut text, &mut open, TextRegion::Current);
    text
}

fn text_of_node(doc: &Document, id: NodeId, inherited: TextRegion) -> String {
    let prefix = block_prefix(doc, id);
    if matches!(&doc.node(id).kind, NodeKind::Block { tag, .. } if tag == "inset") {
        let mut prose = String::new();
        let mut state = inherited;
        for &child in &doc.node(id).children {
            match &doc.node(child).kind {
                NodeKind::Property { key, .. } => state = advance_region(state, inherited, key),
                NodeKind::Block { tag, .. } if tag == "layout" => {
                    if prose.is_empty() {
                        prose.push_str(&prefix);
                        prose.push(' ');
                    } else {
                        prose.push('\n');
                    }
                    prose.push_str(&block_prefix(doc, child));
                    prose.push(' ');
                    prose.push_str(contextual_text(doc, child, state).trim());
                }
                _ => {}
            }
        }
        if !prose.is_empty() {
            return prose;
        }
        return contextual_text(doc, id, inherited).trim().to_owned();
    }
    let text = contextual_text(doc, id, inherited);
    if prefix.is_empty() {
        text.trim().to_owned()
    } else {
        format!("{prefix} {}", text.trim())
    }
}
