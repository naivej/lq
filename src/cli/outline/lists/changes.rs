//! Emit independent change rows straight from saved runs. A custom
//! AddToToc may put a change inside a larger group, in which case the
//! same row becomes an ordinary entry until its group is complete.

use super::{Catalog, Entry, Group, Output, Part, Source};
use crate::ast::{NodeId, Syntax};
use crate::excerpt::extract_children_text;
use crate::tracked_changes::{
    is_change_opener, paragraph_break_marker, parse_change_marker, scan_region_end,
};
use serde::Serialize;
use std::collections::HashMap;

pub(super) struct Change<'a> {
    pub node: NodeId,
    pub host: NodeId,
    pub marker: Option<&'a str>,
    pub kind: &'a str,
    pub snippet: &'a str,
    pub paragraph_break: bool,
    pub axis: Option<(&'static str, usize)>,
}

#[derive(Serialize)]
pub(super) struct Row<'a> {
    at: String,
    author: i32,
    author_name: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    column: Option<usize>,
    kind: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    line: Option<u32>,
    nth: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    paragraph_break: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    row: Option<usize>,
    snippet: &'a str,
    ts: String,
}

impl Change<'_> {
    pub(super) fn row<'a>(
        &'a self,
        source: &Source<'_>,
        nth: usize,
        authors: &'a HashMap<i32, String>,
    ) -> Row<'a> {
        let marker = parse_change_marker(self.marker);
        let axis = |name| self.axis.filter(|(kind, _)| *kind == name).map(|(_, i)| i);
        Row {
            at: source.at(self.host),
            author: marker.author_id,
            author_name: authors.get(&marker.author_id).map(String::as_str),
            column: axis("column"),
            kind: self.kind,
            line: source.line(self.node),
            nth,
            paragraph_break: self.paragraph_break.then_some(true),
            row: axis("row"),
            snippet: self.snippet,
            ts: marker.ts,
        }
    }

    fn write(self, source: &Source<'_>, nth: usize, catalog: &mut Catalog<'_>) -> bool {
        if let Output::List {
            emit: Some(emit),
            entries,
            ..
        } = &mut catalog.output
            && entries.is_empty()
        {
            return emit(Part::Change {
                nth,
                change: self,
                authors: &catalog.authors,
            });
        }
        let value =
            serde_json::to_value(self.row(source, nth, &catalog.authors)).expect("change row");
        catalog.push(nth, Entry::leaf(self.node, value));
        true
    }
}

fn host(source: &Source<'_>, node: NodeId) -> Option<NodeId> {
    source.addresses.ancestors(node).find(|&id| {
        matches!(
            source.doc.kind(id),
            Syntax::Block {
                tag: "layout" | "inset",
                ..
            }
        )
    })
}

/// Sibling positions and change boundaries are local to each block.
#[derive(Default)]
pub(super) struct Runs<'a> {
    nodes: &'a [NodeId],
    table: Option<NodeId>,
    row: usize,
    column: usize,
    end: usize,
    break_at: Option<NodeId>,
}

impl<'a> Runs<'a> {
    pub(super) fn new(nodes: &'a [NodeId], table: Option<NodeId>) -> Self {
        Self {
            nodes,
            table,
            ..Self::default()
        }
    }

    pub(super) fn visit(
        &mut self,
        source: &Source<'_>,
        position: usize,
        kind: Syntax<'_>,
        catalog: &mut Catalog<'_>,
    ) -> bool {
        let nodes = self.nodes;
        let node = nodes[position];
        if let Syntax::Property { key, value } = kind
            && is_change_opener(key)
            && let Some(host) = host(source, node)
            && let Some(nth) = catalog.register("change", node, Group::Independent(1))
        {
            // Until the closer or a different author/kind, every
            // marker ends at the same boundary, even across dates.
            if position >= self.end {
                let end = scan_region_end(source.doc, nodes, position + 1, key, true);
                self.end = end.closer.or(end.next_opener).unwrap_or(nodes.len());
                if self.end == nodes.len() {
                    self.break_at = paragraph_break_marker(source.doc, host).map(|(id, _)| id);
                }
            }
            let region = nodes[position + 1..self.end].iter().copied();
            let snippet = extract_children_text(source.doc, region, 200, false);
            let change = Change {
                node,
                host,
                marker: value,
                kind: &key["change_".len()..],
                snippet: snippet.trim(),
                paragraph_break: self.break_at == Some(node),
                axis: None,
            };
            if !change.write(source, nth, catalog) {
                return false;
            }
        }
        if let Some(table) = self.table
            && let Syntax::Text(text) = kind
            && let Some((axis, index)) = table_axis_position(text, &mut self.row, &mut self.column)
            && let Some(raw) = crate::table::xml_attr(text, "change")
            && let Some((kind @ ("inserted" | "deleted"), marker)) =
                raw.split_once(char::is_whitespace)
            && let Some(nth) = catalog.register("change", node, Group::Independent(1))
        {
            let change = Change {
                node,
                host: table,
                marker: Some(marker.trim_start()),
                kind,
                snippet: &format!("Table {axis} {index}"),
                paragraph_break: false,
                axis: Some((axis, index)),
            };
            if !change.write(source, nth, catalog) {
                return false;
            }
        }

        true
    }
}

fn table_axis_position(
    text: &str,
    row: &mut usize,
    column: &mut usize,
) -> Option<(&'static str, usize)> {
    let text = text.trim_start();
    if text.starts_with("<row ") || text.starts_with("<row>") {
        *row += 1;
        Some(("row", *row))
    } else if text.starts_with("<column ") || text.starts_with("<column>") {
        *column += 1;
        Some(("column", *column))
    } else {
        None
    }
}
