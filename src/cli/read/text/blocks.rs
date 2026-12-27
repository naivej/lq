//! The full text of a block need not fit in memory. Keep its open
//! paragraph boundaries and defer trailing whitespace until the next
//! visible run decides whether to keep it or insert a single newline.
use crate::ast::Syntax;
use crate::cli::projection::{Cursor, Row};
use crate::excerpt::{extract_all_text, leaf};
use crate::parser::TreeBuilder;
use std::fmt::{self, Write};

#[derive(Default)]
struct Level {
    paragraph: bool,
    after_paragraph: bool,
    start: usize,
    inherited_marker: bool,
    marker: bool,
}

#[derive(Default)]
pub(super) struct Blocks {
    levels: Vec<Level>,
    whitespace: String,
    boundary: Option<(usize, usize)>,
    visible: usize,
}

impl Blocks {
    pub fn write<'s, I: Iterator<Item = Row<'s>> + Clone>(
        &mut self,
        root: Row<'s>,
        cursor: &mut Cursor<I>,
        tree: &mut TreeBuilder,
        out: &mut impl Write,
    ) -> fmt::Result {
        write!(out, "{} ", root.kind.label())?;
        self.levels.push(Level::default());
        self.visible = 0;
        self.whitespace.clear();
        self.boundary = None;
        while let Some(row) = cursor.descendant(root.depth) {
            self.close_to(row.depth - root.depth, out)?;
            let parent = self.levels.last_mut().unwrap();
            match row.kind {
                Syntax::Block { tag: "inset", .. } => {
                    let id = cursor.materialize(row, tree);
                    let value = extract_all_text(&tree.doc, id, usize::MAX, parent.marker);
                    parent.after_paragraph = false;
                    self.push(&value, out)?;
                }
                Syntax::Block { tag, .. } => {
                    let paragraph = matches!(tag, "layout" | "deeper");
                    let marker = parent.marker;
                    if paragraph && parent.after_paragraph {
                        self.boundary = Some((self.levels.len(), self.whitespace.len()));
                    }
                    self.levels.push(Level {
                        paragraph,
                        after_paragraph: false,
                        start: self.visible,
                        inherited_marker: marker,
                        marker,
                    });
                }
                kind => {
                    let (value, marker) = leaf(kind, parent.marker);
                    parent.marker = marker;
                    let before = self.visible;
                    self.push(value, out)?;
                    if self.visible != before {
                        self.levels.last_mut().unwrap().after_paragraph = false;
                    }
                }
            }
        }
        self.close_to(0, out)
    }

    fn close_to(&mut self, depth: usize, out: &mut impl Write) -> fmt::Result {
        while self.levels.len() > depth {
            let level = self.levels.pop().unwrap();
            if level.marker && !level.inherited_marker {
                self.push("}", out)?;
            }
            if level.start != self.visible {
                if let Some(parent) = self.levels.last_mut() {
                    parent.after_paragraph = level.paragraph;
                }
            } else if self.boundary.is_some_and(|(at, _)| at == self.levels.len()) {
                // An empty paragraph has no effect on the surrounding gap.
                self.boundary = None;
            }
        }
        Ok(())
    }

    fn push(&mut self, text: &str, out: &mut impl Write) -> fmt::Result {
        let text = if self.visible == 0 {
            text.trim_start()
        } else {
            text
        };
        if text.is_empty() {
            return Ok(());
        }
        let content = text.trim_end();
        if !content.is_empty() {
            let from = if let Some((_, offset)) = self.boundary.take() {
                out.write_char('\n')?;
                offset
            } else {
                0
            };
            out.write_str(&self.whitespace[from..])?;
            self.whitespace.clear();
            out.write_str(content)?;
            self.visible += 1;
        }
        self.whitespace.push_str(&text[content.len()..]);
        Ok(())
    }
}
