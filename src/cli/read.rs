//! `lq read` (Deno `cli.ts` read branch).

use super::common::{CliError, Sequence, assert_no_selector_mistakes, print_json, push_warning};
use crate::annotated::Annotated;
use crate::ast::{Document, NodeId, NodeKind, Syntax};
use crate::parser::visit_document;
use crate::query::StructuralSelector;
use crate::query::query_in_document_order;
use crate::text_utils::{
    TextRegion, TraversalState, advance_traversal_state, enter_traversal_state, is_paragraph_block,
    separate_paragraph, traversal_region,
};
use crate::tracked_changes::{extract_all_text, is_change_closer, is_change_opener};
use crate::traversal::TraversalIndex;
use serde_json::{Map, Value, json};

fn increment(tally: &mut Map<String, Value>, kind: Syntax<'_>) {
    let entry = tally.entry(kind.label()).or_insert(Value::Null);
    *entry = json!(entry.as_u64().unwrap_or_default() + 1);
}

#[derive(serde::Serialize)]
struct Read<T> {
    count: usize,
    data: T,
}

pub(super) fn read_structural(
    text: &str,
    selector: &StructuralSelector,
    count: bool,
    source_lines: bool,
) -> Result<(), CliError> {
    if !count {
        let rows = super::projection::Projection::scan(text, Some(selector), usize::MAX)?;
        print_json(Read {
            count: rows.count(),
            data: rows.selected(source_lines),
        });
        return Ok(());
    }
    let mut tally = Map::new();
    visit_document(text, |_, _, node| {
        if selector.matches(node) {
            increment(&mut tally, node);
        }
    })
    .map_err(|e| CliError::new("PARSE_ERROR", e.message))?;
    let mut response = Map::new();
    response.insert("count".into(), Value::Object(tally));
    print_json(Value::Object(response));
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
    inherited: &TraversalState,
    out: &mut String,
    open: &mut TextRegion,
) {
    let mut state = enter_traversal_state(inherited);
    let mut after_paragraph = false;
    for &child in &doc.node(node).children {
        let start = out.len();
        match &doc.node(child).kind {
            NodeKind::Property { key, value } if is_change_opener(key) || is_change_closer(key) => {
                set_inline_region(out, open, TextRegion::Current);
                advance_traversal_state(&mut state, key, value.as_deref());
                set_inline_region(out, open, traversal_region(&state));
            }
            NodeKind::Block { tag, .. } if tag != "inset" => {
                append_contextual_children(doc, child, &state, out, open);
                set_inline_region(out, open, traversal_region(&state));
            }
            _ => {
                set_inline_region(out, open, traversal_region(&state));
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

fn contextual_text(doc: &Document, node: NodeId, state: Option<&TraversalState>) -> String {
    if matches!(
        doc.node(node).kind,
        NodeKind::Property { .. } | NodeKind::Document
    ) {
        return extract_all_text(doc, node, usize::MAX, false);
    }
    let Some(state) = state.filter(|state| traversal_region(state) != TextRegion::Current) else {
        return selected_text(doc, node);
    };
    let mut text = String::new();
    let mut open = TextRegion::Current;
    set_inline_region(&mut text, &mut open, traversal_region(state));
    if matches!(&doc.node(node).kind, NodeKind::Block { tag, .. } if tag != "inset") {
        append_contextual_children(doc, node, state, &mut text, &mut open);
    } else {
        text.push_str(&selected_text(doc, node));
    }
    set_inline_region(&mut text, &mut open, TextRegion::Current);
    text
}

fn text_of_node(doc: &Document, id: NodeId, traversal: &TraversalIndex) -> String {
    let prefix = block_prefix(doc, id);
    if let NodeKind::Block { tag, .. } = &doc.node(id).kind
        && tag == "inset"
    {
        let layouts: Vec<NodeId> = doc
            .node(id)
            .children
            .iter()
            .copied()
            .filter(|&child| {
                matches!(&doc.node(child).kind, NodeKind::Block { tag, .. } if tag == "layout")
            })
            .collect();
        if !layouts.is_empty() {
            let prose = layouts
                .into_iter()
                .map(|layout| {
                    let args = match &doc.node(layout).kind {
                        NodeKind::Block { args, .. } => args.as_deref().unwrap_or("").trim(),
                        _ => "",
                    };
                    format!(
                        "layout[{args}] {}",
                        contextual_text(doc, layout, traversal.get(&layout)).trim()
                    )
                })
                .collect::<Vec<_>>()
                .join("\n");
            return format!("{prefix} {prose}");
        }
        return contextual_text(doc, id, traversal.get(&id))
            .trim()
            .to_string();
    }
    let text = contextual_text(doc, id, traversal.get(&id));
    if prefix.is_empty() {
        text.trim().to_string()
    } else {
        format!("{prefix} {}", text.trim())
    }
}

fn js_utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

pub fn run_read(
    ast: &Document,
    selector: Option<&str>,
    count_only: bool,
    text_only: bool,
    source_lines: bool,
) -> Result<(), CliError> {
    let Some(selector) = selector.filter(|s| !s.is_empty()) else {
        return Err(CliError::new(
            "MISSING_SELECTOR",
            "A CSS selector is required for this command. Run 'lq help selectors' for selector syntax.",
        ));
    };

    let nodes = match query_in_document_order(ast, selector) {
        Ok(nodes) => nodes,
        Err(error) => return Err(CliError::new("INVALID_SELECTOR", error.message)),
    };
    assert_no_selector_mistakes(Some(selector))?;

    let mut result = Map::new();
    let traversal = if !count_only || text_only {
        TraversalIndex::changes(ast)
    } else {
        TraversalIndex::default()
    };

    if count_only {
        let mut tally = Map::new();
        for &node in &nodes {
            increment(&mut tally, ast.node(node).kind.syntax());
        }
        result.insert("count".into(), Value::Object(tally));
    }

    if text_only {
        let mut output = String::new();
        for &node in &nodes {
            let text = text_of_node(ast, node, &traversal);
            if !text.is_empty() {
                if !output.is_empty() {
                    output.push_str("\n\n");
                }
                output.push_str(&text);
            }
        }
        output.push('\n');
        let utf16_len = js_utf16_len(&output);
        if utf16_len > 10 * 1024 {
            let size_kb = (utf16_len as f64 / 1024.0).round() as u64;
            push_warning(format!(
                "--text-only output is {size_kb}KB across {} nodes. Consider a more specific selector to reduce noise.",
                nodes.len()
            ));
        }
        result.insert("text".into(), Value::String(output));
        if source_lines
            && let [node] = nodes.as_slice()
            && let Some(line) = ast.line(*node)
        {
            result.insert("line".into(), json!(line));
        }
    }

    if !count_only && !text_only {
        let data = Sequence(|| {
            nodes.iter().map(|&node| {
                let region = traversal
                    .get(&node)
                    .map_or(TextRegion::Current, traversal_region);
                let line = source_lines.then_some(ast).and_then(|doc| doc.line(node));
                Annotated::node(ast, node, region, line)
            })
        });
        print_json(Read {
            count: nodes.len(),
            data,
        });
        return Ok(());
    }

    print_json(Value::Object(result));
    Ok(())
}
