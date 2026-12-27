//! Find in the borrowed source. Retain only open paragraphs, and keep
//! validating delimiters even when every open paragraph already matched.
mod capture;
mod excerpts;
pub(super) use capture::Capture;
pub(super) use excerpts::excerpts;
#[cfg(test)]
mod tests;

use super::{Pattern, Query, Search};
use crate::ast::Syntax;
use crate::parser::stream::Window;
use crate::parser::{DocumentSection, ParseError, visit_document};
use crate::query::{BlockScope, ScanPlan};
use crate::text_utils::{ChangeContext, branches::HiddenInsets};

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
    scope: Option<BlockScope<'p>>,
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
        scope: Option<BlockScope<'p>>,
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
        let selected = self
            .scope
            .as_mut()
            .is_none_or(|scope| scope.includes(depth, line, kind, &self.hidden));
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
    plan: Option<&ScanPlan>,
    hits: Option<&mut Vec<u32>>,
) -> Result<Option<(usize, HiddenInsets)>, ParseError> {
    let scope = match plan {
        None => None,
        Some(plan) => {
            let Some(scope) = plan.scoped_blocks(source)? else {
                return Ok(None);
            };
            Some(scope)
        }
    };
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
        plan: Option<&'p ScanPlan>,
        capture: Option<&'p mut Capture>,
    ) -> Option<Self> {
        let scope = match plan {
            None => None,
            Some(plan) => Some(plan.window_scope()?),
        };
        let (hits, windows) = capture.map(|c| (&mut c.hits, &mut c.windows)).unzip();
        Some(Self {
            walk: Walker::new(pattern, word, HiddenInsets::default(), scope, hits),
            windows,
            frames: Vec::new(),
        })
    }

    pub(super) fn visit(&mut self, window: Window<'_>) -> Result<(), ParseError> {
        let Some(scope) = &mut self.walk.scope else {
            return self.read(window);
        };
        let previous = scope.latest();
        if let Some(ready) = scope.prepare(window)? {
            return self.read(ready);
        }
        if previous.is_some() && previous != scope.latest() {
            // Only a single trailing rank can supersede a scope. Keep
            // ancestor and address state, discard every earlier search.
            for frame in &mut self.frames {
                frame.search = None;
            }
            self.walk.total = 0;
            if let Some(hits) = &mut self.walk.hits {
                hits.clear();
            }
            if let Some(windows) = &mut self.windows {
                windows.discard_hits();
            }
        }
        while let Some(page) = self.walk.scope.as_mut().and_then(BlockScope::next_page) {
            if self.walk.scope.as_ref().unwrap().needed(&page) {
                page.source().replay(|window| self.read(window))?;
            } else {
                debug_assert!(self.frames.iter().all(|f| f.search.is_none()));
                let mut openings = self.windows.as_mut().map(|w| w.skip(page.first_line()));
                let mut frames: Vec<Frame<'_>> = std::mem::take(&mut self.frames);
                let depth = page.structure(|depth, line, kind| {
                    if let Some(log) = &mut openings {
                        log.record(depth, line, kind);
                    }
                    self.walk.event(&mut frames, depth, line, kind);
                });
                self.walk.close(&mut frames, depth.saturating_sub(1));
                self.save(frames);
                self.walk.scope.as_mut().unwrap().resume_after(&page);
            }
        }
        Ok(())
    }

    fn read<'a>(&mut self, window: Window<'a>) -> Result<(), ParseError> {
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
        self.save(frames);
        Ok(())
    }

    fn save(&mut self, frames: Vec<Frame<'_>>) {
        self.frames = frames
            .into_iter()
            .map(|frame| Frame {
                changes: frame.changes,
                line: frame.line,
                search: frame.search.map(Search::save),
            })
            .collect();
    }

    pub(super) fn finish(mut self) -> Option<usize> {
        if !self.walk.body || !self.walk.scope.as_ref().is_none_or(BlockScope::complete) {
            return None;
        }
        self.walk.close(&mut self.frames, 0);
        Some(self.walk.total)
    }
}
