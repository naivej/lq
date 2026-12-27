//! Replay a checked selection. Each serializer consumes only the children
//! it is printing. When a descendant is selected too, remember where it
//! starts so it can also be emitted as an independent result.
#[cfg(test)]
mod tests;

use crate::annotated::OutputNode;
use crate::ast::{NodeId, Syntax};
use crate::parser::TreeBuilder;
use crate::query::{ReadBatch, Selection};
use crate::text_utils::TextRegion;
use serde::ser::{Serialize, SerializeSeq, Serializer};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::iter::Peekable;

pub(super) struct Projection {
    batches: Vec<ReadBatch>,
    selected: Vec<Selection>,
}

#[derive(Clone, Copy)]
pub(super) struct Row<'a> {
    pub kind: Syntax<'a>,
    pub line: u32,
    pub depth: usize,
    connected: bool,
    inherited: TextRegion,
    pub selected: Option<TextRegion>,
}

impl Projection {
    pub fn new(batches: Vec<ReadBatch>, selected: Vec<Selection>) -> Self {
        Self { batches, selected }
    }

    pub fn count(&self) -> usize {
        self.selected.iter().map(Selection::count).sum()
    }

    pub fn rows(&self) -> impl Iterator<Item = Row<'_>> + Clone {
        self.selected
            .iter()
            .flat_map(move |group| self.group(group))
    }

    fn group<'s>(&'s self, group: &'s Selection) -> impl Iterator<Item = Row<'s>> + Clone {
        self.batches
            .iter()
            .flat_map(move |batch| {
                let mut regions = batch.regions.clone();
                (batch.first..).zip(batch.source.events()).map(
                    move |(index, (depth, line, kind))| {
                        let (current, region) = regions.event(depth, kind);
                        (
                            index,
                            Row {
                                connected: true,
                                kind,
                                line,
                                depth,
                                inherited: current,
                                selected: group.contains(index).then_some(region),
                            },
                        )
                    },
                )
            })
            .scan(None, |next, (index, mut row)| {
                // Events on the far side of an omitted window can be deeper
                // without belonging to the previous match.
                row.connected = *next == Some(index);
                *next = Some(index + 1);
                Some(row)
            })
    }

    pub fn cursor(&self) -> Cursor<impl Iterator<Item = Row<'_>> + Clone> {
        Cursor {
            rows: self.rows().peekable(),
            nested: None,
            leaves: VecDeque::new(),
        }
    }

    pub fn selected(&self, lines: bool) -> impl Serialize + '_ {
        Results {
            projection: self,
            lines,
        }
    }
}

struct Results<'s> {
    projection: &'s Projection,
    lines: bool,
}

pub(super) struct Cursor<I: Iterator> {
    rows: Peekable<I>,
    nested: Option<Peekable<I>>,
    leaves: VecDeque<I::Item>,
}

impl<'a, I: Iterator<Item = Row<'a>> + Clone> Cursor<I> {
    pub fn next_selected(&mut self) -> Option<Row<'a>> {
        if let Some(leaf) = self.leaves.pop_front() {
            return Some(leaf);
        }
        if let Some(resume) = self.nested.take() {
            self.rows = resume;
        }
        self.rows.find(|row| row.selected.is_some())
    }

    pub fn materialize(&mut self, row: Row<'a>, tree: &mut TreeBuilder) -> NodeId {
        tree.clear();
        let root = tree.push(0, row.line, row.kind);
        if !matches!(row.kind, Syntax::Block { .. }) {
            return root;
        }
        while let Some(child) = self.descendant(row.depth) {
            tree.push(child.depth - row.depth, child.line, child.kind);
        }
        root
    }

    pub fn descendant(&mut self, depth: usize) -> Option<Row<'a>> {
        self.next_if(|next| next > depth)
    }

    fn child(&mut self, depth: usize) -> Option<Row<'a>> {
        self.next_if(|next| next == depth)
    }

    fn next_if(&mut self, test: impl FnOnce(usize) -> bool) -> Option<Row<'a>> {
        let row = self.rows.peek()?;
        if !row.connected || !test(row.depth) {
            return None;
        }
        if row.selected.is_some() && self.nested.is_none() {
            // A paragraph and its formatting properties are often requested
            // together. Reuse the selected leaves already parsed for the parent.
            // For a nested subtree or a long run, resume at the first row we
            // didn't keep. No other row can overtake that saved position.
            if !matches!(row.kind, Syntax::Block { .. }) && self.leaves.len() < 64 {
                self.leaves.push_back(*row);
            } else {
                self.nested = Some(self.rows.clone());
            }
        }
        self.rows.next()
    }
}

impl Serialize for Results<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let cursor = RefCell::new(self.projection.cursor());
        let mut seq = serializer.serialize_seq(Some(self.projection.count()))?;
        loop {
            let Some(row) = cursor.borrow_mut().next_selected() else {
                break;
            };
            seq.serialize_element(&OutputNode {
                kind: row.kind,
                region: row.selected,
                line: self.lines.then_some(row.line),
                children: Children(&cursor, row.depth + 1),
            })?;
        }
        seq.end()
    }
}

struct Children<'a, I: Iterator>(&'a RefCell<Cursor<I>>, usize);

impl<'s, I: Iterator<Item = Row<'s>> + Clone> Serialize for Children<'_, I> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_seq(None)?;
        loop {
            let Some(row) = self.0.borrow_mut().child(self.1) else {
                break;
            };
            seq.serialize_element(&OutputNode {
                kind: row.kind,
                region: Some(row.inherited),
                line: None,
                children: Children(self.0, self.1 + 1),
            })?;
        }
        seq.end()
    }
}
