//! Reduce matches to displayed labels without retaining the source.
use super::{FlatSelector, NodeKind, Scan};
use crate::ast::{NodeLabel, Syntax};
use crate::parser::{ParseError, stream::Window};
use crate::text_utils::branches::HiddenInsets;
use std::collections::{BTreeMap, HashMap};

impl FlatSelector {
    pub(crate) fn counter(&self) -> Option<Counter<'_>> {
        (self.ordered == 0).then(|| Counter {
            scan: Scan::new(self, NodeKind::Document),
            count: BTreeMap::new(),
        })
    }
}

#[derive(Default)]
pub(crate) struct Tally<'a>(HashMap<NodeLabel<'a>, usize>);

impl<'a> Tally<'a> {
    pub(crate) fn add(&mut self, label: NodeLabel<'a>, amount: usize) {
        *self.0.entry(label).or_default() += amount;
    }

    // Only distinct labels outlive a window. Different syntax can share
    // the same displayed label, so merge again after formatting.
    fn merge(self, total: &mut BTreeMap<String, usize>) {
        for (label, n) in self.0 {
            *total.entry(label.to_string()).or_default() += n;
        }
    }

    pub(crate) fn finish(self) -> BTreeMap<String, usize> {
        let mut count = BTreeMap::new();
        self.merge(&mut count);
        count
    }
}

pub(crate) struct Counter<'p> {
    scan: Scan<'p, NodeKind>,
    count: BTreeMap<String, usize>,
}

impl Counter<'_> {
    pub(crate) fn visit(&mut self, window: Window<'_>) -> Result<(), ParseError> {
        let mut tally = Tally::default();
        let mut scan = self.scan.resume();
        scan.tally(window, &mut tally)?;
        tally.merge(&mut self.count);
        self.scan = scan.save();
        Ok(())
    }

    pub(crate) fn needs_visibility(&self) -> bool {
        self.scan.plan.needs_visibility
    }

    pub(crate) fn finish(self) -> BTreeMap<String, usize> {
        self.count
    }
}

impl<'a> Scan<'_, Syntax<'a>> {
    fn tally(&mut self, window: Window<'a>, tally: &mut Tally<'a>) -> Result<(), ParseError> {
        if let Some(mut direct) = self.plan.direct() {
            window.visit(|_, _, kind| {
                if direct.next_matches(kind) {
                    tally.add(kind.label(), 1);
                }
            })?;
            return Ok(());
        }
        let hidden = self.plan.needs_visibility.then(HiddenInsets::default);
        let mut emit = |_, kind: Syntax<'a>, _| tally.add(kind.label(), 1);
        let depth = window
            .scan(|depth, line, kind| self.event(depth, line, kind, hidden.as_ref(), &mut emit))?;
        if self.frames.len() > depth + 1 {
            self.cursors.fill([0, 0]);
            self.close(depth, &mut emit);
        }
        Ok(())
    }
}
