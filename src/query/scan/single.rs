//! Read one selected subtree. A block can satisfy its predicates at close,
//! but its ordinal is the position of its opener. Do not assign ranks to
//! later nodes until all earlier possible matches have been decided.
use super::{FlatSelector, Scan};
use crate::ast::{Document, NodeKind};
use crate::parser::{
    ParseError, TreeBuilder,
    stream::{SavedWindow, Window},
};
use crate::query::{Positions, SelectorPart};
use crate::text_utils::TextRegion;
use std::rc::Rc;

impl FlatSelector {
    pub(crate) fn single(&self) -> Option<Single<'_>> {
        if self.results != self.ordered || self.ordered.count_ones() != 1 {
            return None;
        }
        let syntax = &self.filters[self.ordered.trailing_zeros() as usize].syntax;
        // A flat arm has at most one match per source node. Adding more
        // nodes cannot decrease the number retained by positional filters.
        let maximal = Positions::select(usize::MAX as u128, &syntax.pseudos).ok()?;
        let status = match maximal.count {
            0 => Status::Decided,
            1 => Status::Seeking {
                last_rank: maximal.first,
            },
            _ => return None,
        };
        Some(Single {
            scan: Scan::new(self, NodeKind::Document),
            syntax,
            seen: 0,
            pending: Vec::new(),
            previous: None,
            chosen: None,
            status,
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

enum Status {
    Seeking { last_rank: u128 },
    Decided,
    Replay,
}

pub(crate) struct Single<'p> {
    scan: Scan<'p, NodeKind>,
    syntax: &'p SelectorPart,
    seen: usize,
    pending: Vec<(usize, TextRegion)>,
    previous: Option<Rc<Batch>>,
    chosen: Option<Choice>,
    status: Status,
}

impl Single<'_> {
    pub(crate) fn needs_visibility(&self) -> bool {
        self.scan.plan.needs_visibility
    }

    pub(crate) fn visit(&mut self, window: Window<'_>) -> Result<(), ParseError> {
        let Status::Seeking { last_rank } = self.status else {
            return window.visit(|_, _, _| {});
        };
        let current = Rc::new(Batch {
            first: self.scan.next,
            source: window.save(),
        });
        let mut scan = self.scan.resume();
        scan.filter_window(window, |index, _, _, region| {
            self.pending.push((index, region))
        })?;
        let limit = scan
            .frames
            .iter()
            .skip(1)
            .find(|(kind, _)| self.syntax.matches_syntax(*kind))
            .map_or(scan.next, |(_, frame)| frame.position);
        if limit < current.first {
            // A possible match is still open after two windows. Bound
            // retained data and let the normal reader handle large subtrees.
            self.status = Status::Replay;
            return Ok(());
        }
        self.scan = scan.save();
        self.pending.sort_unstable_by_key(|&(index, _)| index);
        let ready = self.pending.partition_point(|&(index, _)| index < limit);
        let total = self.seen + ready;
        let positions = Positions::select(total as u128, &self.syntax.pseudos)
            .expect("a flat arm has at most one match per source node");
        if positions.count != 0 && positions.first >= self.seen as u128 {
            let (index, region) = self.pending[positions.first as usize - self.seen];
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
            // Once the chosen rank equals the maximum possible rank,
            // later windows can validate syntax without testing selectors.
            if positions.first == last_rank {
                self.status = Status::Decided;
            }
        }
        self.previous = Some(current);
        self.seen = total;
        self.pending.drain(..ready);
        Ok(())
    }

    pub(crate) fn finish(self) -> Result<Option<(Document, TextRegion)>, ParseError> {
        if matches!(self.status, Status::Replay) {
            return Ok(None);
        }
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
