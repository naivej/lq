//! Find in the borrowed source. Retain only open paragraphs, and keep
//! validating delimiters even when every open paragraph already matched.
mod capture;
pub(super) use capture::Capture;
#[cfg(test)]
mod tests;

use super::{Pattern, Query, Search};
use crate::address::{BlockId, SourceAddresses};
use crate::ast::Syntax;
use crate::parser::stream::Window;
use crate::parser::{DocumentSection, ParseError, TreeBuilder, visit_document};
use crate::prose::Prose;
use crate::query::BlockScope;
use crate::text_utils::{ChangeContext, branches::HiddenInsets};
use serde::{Serialize, Serializer, ser::SerializeSeq};

struct Frame<'a> {
    line: u32,
    changes: ChangeContext,
    search: Option<Search<'a>>,
}

/// Track the open prose owners in one pass. The same walker serves the
/// line index for excerpts and the count-only path.
struct Walker<'p> {
    pattern: &'p Pattern<'p>,
    word: bool,
    hidden: HiddenInsets,
    scope: Option<&'p mut BlockScope>,
    hits: Option<&'p mut Vec<u32>>,
    section: DocumentSection,
    body: bool,
    total: usize,
}

impl<'p> Walker<'p> {
    fn new(
        pattern: &'p Pattern<'p>,
        word: bool,
        hidden: HiddenInsets,
        scope: Option<&'p mut BlockScope>,
        hits: Option<&'p mut Vec<u32>>,
    ) -> Self {
        Self {
            pattern,
            word,
            hidden,
            scope,
            hits,
            section: DocumentSection::default(),
            body: false,
            total: 0,
        }
    }

    fn close(&mut self, frames: &mut Vec<Frame<'_>>, keep: usize) {
        while frames.len() > keep {
            let frame = frames.pop().unwrap();
            if let Some(mut search) = frame.search
                && search.finish(self.pattern, self.word)
            {
                self.total += 1;
                if let Some(lines) = &mut self.hits {
                    lines.push(frame.line);
                }
            }
        }
    }

    fn event<'a>(
        &mut self,
        frames: &mut Vec<Frame<'a>>,
        depth: usize,
        line: u32,
        kind: Syntax<'a>,
    ) {
        // An enclosing document or body can be the selected root. An
        // explicit arm may also start inside a private branch or note.
        let selected = match (self.scope.as_mut(), kind) {
            (Some(scope), Syntax::Block { tag, args, .. }) => {
                scope.enter(depth, kind, self.hidden.hidden(line, tag, args))
            }
            _ => true,
        };
        if !self.section.visit(depth, kind, "body") {
            return;
        }
        if depth == 1 {
            self.body = true;
            frames.push(Frame {
                line,
                changes: ChangeContext::CURRENT,
                search: None,
            });
            return;
        }
        self.close(frames, depth - 1);
        // No frame inside a deleted inset or an implicitly hidden one.
        let Some(parent) = frames.get_mut(depth - 2) else {
            return;
        };
        let accepted = !parent.changes.deleted();
        if let Some(search) = &mut parent.search {
            search.node(kind, accepted, self.pattern, self.word);
        }
        match kind {
            Syntax::Property { key, .. } => parent.changes.advance(key),
            Syntax::Block { tag, args, .. }
                if accepted
                    && !matches!(tag, "header" | "preamble")
                    && (self.scope.is_some() || !self.hidden.hidden(line, tag, args)) =>
            {
                let ert = tag == "inset" && args.is_some_and(|arg| arg.trim() == "ERT");
                let changes = parent.changes.enter();
                frames.push(Frame {
                    line,
                    changes,
                    search: (selected && (tag == "layout" || ert)).then(|| Search::new(ert)),
                });
            }
            _ => {}
        }
    }
}

/// A file without a document/body envelope uses the tree walker's
/// fragment rules instead.
pub(super) fn search(
    source: &str,
    pattern: &Pattern<'_>,
    word: bool,
    scope: Option<&mut BlockScope>,
    hits: Option<&mut Vec<u32>>,
) -> Result<Option<(usize, HiddenInsets)>, ParseError> {
    let mut walk = Walker::new(pattern, word, HiddenInsets::scan(source)?, scope, hits);
    let mut frames = Vec::new();
    visit_document(source, |depth, line, kind| {
        walk.event(&mut frames, depth, line, kind)
    })?;
    walk.close(&mut frames, 0);
    Ok(walk.body.then_some((walk.total, walk.hidden)))
}

pub(super) struct WindowSearch<'p> {
    walk: Walker<'p>,
    frames: Vec<Frame<'static>>,
    windows: Option<&'p mut capture::Windows>,
}

impl<'p> WindowSearch<'p> {
    pub(super) fn new(
        pattern: &'p Pattern<'p>,
        word: bool,
        scope: Option<&'p mut BlockScope>,
        capture: Option<&'p mut Capture>,
    ) -> Self {
        let (hits, windows) = capture.map(|c| (&mut c.hits, &mut c.windows)).unzip();
        Self {
            walk: Walker::new(pattern, word, HiddenInsets::default(), scope, hits),
            windows,
            frames: Vec::new(),
        }
    }

    pub(super) fn visit<'a>(&mut self, window: Window<'a>) -> Result<(), ParseError> {
        let mut frames: Vec<Frame<'a>> = std::mem::take(&mut self.frames);
        let before = self.walk.total;
        let mut openings = self.windows.as_mut().map(|save| save.start(&window));
        let depth = window.scan(|depth, line, kind| {
            if let Some(log) = &mut openings {
                log.record(depth, line, kind);
            }
            self.walk.event(&mut frames, depth, line, kind);
        })?;
        // The first frame is the body, one level below the document.
        self.walk.close(&mut frames, depth.saturating_sub(1));
        if let (Some(windows), Some(hits)) = (&mut self.windows, &self.walk.hits) {
            windows.close(&hits[before..], &frames);
        }
        self.frames = frames
            .into_iter()
            .map(|frame| Frame {
                changes: frame.changes,
                line: frame.line,
                search: frame
                    .search
                    .map(|search| search.save(self.walk.pattern, self.walk.word)),
            })
            .collect();
        Ok(())
    }

    pub(super) fn finish(mut self) -> Option<usize> {
        if !self.walk.body {
            return None;
        }
        self.walk.close(&mut self.frames, 0);
        Some(self.walk.total)
    }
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

struct Collector<'a, 'h> {
    result: Excerpts<'a>,
    hits: &'h [u32],
    outer: Option<usize>,
}

impl<'a, 'h> Collector<'a, 'h> {
    fn new(hits: &'h mut [u32], query: Query<'a>, hidden: HiddenInsets) -> Self {
        hits.sort_unstable();
        Self {
            result: Excerpts {
                query,
                hidden,
                addresses: SourceAddresses::default(),
                rows: Vec::new(),
            },
            hits,
            outer: None,
        }
    }

    fn push(&mut self, depth: usize, line: u32, kind: Syntax<'a>) {
        if self.outer.is_some_and(|start| depth <= start) {
            self.outer = None;
        }
        let block = self
            .result
            .addresses
            .record(depth, line, kind, &self.result.hidden);
        let address = if self.hits.first() == Some(&line) {
            self.hits = &self.hits[1..];
            self.outer.get_or_insert(depth);
            block
        } else {
            None
        };
        if let Some(start) = self.outer {
            self.result.rows.push(Row {
                depth: depth - start,
                line,
                kind,
                address,
            });
        }
    }

    fn finish(mut self) -> Excerpts<'a> {
        self.result.addresses.finish();
        self.result
    }
}

pub(super) fn excerpts<'a>(
    source: &'a str,
    hits: &mut [u32],
    query: Query<'a>,
    hidden: HiddenInsets,
) -> Result<Excerpts<'a>, ParseError> {
    let mut out = Collector::new(hits, query, hidden);
    visit_document(source, |depth, line, kind| out.push(depth, line, kind))?;
    Ok(out.finish())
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
                    self.addresses.selector(address),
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
                        self.addresses.selector(address)
                    })?;
            }
            tree.clear();
        }
        paragraphs.end()
    }
}
