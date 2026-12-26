//! `lq dump` — stream full or depth-limited documents.

use super::common::{CliError, ParsedArgs, assert_no_selector_mistakes, print_json, push_warning};
use crate::annotated::Annotated;
use crate::ast::{Document, NodeId, NodeKind};
use crate::query::{build_traversal_state_index, query};
use crate::text_utils::{TextRegion, traversal_region};
use serde::Serialize;

fn parse_depth(raw: &str) -> Result<usize, CliError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return Err(CliError::new(
            "INVALID_FLAG",
            "--depth must be a non-negative integer.",
        ));
    }
    trimmed.parse().map_err(|_| {
        CliError::new(
            "INVALID_FLAG",
            format!(
                "--depth is out of range. Use a non-negative integer up to {}.",
                usize::MAX
            ),
        )
    })
}

/// Only an exceeded depth needs an exact maximum for its warning.
fn depth_up_to(doc: &Document, children: &[NodeId], limit: usize) -> usize {
    let mut max = 0;
    for &child in children {
        if max == limit {
            break;
        }
        if matches!(doc.node(child).kind, NodeKind::Block { .. }) {
            max = max.max(1 + depth_up_to(doc, &doc.node(child).children, limit - 1));
        }
    }
    max
}

#[derive(Serialize)]
struct Dump<T> {
    #[serde(skip_serializing_if = "Option::is_none")]
    count: Option<usize>,
    data: T,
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

    let depth = depth_str.map(parse_depth).transpose()?;
    if use_full_ast {
        if let Some(limit) = depth {
            let actual = depth_up_to(ast, &ast.node(ast.root()).children, limit);
            if limit > actual {
                push_warning(format!(
                    "Depth {limit} exceeds document depth ({actual}). Showing full CST."
                ));
            }
        }
        let data = Annotated::node(ast, ast.root(), TextRegion::Current, None).document(depth);
        print_json(Dump { count: None, data });
        return Ok(());
    }

    let traversal = build_traversal_state_index(ast, ast.root());
    let mut documents = Vec::with_capacity(roots.len());
    for root in roots {
        if let Some(limit) = depth {
            let actual = depth_up_to(ast, &[root], limit);
            if limit > actual {
                push_warning(format!(
                    "Depth {limit} exceeds subtree depth ({actual}). Showing full subtree."
                ));
            }
        }
        let region = traversal
            .get(&root)
            .map_or(TextRegion::Current, traversal_region);
        let line = source_lines.then_some(ast).and_then(|doc| doc.line(root));
        documents.push(Annotated::node(ast, root, region, line).document(depth));
    }
    let count = Some(documents.len());
    if let [data] = documents.as_slice() {
        print_json(Dump { count, data });
    } else {
        print_json(Dump {
            count,
            data: documents,
        });
    }
    Ok(())
}
