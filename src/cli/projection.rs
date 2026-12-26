//! Read-only subtrees borrowed from the file. The scanner still checks every
//! delimiter before we print. Store selected ranges in preorder so overlapping
//! selections share the same nodes and each child list is a slice.
use super::common::{CliError, Sequence};
use crate::annotated::{ChildCounts, OutputNode, advance_region};
use crate::ast::Syntax;
use crate::parser::visit_document;
use crate::query::StructuralSelector;
use crate::text_utils::TextRegion;
use serde::ser::{Serialize, SerializeSeq, Serializer};
use std::collections::HashMap;

struct Row<'a> {
    kind: Syntax<'a>,
    line: u32,
    region: TextRegion,
    end: usize,
}

struct Frame {
    row: Option<usize>,
    inherited: TextRegion,
    current: TextRegion,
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
        selector: Option<&StructuralSelector>,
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
        let mut stack = vec![Frame {
            row: selector.is_none().then_some(0),
            inherited: TextRegion::Current,
            current: TextRegion::Current,
        }];
        visit_document(text, |depth, line, kind| {
            if depth > limit {
                return;
            }
            data.close(&mut stack, depth + 1);
            let parent = &mut stack[depth];
            if depth == limit {
                if let Some(index) = parent.row {
                    data.collapsed.entry(index).or_default().add(kind);
                }
                return;
            }

            let selected = selector.is_some_and(|query| query.matches(kind));
            let row = (selected || parent.row.is_some()).then(|| {
                let index = data.rows.len();
                data.rows.push(Row {
                    kind,
                    line,
                    region: parent.current,
                    end: index + 1,
                });
                if selected {
                    data.matches.push(index);
                }
                index
            });
            match kind {
                Syntax::Block { .. } => {
                    data.depth = data.depth.max(depth + 1);
                    if depth + 1 == limit
                        && let Some(index) = row
                    {
                        // Even an empty block has a "0 children" summary.
                        data.collapsed.entry(index).or_default();
                    }
                    let inherited = parent.current;
                    stack.push(Frame {
                        row,
                        inherited,
                        current: inherited,
                    });
                }
                Syntax::Property { key, .. } => {
                    parent.current = advance_region(parent.current, parent.inherited, key);
                }
                _ => {}
            }
        })
        .map_err(|e| CliError::new("PARSE_ERROR", e.message))?;
        data.close(&mut stack, 0);
        Ok(data)
    }

    fn close(&mut self, stack: &mut Vec<Frame>, keep: usize) {
        while stack.len() > keep {
            if let Some(index) = stack.pop().unwrap().row {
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
