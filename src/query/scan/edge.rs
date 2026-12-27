//! A single first or last result needs only its own subtree. Predicates
//! on blocks can become true at close, so choose by the opening ordinal
//! and keep the previous window available for a crossing paragraph.
use super::{FlatSelector, Scan};
use crate::ast::{Document, NodeKind};
use crate::parser::{
    ParseError, TreeBuilder,
    stream::{SavedWindow, Window},
};
use crate::query::{PseudoName, is_ordinal};
use crate::text_utils::TextRegion;
use std::rc::Rc;

impl FlatSelector {
    pub(crate) fn edge(&self) -> Option<Edge<'_>> {
        if self.results != self.ordered || self.ordered.count_ones() != 1 {
            return None;
        }
        let filter = &self.filters[self.ordered.trailing_zeros() as usize];
        let mut order = filter.syntax.pseudos.iter().filter(|p| is_ordinal(p));
        let last = match order.next()?.name {
            PseudoName::First => false,
            PseudoName::Last => true,
            _ => return None,
        };
        if order.next().is_some() {
            return None;
        }
        Some(Edge {
            scan: Scan::new(self, NodeKind::Document),
            last,
            previous: None,
            chosen: None,
        })
    }
}

struct Batch {
    first: usize,
    source: SavedWindow,
}

struct Choice {
    index: usize,
    region: TextRegion,
    before: Option<Rc<Batch>>,
    end: Rc<Batch>,
}

pub(crate) struct Edge<'p> {
    scan: Scan<'p, NodeKind>,
    last: bool,
    previous: Option<Rc<Batch>>,
    chosen: Option<Choice>,
}

impl Edge<'_> {
    pub(crate) fn needs_visibility(&self) -> bool {
        self.scan.plan.needs_visibility
    }

    pub(crate) fn visit(&mut self, window: Window<'_>) -> Result<(), ParseError> {
        let current = Rc::new(Batch {
            first: self.scan.next,
            source: window.save(),
        });
        let mut scan = self.scan.resume();
        let last = self.last;
        let mut best = self.chosen.as_ref().map(|winner| winner.index);
        let mut replacement = None;
        scan.filter_window(window, |index, _, _, region| {
            if best.is_none_or(|old| if last { index > old } else { index < old }) {
                best = Some(index);
                replacement = Some((index, region));
            }
        })?;
        self.scan = scan.save();
        if let Some((index, region)) = replacement {
            self.chosen = Some(Choice {
                index,
                region,
                before: if index < current.first {
                    self.previous.take()
                } else {
                    None
                },
                end: Rc::clone(&current),
            });
        }
        self.previous = Some(current);
        Ok(())
    }

    /// A large block can span more than two windows. Only fall back when
    /// that block is the final winner, never for an earlier candidate.
    pub(crate) fn finish(self) -> Result<Option<(Document, TextRegion)>, ParseError> {
        let Some(choice) = self.chosen else {
            return Ok(Some((Document::new(), TextRegion::Current)));
        };
        let mut tree = TreeBuilder::new();
        let mut root = None;
        for batch in choice.before.iter().chain([&choice.end]) {
            let mut index = batch.first;
            batch.source.visit(|depth, line, kind| {
                if index == choice.index {
                    root = Some(depth);
                } else if root.is_some_and(|d| depth <= d) {
                    root = None;
                }
                if let Some(d) = root {
                    tree.push(depth - d, line, kind);
                }
                index += 1;
            })?;
        }
        if tree.doc.children(tree.doc.root()).is_empty() {
            return Ok(None);
        }
        Ok(Some((tree.doc, choice.region)))
    }
}
