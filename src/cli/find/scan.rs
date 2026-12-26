//! Find in the borrowed source. Retain only open paragraphs, and keep
//! validating delimiters even when every open paragraph already matched.
use super::{Pattern, Query, Search};
use crate::address::{BlockId, SourceAddresses};
use crate::ast::Syntax;
use crate::parser::{DocumentSection, ParseError, TreeBuilder, visit_document};
use crate::prose::Prose;
use crate::text_utils::{ChangeContext, branches::HiddenInsets};
use serde::{Serialize, Serializer, ser::SerializeSeq};

struct Frame<'a> {
    line: u32,
    changes: ChangeContext,
    search: Option<Search<'a>>,
}

/// Number of owners with a hit. A file without a document/body envelope
/// uses the tree walker's fragment rules instead.
pub(super) fn search(
    source: &str,
    pattern: &Pattern<'_>,
    word: bool,
    mut hits: Option<&mut Vec<u32>>,
) -> Result<Option<(usize, HiddenInsets)>, ParseError> {
    let hidden = HiddenInsets::scan(source)?;
    let mut frames: Vec<Frame<'_>> = Vec::new();
    let mut total = 0;
    let mut close = |frames: &mut Vec<Frame<'_>>, keep| {
        while frames.len() > keep {
            let frame = frames.pop().unwrap();
            if let Some(mut search) = frame.search
                && search.finish(pattern, word)
            {
                total += 1;
                if let Some(lines) = &mut hits {
                    lines.push(frame.line);
                }
            }
        }
    };

    let mut section = DocumentSection::default();
    let mut body = false;
    visit_document(source, |depth, line, kind| {
        if !section.visit(depth, kind, "body") {
            return;
        }
        if depth == 1 {
            body = true;
            frames.push(Frame {
                line,
                changes: ChangeContext::CURRENT,
                search: None,
            });
            return;
        }
        close(&mut frames, depth - 1);
        // No frame inside a deleted or non-output inset, or outside the body.
        let Some(parent) = frames.get_mut(depth - 2) else {
            return;
        };
        let accepted = !parent.changes.deleted();
        if let Some(search) = &mut parent.search {
            search.node(kind, accepted, pattern, word);
        }
        match kind {
            Syntax::Property { key, .. } => parent.changes.advance(key),
            Syntax::Block { tag, args, .. }
                if accepted
                    && !matches!(tag, "header" | "preamble")
                    && !hidden.hidden(line, tag, args) =>
            {
                let ert = tag == "inset" && args.is_some_and(|arg| arg.trim() == "ERT");
                let changes = parent.changes.enter();
                frames.push(Frame {
                    line,
                    changes,
                    search: (tag == "layout" || ert).then(|| Search::new(ert)),
                });
            }
            _ => {}
        }
    })?;
    close(&mut frames, 0);
    Ok(body.then_some((total, hidden)))
}

/// Relative to the outermost matched owner, so nested matches share
/// one copy of the syntax. The text itself stays in the input buffer.
struct Row<'a> {
    depth: usize,
    line: u32,
    kind: Syntax<'a>,
    address: Option<BlockId>,
}

pub(super) struct Excerpts<'a> {
    query: Query<'a>,
    hidden: HiddenInsets,
    addresses: SourceAddresses<'a>,
    rows: Vec<Row<'a>>,
}

pub(super) fn excerpts<'a>(
    source: &'a str,
    hits: &mut [u32],
    query: Query<'a>,
    hidden: HiddenInsets,
) -> Result<Excerpts<'a>, ParseError> {
    hits.sort_unstable();
    let mut hits = hits.iter().copied().peekable();
    let mut addresses = SourceAddresses::default();
    let mut rows = Vec::new();
    let mut outer = None;
    visit_document(source, |depth, line, kind| {
        if outer.is_some_and(|start| depth <= start) {
            outer = None;
        }
        let block = addresses.record(depth, kind);
        let address = if hits.next_if_eq(&line).is_some() {
            outer.get_or_insert(depth);
            block
        } else {
            None
        };
        if let Some(start) = outer {
            rows.push(Row {
                depth: depth - start,
                line,
                kind,
                address,
            });
        }
    })?;
    addresses.finish();
    Ok(Excerpts {
        query,
        hidden,
        addresses,
        rows,
    })
}

impl Serialize for Excerpts<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut paragraphs = serializer.serialize_seq(None)?;
        let mut tree = TreeBuilder::new();
        let mut owners = Vec::new();
        for rows in self.rows.chunk_by(|_, next| next.depth > 0) {
            // A single ordinary line already has the desired text and
            // source position. Only structured excerpts need a tree.
            if let [owner, child] = rows
                && let Syntax::Block { tag: "layout", .. } = owner.kind
                && let Some(address) = owner.address
                && let Syntax::Text(text) = child.kind
                && !text.contains("\\SpecialChar")
            {
                self.query.plain(
                    &mut paragraphs,
                    self.addresses.visible_selector(address),
                    text,
                    owner.line,
                    child.line,
                )?;
                continue;
            }
            for row in rows {
                let node = tree.push(row.depth, row.line, row.kind);
                if let Some(address) = row.address {
                    owners.push((node, address));
                }
            }
            let prose = Prose::scanned(&tree.doc, &self.hidden);
            for (node, address) in owners.drain(..) {
                self.query
                    .paragraph(&mut paragraphs, &tree.doc, &prose, node, || {
                        self.addresses.visible_selector(address)
                    })?;
            }
            tree.clear();
        }
        paragraphs.end()
    }
}
