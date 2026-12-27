//! Replay a checked selection. Each serializer consumes only the children
//! it is printing. When a descendant is selected too, remember where it
//! starts so it can also be emitted as an independent result.
use crate::annotated::OutputNode;
use crate::ast::{Document, NodeId, Syntax};
use crate::parser::{TreeBuilder, stream::SavedWindow};
use crate::query::Selection;
use crate::text_utils::{TextRegion, advance_region};
use crate::traversal::collects_text;
use serde::ser::{Serialize, SerializeSeq, Serializer};
use std::cell::RefCell;
use std::iter::Peekable;

pub(super) struct Projection {
    source: SavedWindow,
    selected: Selection,
}

#[derive(Clone, Copy)]
pub(super) struct Row<'a> {
    pub kind: Syntax<'a>,
    pub line: u32,
    depth: usize,
    inherited: TextRegion,
    pub selected: Option<TextRegion>,
}

impl Projection {
    pub fn new(text: String, selected: Selection) -> Self {
        Self {
            source: SavedWindow::validated(text),
            selected,
        }
    }

    pub fn count(&self) -> usize {
        self.selected.count()
    }

    pub fn rows(&self) -> impl Iterator<Item = Row<'_>> + Clone {
        let mut regions = vec![(TextRegion::Current, TextRegion::Current, false)];
        self.source
            .events()
            .enumerate()
            .map(move |(index, (depth, line, kind))| {
                regions.truncate(depth + 1);
                let (inherited, current, in_layout) = regions[depth];
                // A raw inset setting has no status of its own. The same text
                // in the enclosing subtree inherits the status of its parent.
                let region = if !in_layout && matches!(kind, Syntax::Text(_)) {
                    TextRegion::Current
                } else {
                    current
                };
                match kind {
                    Syntax::Block { tag, .. } => {
                        regions.push((current, current, collects_text(tag, in_layout)))
                    }
                    Syntax::Property { key, .. } => {
                        regions[depth].1 = advance_region(current, inherited, key)
                    }
                    _ => {}
                }
                Row {
                    kind,
                    line,
                    depth,
                    inherited: current,
                    selected: self.selected.contains(index).then_some(region),
                }
            })
    }

    /// Excerpts need an editable-style view of at most one selected tree.
    /// Nested matches share that tree in their original order.
    pub fn visit(&self, mut emit: impl FnMut(&Document, NodeId, TextRegion)) {
        let mut tree = TreeBuilder::new();
        let mut selected = Vec::new();
        let mut rows = self.rows().peekable();
        while let Some(row) = rows.next() {
            let Some(region) = row.selected else { continue };
            let id = tree.push(0, row.line, row.kind);
            selected.push((id, region));
            while let Some(child) = rows.next_if(|child| child.depth > row.depth) {
                let id = tree.push(child.depth - row.depth, child.line, child.kind);
                if let Some(region) = child.selected {
                    selected.push((id, region));
                }
            }
            for (id, region) in selected.drain(..) {
                emit(&tree.doc, id, region);
            }
            tree.clear();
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

struct Cursor<I: Iterator> {
    rows: Peekable<I>,
    nested: Option<Peekable<I>>,
}

impl<'a, I: Iterator<Item = Row<'a>> + Clone> Cursor<I> {
    fn next_selected(&mut self) -> Option<Row<'a>> {
        if let Some(resume) = self.nested.take() {
            self.rows = resume;
        }
        self.rows.find(|row| row.selected.is_some())
    }

    fn child(&mut self, depth: usize) -> Option<Row<'a>> {
        let row = self.rows.peek()?;
        if row.depth != depth {
            return None;
        }
        if row.selected.is_some() && self.nested.is_none() {
            self.nested = Some(self.rows.clone());
        }
        self.rows.next()
    }
}

impl Serialize for Results<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let cursor = RefCell::new(Cursor {
            rows: self.projection.rows().peekable(),
            nested: None,
        });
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
