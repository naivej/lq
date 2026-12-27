//! `lq read` (Deno `cli.ts` read branch).

mod text;

use super::common::{
    CliError, Sequence, assert_no_selector_mistakes, load_lyx_full, print_json, read_lyx_source,
    visit_lyx_windows,
};
use super::projection::Projection;
use crate::annotated::Annotated;
use crate::ast::{Document, NodeId};
use crate::parser::{ParseError, parse_saved};
use crate::query::{ReadBatch, ScanPlan, Tally, query_in_document_order};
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
    let Some(plan) = selector.and_then(|raw| ScanPlan::parse(raw, count_only)) else {
        let ast = load_lyx_full(file_path, false)?.ast;
        return read_tree(&ast, selector, count, text_only, source_lines);
    };
    if count_only {
        let mut counter = plan.counter();
        if visit_lyx_windows(file_path, counter.needs_visibility(), |window| {
            counter.visit(window)
        })? && let Some(count) = counter.finish()
        {
            print_json(Counts { count });
            return Ok(());
        }
    }
    let parse_error = |e: ParseError| CliError::new("PARSE_ERROR", e.message);
    if !count_only {
        if let Some(mut single) = plan.single() {
            if visit_lyx_windows(file_path, single.needs_visibility(), |window| {
                single.visit(window)
            })? && let Some((doc, region)) = single.finish().map_err(parse_error)?
            {
                print_nodes(
                    &doc,
                    doc.children(doc.root()),
                    &|_| region,
                    count,
                    text_only,
                    source_lines,
                );
                return Ok(());
            }
        } else if let Some(mut reader) = plan.reader()
            && visit_lyx_windows(file_path, reader.needs_visibility(), |window| {
                reader.visit(window)
            })?
            && let Some((batches, selected)) = reader.finish()
        {
            print_selected(
                Projection::new(batches, selected),
                count,
                text_only,
                source_lines,
            );
            return Ok(());
        }
    }
    let source = read_lyx_source(file_path)?;
    if count_only {
        if let Some(tally) = plan.counts(&source).map_err(parse_error)? {
            print_json(Counts {
                count: tally.finish(),
            });
            return Ok(());
        }
    } else if let Some(selected) = plan.select(&source).map_err(parse_error)? {
        print_selected(
            Projection::new(vec![ReadBatch::whole(source)], selected),
            count,
            text_only,
            source_lines,
        );
        return Ok(());
    }
    // Overlapping paths need their full multiplicity. Reuse the same
    // bytes, including when the input came from a pipe.
    let ast = parse_saved(source.into(), false)
        .map_err(parse_error)?
        .document;
    read_tree(&ast, selector, count, text_only, source_lines)
}

fn print_selected(rows: Projection, count: bool, text_only: bool, source_lines: bool) {
    if text_only {
        text::read_selected(&rows, count, source_lines);
    } else {
        print_json(Read {
            count: rows.count(),
            data: rows.selected(source_lines),
        });
    }
}

fn read_tree(
    ast: &Document,
    selector: Option<&str>,
    count: bool,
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

    if count && !text_only {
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
    print_nodes(ast, &nodes, &region, count, text_only, source_lines);
    Ok(())
}

fn print_nodes(
    ast: &Document,
    nodes: &[NodeId],
    region: &dyn Fn(NodeId) -> TextRegion,
    count: bool,
    text_only: bool,
    source_lines: bool,
) {
    if text_only {
        text::read_nodes(ast, nodes, region, count, source_lines);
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
}
