//! Sparse trees for Outline discovery and single change lookups.
//! Keep inset parameters, TeX evidence and the marker in force at each
//! nested block. Count the remaining change openers against their layout.
//! A scoped request can select arbitrary text, so it uses the complete tree.

use crate::ast::{Document, NodeId, Syntax};
use crate::parser::{ParseError, TreeBuilder, visit_document};
use crate::text_utils::is_change_marker_key;
use crate::tracked_changes::{is_change_closer, is_change_opener};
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

pub(super) struct ChangePick {
    pub doc: Document,
    pub marker: Option<NodeId>,
}

/// Keep every structural node for stable selectors, including the parents
/// of hidden changes. Count ordinary paragraph markers in saved order.
/// Once we reach the requested one, keep its contents through the closing
/// marker, including nested insets and adjacent edits by the same author.
///
/// Other ways to enter the Changes list (e.g. table axes or AddToToc)
/// remain present. The caller checks that our candidate is the first
/// surviving entry before using this projection.
pub(super) fn pick_change(text: &str, nth: usize) -> Result<Option<ChangePick>, ParseError> {
    let mut tree = TreeBuilder::new();
    let mut parents = Vec::new();
    let mut documents = 0;
    let mut bodies = 0;
    let mut remaining = nth;
    let mut marker = None;
    let mut capture = None;
    visit_document(text, |depth, line, kind| {
        parents.truncate(depth);
        if capture.is_some_and(|start| depth < start) {
            capture = None;
        }
        if let Syntax::Block { tag, .. } = kind {
            if depth == 0 && tag == "document" {
                documents += 1;
            }
            if parents == ["document"] && tag == "body" {
                bodies += 1;
            }
            parents.push(tag);
        } else if capture == Some(depth)
            && matches!(kind, Syntax::Property { key, .. } if is_change_closer(key))
        {
            capture = None;
        } else if capture.is_none()
            && parents.starts_with(&["document", "body"])
            && parents.last() == Some(&"layout")
        {
            if let Syntax::Property { key, .. } = kind
                && is_change_opener(key)
                && remaining != 0
            {
                remaining -= 1;
                if remaining == 0 {
                    marker = Some(tree.push(depth, line, kind));
                    capture = Some(depth);
                }
            }
            return;
        }
        tree.push(depth, line, kind);
    })?;
    Ok((documents == 1 && bodies == 1).then_some(ChangePick {
        doc: tree.doc,
        marker,
    }))
}
