//! Outline discovery only needs structure, not the text of every paragraph.
//! Keep inset parameters, TeX evidence and the marker in force at each
//! nested block. Count the remaining change openers against their layout.
//! A scoped request can select arbitrary text, so it uses the complete tree.

use crate::ast::{Document, NodeId, Syntax};
use crate::parser::{ParseError, TreeBuilder, visit_document};
use crate::text_utils::is_change_marker_key;
use crate::tracked_changes::is_change_opener;
use std::collections::HashMap;

#[derive(Clone, Copy)]
enum Context {
    Literal,
    Body,
    Paragraph(NodeId),
}

struct Frame<'a> {
    context: Context,
    pending: Option<(u32, Syntax<'a>)>,
}

impl Frame<'_> {
    fn new(context: Context) -> Self {
        Self {
            context,
            pending: None,
        }
    }
}

pub(super) fn parse(text: &str) -> Result<(Document, HashMap<NodeId, usize>), ParseError> {
    let mut tree = TreeBuilder::new();
    let mut frames = vec![Frame::new(Context::Literal)];
    let mut skipped = HashMap::new();
    visit_document(text, |depth, line, kind| {
        frames.truncate(depth + 1);
        let frame = &mut frames[depth];
        if let Context::Paragraph(layout) = frame.context {
            match kind {
                Syntax::Text(_) => return,
                Syntax::Property { key, .. } if is_change_marker_key(key) => {
                    if is_change_opener(key) {
                        *skipped.entry(layout).or_default() += 1;
                    }
                    frame.pending = Some((line, kind));
                    return;
                }
                Syntax::Block { .. } => {
                    // Each change replaces the previous one. Only the last
                    // between two blocks can affect a reference or Include.
                    if let Some((start, marker)) = frame.pending.take() {
                        if let Syntax::Property { key, .. } = marker
                            && is_change_opener(key)
                        {
                            *skipped.get_mut(&layout).unwrap() -= 1;
                        }
                        tree.push(depth, start, marker);
                    }
                }
                _ => {}
            }
        }
        let id = tree.push(depth, line, kind);
        if let Syntax::Block { tag, args, .. } = kind {
            let context = match (frame.context, tag, args) {
                (_, "body", _) => Context::Body,
                (Context::Literal, ..) => Context::Literal,
                (_, "inset", Some(value))
                    if matches!(value.split_whitespace().next(), Some("ERT" | "Formula")) =>
                {
                    Context::Literal
                }
                (_, "layout", Some(_)) => Context::Paragraph(id),
                _ => Context::Body,
            };
            frames.push(Frame::new(context));
        }
    })?;
    Ok((tree.doc, skipped))
}
