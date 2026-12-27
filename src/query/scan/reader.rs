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

pub(crate) struct Reader<'p> {
    structural: Option<Structural>,
    scan: Scan<'p, NodeKind>,
    ranks: Ranks<'p>,
    ordered: Vec<(usize, Forward)>,
    decided: usize,
    pending: VecDeque<(ReadBatch, bool)>,
    saved: Vec<ReadBatch>,
}

impl ScanPlan {
    pub(crate) fn reader(&self) -> Option<Reader<'_>> {
        let mut ordered = Vec::new();
        for (index, filter) in self.filters.iter().enumerate() {
            if self.ordered & (1 << index) == 0 {
                continue;
            }
            let pseudos = &filter.syntax.pseudos;
            // A trailing rank can change at EOF. Single handles the common
            // one-winner case, and unions with :last use the whole file.
            if pseudos.iter().any(|p| p.name == PseudoName::Last) {
                return None;
            }
            let positions = Positions::select(usize::MAX as u128, pseudos).ok()?;
            let keep: Box<dyn Iterator<Item = usize>> = Box::new(positions.indices(0..usize::MAX));
            ordered.push((
                index,
                Forward {
                    seen: 0,
                    keep: keep.peekable(),
                },
            ));
        }
        Some(Reader {
            structural: self.structural.then(|| Structural {
                regions: Regions::new(),
                root: None,
            }),
            scan: Scan::new(self, NodeKind::Document),
            ranks: Ranks::new(self),
            ordered,
            decided: 0,
            pending: VecDeque::new(),
            saved: Vec::new(),
        })
    }
}

impl Reader<'_> {
    pub(crate) fn needs_visibility(&self) -> bool {
        self.scan.plan.needs_visibility
    }

    pub(crate) fn visit(&mut self, window: Window<'_>) -> Result<(), ParseError> {
        if let Some(direct) = &mut self.structural {
            if let Some(batch) = direct.visit(
                window,
                &mut self.scan.next,
                &mut self.ranks,
                &mut self.ordered,
            )? {
                self.saved.push(batch);
            }
            return Ok(());
        }
        if self.scan.overlap {
            return window.visit(|_, _, _| {});
        }
        let input = ReadBatch {
            first: self.scan.next,
            source: window.save(),
            regions: Regions(
                self.scan
                    .frames
                    .iter()
                    .map(|(_, frame)| (frame.entry.region, frame.cursor.region, frame.collect_text))
                    .collect(),
            ),
        };
        self.pending.push_back((input, false));
        let mut scan = self.scan.resume();
        let mut earliest = usize::MAX;
        let plain = scan.plan.results & !scan.plan.ordered;
        scan.filter_window(window, |index, _, mask, _| {
            self.ranks.record(index, mask);
            if mask & plain != 0 {
                earliest = earliest.min(index);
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
                    earliest = earliest.min(index);
                }
            }
        }
        self.decided = through;
        self.scan = scan.save();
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
        if self.scan.overlap {
            return None;
        }
        debug_assert!(self.pending.is_empty());
        let results = if self.scan.plan.arm_order {
            self.ranks.in_arm_order()
        } else {
            vec![Selection(self.ranks.union)]
        };
        Some((self.saved, results))
    }
}
