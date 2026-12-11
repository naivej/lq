//! `lq dump` (Deno `cli.ts` dump branch).

use super::common::{
    CliError, ParsedArgs, assert_no_selector_mistakes, print_json, push_warning, with_line,
};
use crate::ast::{Document, NodeId, NodeKind};
use crate::query::{build_traversal_state_index, query};
use crate::tracked_changes::{annotate_changes, annotate_changes_with_state};
use serde_json::{Value, json};

fn compute_max_depth(doc: &Document, children: &[NodeId], current_depth: usize) -> usize {
    let mut max_depth = current_depth;
    for &child in children {
        if matches!(doc.node(child).kind, NodeKind::Block { .. }) {
            let child_depth = compute_max_depth(doc, &doc.node(child).children, current_depth + 1);
            if child_depth > max_depth {
                max_depth = child_depth;
            }
        }
    }
    max_depth
}

fn child_count_indicator(children: &[Value]) -> String {
    let mut blocks = 0usize;
    let mut texts = 0usize;
    let mut props = 0usize;
    for child in children {
        match child.get("type").and_then(Value::as_str) {
            Some("block") => blocks += 1,
            Some("text") => texts += 1,
            Some("property") => props += 1,
            _ => {}
        }
    }
    let mut parts = Vec::new();
    if blocks > 0 {
        parts.push(format!("{blocks} blocks"));
    }
    if texts > 0 {
        parts.push(format!("{texts} text nodes"));
    }
    if props > 0 {
        parts.push(format!("{props} properties"));
    }
    if parts.is_empty() {
        parts.push(format!("{} children", children.len()));
    }
    format!("... ({})", parts.join(", "))
}

/// Structural cutoff on an already-annotated JSON tree (plan: annotate then truncate).
fn truncate_json(value: Value, max_depth: usize, current_depth: usize) -> Value {
    let Value::Object(mut obj) = value else {
        return value;
    };
    let children = match obj.remove("children") {
        Some(Value::Array(children)) => children,
        _ => Vec::new(),
    };
    if current_depth >= max_depth {
        return json!({
            "type": "document",
            "children": [child_count_indicator(&children)],
        });
    }
    let new_children: Vec<Value> = children
        .into_iter()
        .map(|mut child| {
            if child.get("type").and_then(Value::as_str) == Some("block") {
                let children = child
                    .as_object_mut()
                    .and_then(|obj| obj.remove("children"))
                    .unwrap_or_else(|| json!([]));
                let nested = json!({
                    "type": "document",
                    "children": children,
                });
                let truncated = truncate_json(nested, max_depth, current_depth + 1);
                if let Some(obj) = child.as_object_mut()
                    && let Value::Object(mut truncated) = truncated
                    && let Some(kids) = truncated.remove("children")
                {
                    obj.insert("children".into(), kids);
                }
            }
            child
        })
        .collect();
    json!({
        "type": "document",
        "children": new_children,
    })
}

fn wrap_as_doc(node: Value) -> Value {
    json!({ "type": "document", "children": [node] })
}

pub fn run_dump(
    ast: &Document,
    file_path: &str,
    selector: Option<&str>,
    flags: &ParsedArgs,
    source_lines: bool,
) -> Result<(), CliError> {
    let depth_str = flags.str("depth");
    let (roots, use_full_ast) = if let Some(dump_selector) = selector {
        let roots = match query(ast, dump_selector) {
            Ok(nodes) => nodes,
            Err(error) => return Err(CliError::new("INVALID_SELECTOR", error.message)),
        };
        assert_no_selector_mistakes(Some(dump_selector))?;
        if roots.is_empty() {
            return Err(CliError::new(
                "NO_MATCH",
                format!(
                    "Selector matched no nodes to dump. Run 'lq read {file_path} \"{dump_selector}\" --count' to verify or refine the selector."
                ),
            ));
        }
        (roots, false)
    } else {
        (Vec::new(), true)
    };

    let traversal = if use_full_ast {
        None
    } else {
        Some(build_traversal_state_index(ast, ast.root()))
    };
    let annotate_selected = |root| {
        annotate_changes_with_state(
            ast,
            root,
            traversal.as_ref().and_then(|index| index.get(&root)),
        )
    };
    let with_root_line = |value, root| {
        with_line(
            value,
            source_lines.then_some(ast).and_then(|doc| doc.line(root)),
        )
    };

    if let Some(raw) = depth_str {
        let trimmed = raw.trim();
        if !trimmed.bytes().all(|b| b.is_ascii_digit()) || trimmed.is_empty() {
            return Err(CliError::new(
                "INVALID_FLAG",
                "--depth must be a non-negative integer.",
            ));
        }
        let depth: usize = trimmed.parse().map_err(|_| {
            CliError::new(
                "INVALID_FLAG",
                format!(
                    "--depth is out of range. Use a non-negative integer up to {}.",
                    usize::MAX
                ),
            )
        })?;
        if use_full_ast {
            let max_depth = compute_max_depth(ast, &ast.node(ast.root()).children, 0);
            if depth > max_depth {
                push_warning(format!(
                    "Depth {depth} exceeds document depth ({max_depth}). Showing full CST."
                ));
                print_json(json!({ "data": annotate_changes(ast, ast.root()) }));
            } else {
                let annotated = annotate_changes(ast, ast.root());
                print_json(json!({ "data": truncate_json(annotated, depth, 0) }));
            }
        } else {
            let results: Vec<Value> = roots
                .iter()
                .map(|&root| {
                    let wrapped = wrap_as_doc(annotate_selected(root));
                    let max_depth = compute_max_depth(ast, &[root], 0);
                    let value = if depth > max_depth {
                        push_warning(format!(
                            "Depth {depth} exceeds subtree depth ({max_depth}). Showing full subtree."
                        ));
                        wrapped
                    } else {
                        truncate_json(wrapped, depth, 0)
                    };
                    with_root_line(value, root)
                })
                .collect();
            let data = if roots.len() == 1 {
                results.into_iter().next().unwrap_or(Value::Null)
            } else {
                Value::Array(results)
            };
            print_json(json!({ "count": roots.len(), "data": data }));
        }
        return Ok(());
    }

    if use_full_ast {
        print_json(json!({ "data": annotate_changes(ast, ast.root()) }));
    } else {
        let docs: Vec<Value> = roots
            .iter()
            .map(|&root| with_root_line(wrap_as_doc(annotate_selected(root)), root))
            .collect();
        let data = if roots.len() == 1 {
            docs.into_iter().next().unwrap_or(Value::Null)
        } else {
            Value::Array(docs)
        };
        print_json(json!({ "count": roots.len(), "data": data }));
    }
    Ok(())
}
