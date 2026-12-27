//! Retain a page until every possible match that started there has closed.
//! Only pages belonging to selected subtrees need to survive validation.
use super::{Ranks, Scan, ScanPlan, Selection};
use crate::ast::{NodeKind, Syntax};
use crate::parser::{
    ParseError,
    stream::{SavedWindow, Window},
};
use crate::query::{Positions, PseudoName};
use crate::text_utils::{TextRegion, advance_region};
use crate::traversal::collects_text;
use std::collections::VecDeque;

/// State needed to resume rendering at a page boundary. A raw inset
/// setting has no status when selected on its own. The same text in
/// the enclosing subtree inherits the status of its parent.
#[derive(Clone)]
pub(crate) struct Regions(Vec<(TextRegion, TextRegion, bool)>);

impl Regions {
    fn new() -> Self {
        Self(vec![(TextRegion::Current, TextRegion::Current, false)])
    }

    pub(crate) fn event(&mut self, depth: usize, kind: Syntax<'_>) -> (TextRegion, TextRegion) {
        self.0.truncate(depth + 1);
        let (inherited, current, in_layout) = self.0[depth];
        let selected = if !in_layout && matches!(kind, Syntax::Text(_)) {
            TextRegion::Current
        } else {
            current
        };
        match kind {
            Syntax::Block { tag, .. } => {
                self.0
                    .push((current, current, collects_text(tag, in_layout)))
            }
            Syntax::Property { key, .. } => {
                self.0[depth].1 = advance_region(current, inherited, key)
            }
            _ => {}
        }
        (current, selected)
    }
}

pub(crate) struct ReadBatch {
    pub first: usize,
    pub source: SavedWindow,
    pub regions: Regions,
}

impl ReadBatch {
    pub(crate) fn whole(text: String) -> Self {
        Self {
            first: 0,
            source: SavedWindow::validated(text),
            regions: Regions::new(),
        }
    }
}

/// A prefix of the input fixes a prefix of every forward progression.
/// At an open matching block, later hits must wait for its rank.
struct Forward {
    seen: usize,
    keep: std::iter::Peekable<Box<dyn Iterator<Item = usize>>>,
}

impl Forward {
    fn advance(&mut self) -> bool {
        let accept = self.keep.next_if_eq(&self.seen).is_some();
        self.seen += 1;
        accept
    }
}

/// Pure structural tests are known on entry, including their ranks.
/// Save a page if it intersects an outermost selected subtree.
struct Structural {
    regions: Regions,
    root: Option<usize>,
}

impl Structural {
    fn visit(
        &mut self,
        window: Window<'_>,
        first: &mut usize,
        ranks: &mut Ranks<'_>,
        ordered: &mut [(usize, Forward)],
    ) -> Result<Option<ReadBatch>, ParseError> {
        let start = *first;
        let regions = self.regions.clone();
        let source = window.retain(|depth, _, kind| {
            if self.root.is_some_and(|root| root >= depth) {
                self.root = None;
            }
            self.regions.event(depth, kind);
            let index = *first;
            *first += 1;
            let hits = ranks.plan.structural_hits(kind);
            if hits != 0 {
                let mut matched = hits & !ranks.plan.ordered != 0;
                for (bit, rank) in &mut *ordered {
                    if hits & (1 << *bit) != 0 {
                        matched |= rank.advance();
                    }
                }
                if matched {
                    ranks.union.insert(index);
                    if self.root.is_none() && matches!(kind, Syntax::Block { .. }) {
                        self.root = Some(depth);
                    }
                    return true;
                }
            }
            self.root.is_some()
        })?;
        Ok(source.map(|source| ReadBatch {
            first: start,
            source,
            regions,
        }))
    }
}

/// Resolve every forward rank whose earlier candidates have closed.
/// Reads can keep matching pages. Searches need all pages in order, but
/// only until the scopes that can affect their owners are known.
pub(super) struct Filtered<'p> {
    scan: Scan<'p, NodeKind>,
    ranks: Ranks<'p>,
    ordered: Vec<(usize, Forward)>,
    decided: usize,
    last: bool,
}

impl ScanPlan {
    pub(super) fn filtered(&self, scope: bool) -> Option<Filtered<'_>> {
        let mut ordered = Vec::new();
        let mut last = false;
        for (index, filter) in self.filters.iter().enumerate() {
            if self.ordered & (1 << index) == 0 {
                continue;
            }
            let pseudos = &filter.syntax.pseudos;
            let upper = usize::MAX as u128;
            let positions = if let Some(at) =
                pseudos.iter().position(|p| p.name == PseudoName::Last)
            {
                // A single scope can discard a provisional winner whenever
                // a later opening wins. No other arm can depend on its hits.
                if !scope || self.results.count_ones() != 1 {
                    return None;
                }
                last = true;
                let suffix = Positions::select(1, &pseudos[at + 1..]).ok()?;
                Positions::select(if suffix.count == 0 { 0 } else { upper }, &pseudos[..at]).ok()?
            } else {
                Positions::select(upper, pseudos).ok()?
            };
            let keep: Box<dyn Iterator<Item = usize>> = Box::new(positions.indices(0..usize::MAX));
            ordered.push((
                index,
                Forward {
                    seen: 0,
                    keep: keep.peekable(),
                },
            ));
        }
        Some(Filtered {
            scan: Scan::new(self, NodeKind::Document),
            ranks: Ranks::new(self),
            ordered,
            decided: 0,
            last,
        })
    }
}

impl Filtered<'_> {
    pub(super) fn takes_last(&self) -> bool {
        self.last
    }

    pub(super) fn next(&self) -> usize {
        self.scan.next
    }

    pub(super) fn depth(&self) -> usize {
        self.scan.frames.len() - 1
    }

    pub(super) fn overlap(&self) -> bool {
        self.scan.overlap
    }

    pub(super) fn visit(
        &mut self,
        window: Window<'_>,
        observe: impl FnMut(usize, u32, Syntax<'_>),
        mut emit: impl FnMut(usize, u64),
    ) -> Result<Option<usize>, ParseError> {
        let mut scan = self.scan.resume();
        let plain = scan.plan.results & !scan.plan.ordered;
        scan.observe_window(window, observe, |index, _, mask, _| {
            self.ranks.record(index, mask);
            if mask & plain != 0 {
                emit(index, mask & plain);
            }
        })?;
        let open = scan
            .frames
            .iter()
            .skip(1)
            .find(|(kind, _)| scan.plan.structural_hits(*kind) & scan.plan.results != 0)
            .map(|(_, frame)| frame.position);
        let through = open.unwrap_or(scan.next);
        for (arm, ranks) in &mut self.ordered {
            for index in self.ranks.candidates[*arm].positions_in(self.decided..through) {
                if ranks.advance() {
                    self.ranks.union.insert(index);
                    emit(index, 1 << *arm);
                }
            }
        }
        self.decided = through;
        self.scan = scan.save();
        Ok(open)
    }
}

pub(crate) struct Reader<'p> {
    structural: Option<Structural>,
    filter: Filtered<'p>,
    pending: VecDeque<(ReadBatch, bool)>,
    saved: Vec<ReadBatch>,
}

impl ScanPlan {
    pub(crate) fn reader(&self) -> Option<Reader<'_>> {
        Some(Reader {
            structural: self.structural.then(|| Structural {
                regions: Regions::new(),
                root: None,
            }),
            filter: self.filtered(false)?,
            pending: VecDeque::new(),
            saved: Vec::new(),
        })
    }
}

impl Reader<'_> {
    pub(crate) fn needs_visibility(&self) -> bool {
        self.filter.scan.plan.needs_visibility
    }

    pub(crate) fn visit(&mut self, window: Window<'_>) -> Result<(), ParseError> {
        let filter = &mut self.filter;
        if let Some(direct) = &mut self.structural {
            if let Some(batch) = direct.visit(
                window,
                &mut filter.scan.next,
                &mut filter.ranks,
                &mut filter.ordered,
            )? {
                self.saved.push(batch);
            }
            return Ok(());
        }
        if filter.overlap() {
            return window.visit(|_, _, _| {});
        }
        let input = ReadBatch {
            first: filter.scan.next,
            source: window.save(),
            regions: Regions(
                filter
                    .scan
                    .frames
                    .iter()
                    .map(|(_, frame)| (frame.entry.region, frame.cursor.region, frame.collect_text))
                    .collect(),
            ),
        };
        self.pending.push_back((input, false));
        let mut earliest = usize::MAX;
        let open = filter.visit(
            window,
            |_, _, _| {},
            |index, _| earliest = earliest.min(index),
        )?;
        if earliest != usize::MAX {
            // A match ends on this page, possibly after several nested
            // matches. Keep every page back to its opening event.
            let offset = self.page(earliest);
            for (_, keep) in self.pending.iter_mut().skip(offset) {
                *keep = true;
            }
        }
        let ready = open.map_or(self.pending.len(), |pos| self.page(pos));
        self.saved.extend(
            self.pending
                .drain(..ready)
                .filter_map(|(batch, keep)| keep.then_some(batch)),
        );
        Ok(())
    }

    fn page(&self, position: usize) -> usize {
        self.pending
            .partition_point(|(batch, _)| batch.first <= position)
            - 1
    }

    pub(crate) fn finish(self) -> Option<(Vec<ReadBatch>, Vec<Selection>)> {
        if self.filter.scan.overlap {
            return None;
        }
        debug_assert!(self.pending.is_empty());
        let results = if self.filter.scan.plan.arm_order {
            self.filter.ranks.in_arm_order()
        } else {
            vec![Selection(self.filter.ranks.union)]
        };
        Some((self.saved, results))
    }
}
