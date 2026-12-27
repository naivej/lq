//! Reduce matches to displayed labels without retaining the source.
use super::{FlatSelector, NodeKind, Ranks, Scan};
use crate::ast::{NodeLabel, Syntax};
use crate::parser::{ParseError, stream::Window};
use crate::text_utils::branches::HiddenInsets;
use std::collections::{BTreeMap, HashMap};

impl FlatSelector {
    pub(crate) fn counter(&self) -> Counter<'_> {
        Counter {
            scan: Scan::new(self, NodeKind::Document),
            labels: if self.ordered == 0 {
                Labels::Unordered(BTreeMap::new())
            } else {
                Labels::Ordered {
                    ranks: Ranks::new(self),
                    names: Names::default(),
                }
            },
        }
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
    labels: Labels<'p>,
}

enum Labels<'p> {
    Unordered(BTreeMap<String, usize>),
    Ordered { ranks: Ranks<'p>, names: Names },
    Replay,
}

impl Counter<'_> {
    pub(crate) fn visit(&mut self, window: Window<'_>) -> Result<(), ParseError> {
        let mut scan = self.scan.resume();
        match &mut self.labels {
            Labels::Unordered(count) => {
                let mut tally = Tally::default();
                scan.window(window, |_, kind, _| tally.add(kind.label(), 1))?;
                tally.merge(count);
            }
            Labels::Ordered { ranks, names } => {
                let mut local = HashMap::new();
                let mut overflow = false;
                scan.window(window, |index, kind, mask| {
                    if overflow {
                        return;
                    }
                    let label = kind.label();
                    if let Some(id) = *local.entry(label).or_insert_with(|| names.intern(label)) {
                        names.remember(index, id);
                        ranks.record(index, mask);
                    } else {
                        // Replay the original file for a document with more
                        // distinct candidate labels than fit in a byte.
                        overflow = true;
                    }
                })?;
                if overflow {
                    self.labels = Labels::Replay;
                }
            }
            Labels::Replay => return window.visit(|_, _, _| {}),
        }
        self.scan = scan.save();
        Ok(())
    }

    pub(crate) fn needs_visibility(&self) -> bool {
        self.scan.plan.needs_visibility
    }

    pub(crate) fn finish(self) -> Option<BTreeMap<String, usize>> {
        match self.labels {
            Labels::Unordered(count) => Some(count),
            Labels::Replay => None,
            Labels::Ordered { ranks, names } => Some(names.count(ranks.finish())),
        }
    }
}

/// Ordinal filters are resolved after the final block closes. Keep
/// one byte per position for mixed labels, with zero as the implicit
/// first label. A single-label result needs only the match bits.
#[derive(Default)]
struct Names {
    ids: BTreeMap<String, u8>,
    positions: Vec<u8>,
}

impl Names {
    fn intern(&mut self, label: NodeLabel<'_>) -> Option<u8> {
        use std::collections::btree_map::Entry;
        let next = self.ids.len();
        Some(match self.ids.entry(label.to_string()) {
            Entry::Occupied(entry) => *entry.get(),
            Entry::Vacant(entry) => *entry.insert(u8::try_from(next).ok()?),
        })
    }

    fn remember(&mut self, index: usize, id: u8) {
        if id != 0 {
            if index >= self.positions.len() {
                self.positions.resize(index + 1, 0);
            }
            self.positions[index] = id;
        }
    }

    fn count(self, selected: super::Matches) -> BTreeMap<String, usize> {
        let mut counts = [0usize; 256];
        if self.positions.is_empty() {
            counts[0] = selected.count();
        } else {
            for index in selected.positions() {
                let id = self.positions.get(index).copied().unwrap_or(0);
                counts[usize::from(id)] += 1;
            }
        }
        self.ids
            .into_iter()
            .filter_map(|(label, id)| {
                let n = counts[usize::from(id)];
                (n > 0).then_some((label, n))
            })
            .collect()
    }
}

impl<'a> Scan<'_, Syntax<'a>> {
    fn window(
        &mut self,
        window: Window<'a>,
        mut emit: impl FnMut(usize, Syntax<'a>, u64),
    ) -> Result<(), ParseError> {
        if self.plan.structural {
            return window.visit(|_, _, kind| {
                let found = self.plan.structural_hits(kind);
                if found != 0 {
                    emit(self.next, kind, found);
                }
                self.next += 1;
            });
        }
        let hidden = self.plan.needs_visibility.then(HiddenInsets::default);
        let depth = window
            .scan(|depth, line, kind| self.event(depth, line, kind, hidden.as_ref(), &mut emit))?;
        if self.frames.len() > depth + 1 {
            self.cursors.fill([0, 0]);
            self.close(depth, &mut emit);
        }
        Ok(())
    }
}
