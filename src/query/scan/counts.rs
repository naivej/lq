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
            needs_branches: false,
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
    needs_branches: bool,
}

impl Counter<'_> {
    pub(crate) fn visit(&mut self, window: Window<'_>) -> Result<(), ParseError> {
        let plan = self.scan.plan;
        // An inset's own parameters can reverse its header declaration.
        // If a branch occurs, use the full visibility index for this query.
        self.needs_branches |= plan.needs_visibility && HiddenInsets::needs_scan(window.text);
        if self.needs_branches {
            return window.visit(|_, _, _| {});
        }
        let mut tally = Tally::default();
        let mut scan = self.scan.resume();
        scan.tally(window, &mut tally)?;
        tally.merge(&mut self.count);
        self.scan = scan.save();
        Ok(())
    }

    pub(crate) fn finish(self) -> Option<BTreeMap<String, usize>> {
        (!self.needs_branches).then_some(self.count)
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
        let last = window.last;
        let hidden = self.plan.needs_visibility.then(HiddenInsets::default);
        let mut emit = |_, kind: Syntax<'a>, _| tally.add(kind.label(), 1);
        window
            .visit(|depth, line, kind| self.event(depth, line, kind, hidden.as_ref(), &mut emit))?;
        if last {
            self.close(0, &mut emit);
        }
        Ok(())
    }
}
