//! `lq read` (Deno `cli.ts` read branch).

mod text;

use super::common::{
    CliError, Sequence, assert_no_selector_mistakes, large_lyx_file, load_lyx_full, print_json,
    read_lyx_source, visit_lyx_windows,
};
use crate::annotated::Annotated;
use crate::ast::Document;
use crate::parser::ParseError;
use crate::query::{FlatSelector, Tally, query_in_document_order};
use crate::text_utils::{TextRegion, traversal_region};
use crate::traversal::TraversalIndex;
use std::collections::BTreeMap;

#[derive(serde::Serialize)]
struct Read<T> {
    count: usize,
    data: T,
}

#[derive(serde::Serialize)]
struct Counts {
    count: BTreeMap<String, usize>,
}

pub(super) fn run_read(
    file_path: &str,
    selector: Option<&str>,
    count: bool,
    text_only: bool,
    source_lines: bool,
) -> Result<(), CliError> {
    let count_only = count && !text_only;
    let Some(plan) = selector.and_then(|raw| FlatSelector::parse(raw, count_only)) else {
        let ast = load_lyx_full(file_path, false)?.ast;
        return read_tree(&ast, selector, count, text_only, source_lines);
    };
    if count_only
        && large_lyx_file(file_path)
        && let Some(mut counter) = plan.counter()
    {
        visit_lyx_windows(file_path, |window| counter.visit(window))?;
        if let Some(count) = counter.finish() {
            print_json(Counts { count });
            return Ok(());
        }
    }
    let source = read_lyx_source(file_path)?;
    let parse_error = |e: ParseError| CliError::new("PARSE_ERROR", e.message);
    if count_only {
        let mut tally = Tally::default();
        plan.counts(&source, |label, amount| tally.add(label, amount))
            .map_err(parse_error)?;
        print_json(Counts {
            count: tally.finish(),
        });
        return Ok(());
    }
    let selected = plan.select(&source).map_err(parse_error)?;
    if text_only {
        return text::read_selected(&source, selected, count, source_lines);
    }
    let rows = super::projection::Projection::scan(&source, Some(selected), usize::MAX)?;
    print_json(Read {
        count: rows.count(),
        data: rows.selected(source_lines),
    });
    Ok(())
}

fn read_tree(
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
        let mut tally = Tally::default();
        for &node in &nodes {
            tally.add(ast.kind(node).label(), 1);
        }
        print_json(Counts {
            count: tally.finish(),
        });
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
