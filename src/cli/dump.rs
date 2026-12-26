//! `lq dump` — stream full or depth-limited documents.

use super::common::{
    CliError, ParsedArgs, assert_no_selector_mistakes, load_lyx_full, print_json, push_warning,
    read_lyx_source,
};
use crate::annotated::Annotated;
use crate::ast::{Document, NodeId, NodeKind};
use crate::query::query;
use crate::text_utils::{TextRegion, traversal_region};
use crate::traversal::TraversalIndex;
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
    file_path: &str,
    selector: Option<&str>,
    flags: &ParsedArgs,
    source_lines: bool,
) -> Result<(), CliError> {
    let depth = flags.str("depth").map(parse_depth).transpose();
    let Some(selector) = selector else {
        let text = read_lyx_source(file_path)?;
        // Preserve the file error if both the file and the flag are invalid.
        let limit = depth
            .as_ref()
            .map_or(0, |depth| depth.unwrap_or(usize::MAX));
        let tree = super::projection::Projection::scan(&text, None, limit)?;
        if let Some(limit) = depth?
            && limit > tree.depth
        {
            push_warning(format!(
                "Depth {limit} exceeds document depth ({}). Showing full CST.",
                tree.depth
            ));
        }
        print_json(Dump {
            count: None,
            data: tree.document(),
        });
        return Ok(());
    };
    let document = load_lyx_full(file_path, false)?.ast;
    let ast = &document;
    let roots =
        query(ast, selector).map_err(|error| CliError::new("INVALID_SELECTOR", error.message))?;
    assert_no_selector_mistakes(Some(selector))?;
    if roots.is_empty() {
        return Err(CliError::new(
            "NO_MATCH",
            format!(
                "Selector matched no nodes to dump. Run 'lq read {file_path} \"{selector}\" --count' to verify or refine the selector."
            ),
        ));
    }
    let depth = depth?;
    let traversal = TraversalIndex::changes(ast);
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
