//! `lq read` (Deno `cli.ts` read branch).

mod text;

use super::common::{CliError, Sequence, assert_no_selector_mistakes, print_json};
use crate::annotated::Annotated;
use crate::ast::{Document, Syntax};
use crate::parser::visit_document;
use crate::query::{StateCount, StructuralSelector, query_in_document_order};
use crate::text_utils::{TextRegion, traversal_region};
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

#[derive(Default, serde::Serialize)]
struct Counts {
    count: Map<String, Value>,
}

pub(super) fn read_structural(
    text: &str,
    selector: &StructuralSelector,
    count: bool,
    text_only: bool,
    source_lines: bool,
) -> Result<(), CliError> {
    if text_only {
        return text::read_structural(text, selector, count, source_lines);
    }
    if !count {
        let rows = super::projection::Projection::scan(text, Some(selector), usize::MAX)?;
        print_json(Read {
            count: rows.count(),
            data: rows.selected(source_lines),
        });
        return Ok(());
    }
    let mut tally = Counts::default();
    visit_document(text, |_, _, node| {
        if selector.matches(node) {
            increment(&mut tally.count, node);
        }
    })
    .map_err(|e| CliError::new("PARSE_ERROR", e.message))?;
    print_json(tally);
    Ok(())
}

pub(super) fn count_states(text: &str, plan: &StateCount) -> Result<(), CliError> {
    let mut tally = Counts::default();
    plan.visit(text, |kind| increment(&mut tally.count, kind))
        .map_err(|e| CliError::new("PARSE_ERROR", e.message))?;
    print_json(tally);
    Ok(())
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

    if count_only && !text_only {
        let mut tally = Counts::default();
        for &node in &nodes {
            increment(&mut tally.count, ast.node(node).kind.syntax());
        }
        print_json(tally);
        return Ok(());
    }
    let traversal = TraversalIndex::regions(ast);
    let region = |id| {
        traversal
            .get(&id)
            .map_or(TextRegion::Current, traversal_region)
    };
    if text_only {
        let mut output = text::TextOutput::new(count_only);
        for node in nodes {
            output.add(ast, node, region(node));
        }
        output.print(source_lines);
    } else {
        let data = Sequence(|| {
            nodes.iter().map(|&node| {
                let line = source_lines.then_some(ast).and_then(|doc| doc.line(node));
                Annotated::node(ast, node, region(node), line)
            })
        });
        print_json(Read {
            count: nodes.len(),
            data,
        });
    }
    Ok(())
}
