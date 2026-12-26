//! Read-only subtrees borrowed from the file. The scanner still checks every
//! delimiter before we print. Store selected ranges in preorder so overlapping
//! selections share the same nodes and each child list is a slice.
use super::common::{CliError, Sequence};
use crate::annotated::{ChildCounts, OutputNode};
use crate::ast::{Document, NodeId, Syntax};
use crate::parser::{TreeBuilder, visit_document};
use crate::query::Selection;
use crate::text_utils::{TextRegion, advance_region};
use crate::traversal::collects_text;
use serde::ser::{Serialize, SerializeSeq, Serializer};
use std::collections::HashMap;

/// Retain only the current outermost matched subtree. Nested matches
/// share it and are emitted in preorder, before the next sibling.
pub(super) fn visit_selected(
    source: &str,
    mut selector: Selection<'_>,
    mut visit: impl FnMut(&Document, NodeId, TextRegion),
) -> Result<(), CliError> {
    let mut tree = TreeBuilder::new();
    let mut selected_nodes = Vec::new();
    let mut root = None;
    visit_regions(source, usize::MAX, |depth, line, kind, region| {
        if root.is_some_and(|start| depth <= start) {
            for (id, region) in selected_nodes.drain(..) {
                visit(&tree.doc, id, region);
            }
            tree.clear();
            root = None;
        }
        let selected = selector.next_matches(kind);
        if selected || root.is_some() {
            let start = *root.get_or_insert(depth);
            let id = tree.push(depth - start, line, kind);
            if selected {
                selected_nodes.push((id, region.selected));
            }
        }
    })?;
    for (id, region) in selected_nodes {
        visit(&tree.doc, id, region);
    }
    Ok(())
}

struct Row<'a> {
    kind: Syntax<'a>,
    line: u32,
    region: ReadRegion,
    end: usize,
}

/// Selecting a raw inset setting directly gives it no change status.
/// When printing its enclosing subtree, the same line inherits the
/// region of its parent, just as it does in a dump.
#[derive(Clone, Copy)]
pub(super) struct ReadRegion {
    inherited: TextRegion,
    pub selected: TextRegion,
}

/// The same flat change state is needed by borrowed JSON and by text
/// excerpts. Closing a region restores the enclosing block's marker.
pub(super) fn visit_regions<'a>(
    text: &'a str,
    limit: usize,
    mut visit: impl FnMut(usize, u32, Syntax<'a>, ReadRegion),
) -> Result<(), CliError> {
    let mut regions = vec![(TextRegion::Current, TextRegion::Current, false)];
    visit_document(text, |depth, line, kind| {
        if depth > limit {
            return;
        }
        regions.truncate(depth + 1);
        let (inherited, current, in_layout) = regions[depth];
        let selected = if !in_layout && matches!(kind, Syntax::Text(_)) {
            TextRegion::Current
        } else {
            current
        };
        visit(
            depth,
            line,
            kind,
            ReadRegion {
                inherited: current,
                selected,
            },
        );
        match kind {
            Syntax::Block { tag, .. } => {
                regions.push((current, current, collects_text(tag, in_layout)))
            }
            Syntax::Property { key, .. } => {
                regions[depth].1 = advance_region(current, inherited, key);
            }
            _ => {}
        }
    })
    .map_err(|e| CliError::new("PARSE_ERROR", e.message))
}

pub(super) struct Projection<'a> {
    rows: Vec<Row<'a>>,
    matches: Vec<usize>,
    collapsed: HashMap<usize, ChildCounts>,
    pub depth: usize,
}

impl<'a> Projection<'a> {
    pub fn scan(
        text: &'a str,
        mut selector: Option<Selection<'_>>,
        limit: usize,
    ) -> Result<Self, CliError> {
        let mut data = Self {
            rows: vec![Row {
                kind: Syntax::Document,
                line: 0,
                region: ReadRegion {
                    inherited: TextRegion::Current,
                    selected: TextRegion::Current,
                },
                end: 1,
            }],
            matches: Vec::new(),
            collapsed: HashMap::new(),
            depth: 0,
        };
        let mut stack = vec![selector.is_none().then_some(0)];
        visit_regions(text, limit, |depth, line, kind, region| {
            data.close(&mut stack, depth + 1);
            let parent = stack[depth];
            if depth == limit {
                if let Some(index) = parent {
                    data.collapsed.entry(index).or_default().add(kind);
                }
                return;
            }

            let selected = selector
                .as_mut()
                .is_some_and(|query| query.next_matches(kind));
            let row = (selected || parent.is_some()).then(|| {
                let index = data.rows.len();
                data.rows.push(Row {
                    kind,
                    line,
                    region,
                    end: index + 1,
                });
                if selected {
                    data.matches.push(index);
                }
                index
            });
            if matches!(kind, Syntax::Block { .. }) {
                data.depth = data.depth.max(depth + 1);
                if depth + 1 == limit
                    && let Some(index) = row
                {
                    // Even an empty block has a "0 children" summary.
                    data.collapsed.entry(index).or_default();
                }
                stack.push(row);
            }
        })?;
        data.close(&mut stack, 0);
        Ok(data)
    }

    fn close(&mut self, stack: &mut Vec<Option<usize>>, keep: usize) {
        while stack.len() > keep {
            if let Some(index) = stack.pop().unwrap() {
                self.rows[index].end = self.rows.len();
            }
        }
    }

    pub fn document(&self) -> impl Serialize + '_ {
        self.node(0)
    }

    pub fn selected(&self, source_lines: bool) -> impl Serialize + '_ {
        Sequence(move || {
            self.matches.iter().map(move |&index| {
                let row = &self.rows[index];
                let mut node = self.node(index);
                node.region = Some(row.region.selected);
                node.line = (source_lines && row.line != 0).then_some(row.line);
                node
            })
        })
    }

    pub fn count(&self) -> usize {
        self.matches.len()
    }

    fn node(&self, index: usize) -> OutputNode<'_, Children<'_>> {
        let row = &self.rows[index];
        OutputNode {
            kind: row.kind,
            region: Some(row.region.inherited),
            line: None,
            children: Children(self, index),
        }
    }
}

struct Children<'a>(&'a Projection<'a>, usize);

impl Serialize for Children<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let &Self(tree, index) = self;
        if let Some(counts) = tree.collapsed.get(&index) {
            return counts.serialize(serializer);
        }
        let mut seq = serializer.serialize_seq(None)?;
        let mut child = index + 1;
        while child < tree.rows[index].end {
            seq.serialize_element(&tree.node(child))?;
            child = tree.rows[child].end;
        }
        seq.end()
    }
}
