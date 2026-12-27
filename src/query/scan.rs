//! Read unions of structural, style and change tests without a tree.
//! Track which tests hold at the current cursor. At block close combine
//! the state on entry with the tests witnessed on actual descendant prose.
mod counts;
mod single;
pub(crate) use counts::Tally;
mod filters;
mod phrases;
#[cfg(test)]
mod tests;

use super::{PropertyArg, matches_property};
use crate::ast::{NodeKind, Syntax};
use crate::parser::{ParseError, stream::Window, visit_document};
use crate::text_utils::{TextRegion, advance_region, branches::HiddenInsets};
use crate::traversal::collects_text;
use filters::{Ancestor, Filter, Visibility};
use phrases::{Hits, Phrase};

#[derive(Default)]
pub(crate) struct ScanPlan {
    filters: Vec<Filter>,
    ancestors: Vec<Ancestor>,
    results: u64,
    structural: bool,
    ordered: u64,
    needs_visibility: bool,
    with_contains: u64,
    phrases: Vec<Phrase>,
    properties: Vec<(PropertyArg, u64)>,
    current: u64,
    inserted: u64,
    deleted: u64,
}

#[derive(Clone, Copy)]
struct State {
    region: TextRegion,
    styles: u64,
}

#[derive(Clone, Copy)]
struct Frame {
    position: usize,
    path: u64,
    entry: State,
    cursor: State,
    prose: u64,
    collect_text: bool,
    descendants: u64,
    visibility: Visibility,
    hits: Hits,
}

/// A bit marks the opening event of a match. Descendant predicates decide
/// matches in closing order, but ordinals and output both use opening order.
#[derive(Default)]
pub(crate) struct Matches {
    words: Vec<u64>,
}

impl Matches {
    fn insert(&mut self, position: usize) {
        let word = position / 64;
        if word >= self.words.len() {
            self.words.resize(word + 1, 0);
        }
        self.words[word] |= 1 << (position % 64);
    }

    fn contains(&self, position: usize) -> bool {
        self.words
            .get(position / 64)
            .is_some_and(|bits| bits & (1 << (position % 64)) != 0)
    }

    fn count(&self) -> usize {
        self.words.iter().map(|w| w.count_ones() as usize).sum()
    }

    fn positions(&self) -> impl Iterator<Item = usize> {
        self.words
            .iter()
            .copied()
            .enumerate()
            .flat_map(|(word, mut bits)| {
                std::iter::from_fn(move || {
                    if bits == 0 {
                        return None;
                    }
                    let index = word * 64 + bits.trailing_zeros() as usize;
                    bits &= bits - 1;
                    Some(index)
                })
            })
    }
}

/// Only positional arms need independent ranks. Other arms contribute
/// directly to the final set, even when the same node satisfies both.
struct Ranks<'p> {
    plan: &'p ScanPlan,
    union: Matches,
    candidates: Vec<Matches>,
}

impl<'p> Ranks<'p> {
    fn new(plan: &'p ScanPlan) -> Self {
        let mut candidates = Vec::new();
        if plan.ordered != 0 {
            candidates.resize_with(plan.filters.len(), Matches::default);
        }
        Self {
            plan,
            union: Matches::default(),
            candidates,
        }
    }

    fn record(&mut self, index: usize, mask: u64) {
        if mask & self.plan.results & !self.plan.ordered != 0 {
            self.union.insert(index);
        }
        let mut arms = mask & self.plan.ordered;
        while arms != 0 {
            self.candidates[arms.trailing_zeros() as usize].insert(index);
            arms &= arms - 1;
        }
    }

    fn finish(mut self) -> Matches {
        for (filter, hits) in self.plan.filters.iter().zip(self.candidates) {
            filter.apply_positions(hits, &mut self.union);
        }
        self.union
    }
}

/// Structural tests can decide on entry. A block's style predicates may
/// first be satisfied by its last descendant. In that case replay the
/// same scanner events using the matches recorded on the first pass.
pub(crate) enum Selection<'a> {
    Direct(&'a ScanPlan),
    Recorded { matches: Matches, next: usize },
}

impl Selection<'_> {
    pub(crate) fn next_matches(&mut self, kind: Syntax<'_>) -> bool {
        match self {
            Self::Direct(plan) => plan.structural_match(kind),
            Self::Recorded { matches, next } => {
                let found = matches.contains(*next);
                *next += 1;
                found
            }
        }
    }
}

impl ScanPlan {
    pub(crate) fn direct(&self) -> Option<Selection<'_>> {
        (self.structural && self.ordered == 0).then_some(Selection::Direct(self))
    }

    pub(crate) fn select(&self, text: &str) -> Result<Option<Selection<'_>>, ParseError> {
        if let Some(selection) = self.direct() {
            return Ok(Some(selection));
        }
        Ok(self
            .record(text, |_| {})?
            .map(|matches| Selection::Recorded { matches, next: 0 }))
    }

    fn record<'a>(
        &self,
        text: &'a str,
        mut observe: impl FnMut(Syntax<'a>),
    ) -> Result<Option<Matches>, ParseError> {
        let mut ranks = Ranks::new(self);
        let unique = self.scan(text, |index, kind, mask| {
            observe(kind);
            ranks.record(index, mask);
        })?;
        Ok(unique.then(|| ranks.finish()))
    }

    pub(crate) fn counts<'a>(&self, text: &'a str) -> Result<Option<Tally<'a>>, ParseError> {
        let mut tally = Tally::default();
        if self.ordered == 0 {
            self.scan(text, |_, kind, _| tally.add(kind.label(), 1))?;
            return Ok(Some(tally));
        }

        // A selector prefix can match several full labels. If all candidates
        // share one, the size of the union is already the complete answer.
        let mut first = None;
        let mut mixed = false;
        let Some(matches) = self.record(text, |kind| {
            let label = kind.label();
            mixed |= *first.get_or_insert(label) != label;
        })?
        else {
            return Ok(None);
        };
        if matches.words.is_empty() {
            return Ok(Some(tally));
        }
        if let Some(label) = first.filter(|_| !mixed) {
            tally.add(label, matches.count());
            return Ok(Some(tally));
        }
        let mut next = 0;
        visit_document(text, |_, _, kind| {
            if matches.contains(next) {
                tally.add(kind.label(), 1);
            }
            next += 1;
        })?;
        Ok(Some(tally))
    }

    fn active(&self, state: State) -> u64 {
        state.styles
            | match state.region {
                TextRegion::Current => self.current,
                TextRegion::Inserted => self.inserted,
                TextRegion::Deleted => self.deleted,
            }
    }

    fn scan<'a>(
        &self,
        text: &'a str,
        mut emit: impl FnMut(usize, Syntax<'a>, u64),
    ) -> Result<bool, ParseError> {
        let mut next = 0;
        if self.structural {
            visit_document(text, |_, _, kind| {
                let found = self.structural_hits(kind);
                if found != 0 {
                    emit(next, kind, found);
                }
                next += 1;
            })?;
            return Ok(true);
        }
        let hidden = self
            .needs_visibility
            .then(|| HiddenInsets::scan(text))
            .transpose()?;
        let mut scan = Scan::new(self, Syntax::Document);
        let mut matched = |index, kind, mask, _| emit(index, kind, mask);
        visit_document(text, |depth, line, kind| {
            scan.event(depth, line, kind, hidden.as_ref(), &mut matched)
        })?;
        scan.close(0, &mut matched);
        Ok(!scan.overlap)
    }
}

/// The current block and all ancestor state survive a physical read.
/// Syntax borrows the input for the whole pass except at window boundaries.
struct Scan<'p, K> {
    plan: &'p ScanPlan,
    frames: Vec<(K, Frame)>,
    cursors: Vec<[usize; 2]>,
    next: usize,
    overlap: bool,
}

impl<'p, K> Scan<'p, K> {
    fn new(plan: &'p ScanPlan, root: K) -> Self {
        let start = State {
            region: TextRegion::Current,
            styles: 0,
        };
        Self {
            plan,
            frames: vec![(
                root,
                Frame {
                    position: 0,
                    path: 0,
                    entry: start,
                    cursor: start,
                    prose: 0,
                    collect_text: false,
                    descendants: 0,
                    visibility: Visibility::ROOT,
                    hits: Hits::default(),
                },
            )],
            cursors: vec![[0, 0]; plan.phrases.len()],
            next: 0,
            overlap: false,
        }
    }
}

impl<'p> Scan<'p, NodeKind> {
    fn resume(&mut self) -> Scan<'p, Syntax<'_>> {
        Scan {
            plan: self.plan,
            frames: self
                .frames
                .iter()
                .map(|(kind, state)| (kind.syntax(), *state))
                .collect(),
            cursors: std::mem::take(&mut self.cursors),
            next: self.next,
            overlap: self.overlap,
        }
    }
}

impl<'p, 'a> Scan<'p, Syntax<'a>> {
    fn save(self) -> Scan<'p, NodeKind> {
        Scan {
            plan: self.plan,
            frames: self
                .frames
                .into_iter()
                .map(|(kind, state)| (kind.into_owned(), state))
                .collect(),
            cursors: self.cursors,
            next: self.next,
            overlap: self.overlap,
        }
    }

    fn filter_window(
        &mut self,
        window: Window<'a>,
        mut emit: impl FnMut(usize, Syntax<'a>, u64, TextRegion),
    ) -> Result<(), ParseError> {
        let hidden = self.plan.needs_visibility.then(HiddenInsets::default);
        let depth = window
            .scan(|depth, line, kind| self.event(depth, line, kind, hidden.as_ref(), &mut emit))?;
        if self.frames.len() > depth + 1 {
            self.cursors.fill([0, 0]);
            self.close(depth, &mut emit);
        }
        Ok(())
    }

    fn event(
        &mut self,
        depth: usize,
        line: u32,
        kind: Syntax<'a>,
        hidden: Option<&HiddenInsets>,
        emit: &mut impl FnMut(usize, Syntax<'a>, u64, TextRegion),
    ) {
        let plan = self.plan;
        let position = self.next;
        self.next += 1;
        if self.frames.len() > depth + 1 || matches!(kind, Syntax::Block { .. }) {
            self.cursors.fill([0, 0]);
        }
        self.close(depth, emit);
        let parent = &mut self.frames[depth].1;
        if let Syntax::Block { tag, args, .. } = kind {
            let private = hidden.is_some_and(|index| index.hidden(line, tag, args));
            let visibility = parent.visibility.enter(plan, tag, args, private);
            let path = plan.enter(parent.path, kind, &mut self.overlap);
            let entry = parent.cursor;
            let collect_text = collects_text(tag, parent.collect_text);
            self.frames.push((
                kind,
                Frame {
                    position,
                    path,
                    entry,
                    cursor: entry,
                    prose: 0,
                    collect_text,
                    descendants: 0,
                    visibility,
                    hits: Hits::default(),
                },
            ));
            return;
        }
        let active = plan.active(parent.cursor);
        let eligible = parent.collect_text || !matches!(kind, Syntax::Text(_));
        if let Some(text) = kind.prose_text() {
            if eligible {
                parent.prose |= active;
            }
            for (phrase, cursor) in plan.phrases.iter().zip(&mut self.cursors) {
                phrase.append(parent, text, cursor);
            }
        }
        // A directive can match a structural arm but never a state test.
        let direct = if parent.collect_text && matches!(kind, Syntax::Text(_)) {
            active
        } else {
            0
        };
        let found = plan.matches(kind, direct, 0, parent.visibility, parent.path);
        parent.descendants |= found;
        if found & plan.results != 0 {
            let region = if !parent.collect_text && matches!(kind, Syntax::Text(_)) {
                TextRegion::Current
            } else {
                parent.cursor.region
            };
            emit(position, kind, found, region);
        }
        if let Syntax::Property { key, value } = kind {
            let cursor = &mut parent.cursor;
            cursor.region = advance_region(cursor.region, parent.entry.region, key);
            for (prop, bit) in &plan.properties {
                if prop.key == key {
                    if matches_property(value, prop) {
                        cursor.styles |= *bit;
                    } else {
                        cursor.styles &= !bit;
                    }
                }
            }
        }
    }

    fn close(&mut self, depth: usize, emit: &mut impl FnMut(usize, Syntax<'a>, u64, TextRegion)) {
        while self.frames.len() > depth + 1 {
            let (kind, mut frame) = self.frames.pop().unwrap();
            let parent = &mut self.frames.last_mut().unwrap().1;
            let contains = frame.hits.finish(frame.entry.region);
            let found = self.plan.matches(
                kind,
                self.plan.active(frame.entry) | frame.prose | contains,
                frame.descendants,
                frame.visibility,
                parent.path,
            );
            if found & self.plan.results != 0 {
                emit(frame.position, kind, found, frame.entry.region);
            }
            // Only prose propagates. An empty styled inset matches its own
            // property filter but supplies no matching text to its parent.
            parent.hits.include(frame.hits);
            parent.prose |= frame.prose;
            parent.descendants |= frame.descendants | found;
        }
    }
}
