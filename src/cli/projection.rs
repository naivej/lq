//! Read-only subtrees borrowed from the file. The scanner still checks every
//! delimiter before we print. Store selected ranges in preorder so overlapping
//! selections share the same nodes and each child list is a slice.
use super::common::{CliError, Sequence};
use crate::annotated::{ChildCounts, OutputNode};
use crate::ast::Syntax;
use crate::parser::visit_document;
use crate::query::Selection;
use crate::text_utils::{TextRegion, advance_region};
use serde::ser::{Serialize, SerializeSeq, Serializer};
use std::collections::HashMap;

struct Row<'a> {
    kind: Syntax<'a>,
    line: u32,
    region: TextRegion,
    end: usize,
}

/// The same flat change state is needed by borrowed JSON and by text
/// excerpts. Closing a region restores the enclosing block's marker.
pub(super) fn visit_regions<'a>(
    text: &'a str,
    limit: usize,
    mut visit: impl FnMut(usize, u32, Syntax<'a>, TextRegion),
) -> Result<(), CliError> {
    let mut regions = vec![(TextRegion::Current, TextRegion::Current)];
    visit_document(text, |depth, line, kind| {
        if depth > limit {
            return;
        }
        regions.truncate(depth + 1);
        let (inherited, current) = regions[depth];
        visit(depth, line, kind, current);
        match kind {
            Syntax::Block { .. } => regions.push((current, current)),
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
                region: TextRegion::Current,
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
        self.node(0, false)
    }

    pub fn selected(&self, source_lines: bool) -> impl Serialize + '_ {
        Sequence(move || {
            self.matches
                .iter()
                .map(move |&index| self.node(index, source_lines))
        })
    }

    pub fn count(&self) -> usize {
        self.matches.len()
    }

    fn node(&self, index: usize, source_lines: bool) -> impl Serialize + '_ {
        let row = &self.rows[index];
        OutputNode {
            kind: row.kind,
            region: Some(row.region),
            line: (source_lines && row.line != 0).then_some(row.line),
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
            seq.serialize_element(&tree.node(child, false))?;
            child = tree.rows[child].end;
        }
        seq.end()
    }
}
