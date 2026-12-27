//! Retain a page until every possible match that started there has closed.
//! Only pages belonging to selected subtrees need to survive validation.
use super::{Matches, Scan, ScanPlan, Selection};
use crate::ast::NodeKind;
use crate::parser::{
    ParseError,
    stream::{SavedWindow, Window},
};
use crate::text_utils::TextRegion;
use std::collections::VecDeque;

pub(crate) struct ReadBatch {
    pub first: usize,
    pub source: SavedWindow,
    pub regions: Vec<(TextRegion, TextRegion, bool)>,
}

impl ReadBatch {
    pub(crate) fn whole(text: String) -> Self {
        Self {
            first: 0,
            source: SavedWindow::validated(text),
            regions: vec![(TextRegion::Current, TextRegion::Current, false)],
        }
    }
}

pub(crate) struct Reader<'p> {
    scan: Scan<'p, NodeKind>,
    hits: Matches,
    pending: VecDeque<(ReadBatch, bool)>,
    saved: Vec<ReadBatch>,
}

impl ScanPlan {
    pub(crate) fn reader(&self) -> Option<Reader<'_>> {
        (self.ordered == 0).then(|| Reader {
            scan: Scan::new(self, NodeKind::Document),
            hits: Matches::default(),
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
        let input = ReadBatch {
            first: self.scan.next,
            source: window.save(),
            regions: self
                .scan
                .frames
                .iter()
                .map(|(_, frame)| (frame.entry.region, frame.cursor.region, frame.collect_text))
                .collect(),
        };
        self.pending.push_back((input, false));
        let mut scan = self.scan.resume();
        let mut earliest = None;
        scan.filter_window(window, |index, _, _, _| {
            self.hits.insert(index);
            earliest = Some(earliest.map_or(index, |old: usize| old.min(index)));
        })?;
        let open = scan
            .frames
            .iter()
            .skip(1)
            .find(|(kind, _)| scan.plan.structural_hits(*kind) & scan.plan.results != 0)
            .map(|(_, frame)| frame.position);
        self.scan = scan.save();
        if let Some(start) = earliest {
            // A match ends on this page, possibly after several nested
            // matches. Keep every page back to its opening event.
            let offset = self.page(start);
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

    pub(crate) fn finish(self) -> (Vec<ReadBatch>, Selection) {
        debug_assert!(self.pending.is_empty());
        (self.saved, Selection(self.hits))
    }
}
