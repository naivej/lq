//! Read flat unions of structural, style and change tests without a tree.
//! Track which tests hold at the current cursor. At block close combine
//! the state on entry with the tests witnessed on actual descendant prose.
mod filters;
mod phrases;
#[cfg(test)]
mod tests;

use super::{PropertyArg, matches_property};
use crate::ast::{NodeLabel, Syntax};
use crate::parser::{ParseError, visit_document};
use crate::text_utils::{TextRegion, advance_region, branches::HiddenInsets};
use crate::traversal::collects_text;
use filters::{Filter, Visibility};
use phrases::{Hits, Phrase};

#[derive(Default)]
pub(crate) struct FlatSelector {
    filters: Vec<Filter>,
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

struct Frame<'a> {
    kind: Syntax<'a>,
    position: usize,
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

/// Structural tests can decide on entry. A block's style predicates may
/// first be satisfied by its last descendant. In that case replay the
/// same scanner events using the matches recorded on the first pass.
pub(crate) enum Selection<'a> {
    Direct(&'a FlatSelector),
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

impl FlatSelector {
    pub(crate) fn direct(&self) -> Option<Selection<'_>> {
        (self.structural && self.ordered == 0).then_some(Selection::Direct(self))
    }

    pub(crate) fn select(&self, text: &str) -> Result<Selection<'_>, ParseError> {
        if let Some(selection) = self.direct() {
            return Ok(selection);
        }
        Ok(Selection::Recorded {
            matches: self.record(text, |_| {})?,
            next: 0,
        })
    }

    fn record<'a>(
        &self,
        text: &'a str,
        mut observe: impl FnMut(Syntax<'a>),
    ) -> Result<Matches, ParseError> {
        let mut matches = Matches::default();
        // Only positional arms need independent ranks. All other arms
        // can contribute directly to the final set, even when they overlap.
        let mut candidates = Vec::new();
        if self.ordered != 0 {
            candidates.resize_with(self.filters.len(), Matches::default);
        }
        self.scan(text, |index, kind, mask| {
            observe(kind);
            if mask & self.results & !self.ordered != 0 {
                matches.insert(index);
            }
            let mut arms = mask & self.ordered;
            while arms != 0 {
                candidates[arms.trailing_zeros() as usize].insert(index);
                arms &= arms - 1;
            }
        })?;
        for (filter, hits) in self.filters.iter().zip(candidates) {
            filter.apply_positions(hits, &mut matches);
        }
        Ok(matches)
    }

    pub(crate) fn counts<'a>(
        &self,
        text: &'a str,
        mut emit: impl FnMut(NodeLabel<'a>, usize),
    ) -> Result<(), ParseError> {
        if self.ordered == 0 {
            return self.scan(text, |_, kind, _| emit(kind.label(), 1));
        }

        // A selector prefix can match several full labels. If all candidates
        // share one, the size of the union is already the complete answer.
        let mut first = None;
        let mut mixed = false;
        let matches = self.record(text, |kind| {
            let label = kind.label();
            mixed |= *first.get_or_insert(label) != label;
        })?;
        if matches.words.is_empty() {
            return Ok(());
        }
        if let Some(label) = first.filter(|_| !mixed) {
            emit(label, matches.count());
            return Ok(());
        }
        let mut next = 0;
        visit_document(text, |_, _, kind| {
            if matches.contains(next) {
                emit(kind.label(), 1);
            }
            next += 1;
        })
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
    ) -> Result<(), ParseError> {
        let mut next = 0;
        if self.structural {
            return visit_document(text, |_, _, kind| {
                let found = self.structural_hits(kind);
                if found != 0 {
                    emit(next, kind, found);
                }
                next += 1;
            });
        }
        let hidden = self
            .needs_visibility
            .then(|| HiddenInsets::scan(text))
            .transpose()?;
        let start = State {
            region: TextRegion::Current,
            styles: 0,
        };
        let mut cursors = vec![[0, 0]; self.phrases.len()];
        let mut frames = vec![Frame {
            kind: Syntax::Document,
            position: 0,
            entry: start,
            cursor: start,
            prose: 0,
            collect_text: false,
            descendants: 0,
            visibility: Visibility::ROOT,
            hits: Hits::default(),
        }];
        visit_document(text, |depth, line, kind| {
            let position = next;
            next += 1;
            if frames.len() > depth + 1 || matches!(kind, Syntax::Block { .. }) {
                cursors.fill([0, 0]);
            }
            self.close(&mut frames, depth, &mut emit);
            let parent = &mut frames[depth];
            if let Syntax::Block { tag, args, .. } = kind {
                let private = hidden
                    .as_ref()
                    .is_some_and(|index| index.hidden(line, tag, args));
                let visibility = parent.visibility.enter(self, tag, args, private);
                let entry = parent.cursor;
                let collect_text = collects_text(tag, parent.collect_text);
                frames.push(Frame {
                    kind,
                    position,
                    entry,
                    cursor: entry,
                    prose: 0,
                    collect_text,
                    descendants: 0,
                    visibility,
                    hits: Hits::default(),
                });
                return;
            }
            let active = self.active(parent.cursor);
            let eligible = parent.collect_text || !matches!(kind, Syntax::Text(_));
            if let Some(text) = kind.prose_text() {
                if eligible {
                    parent.prose |= active;
                }
                for (phrase, cursor) in self.phrases.iter().zip(&mut cursors) {
                    phrase.append(parent, text, cursor);
                }
            }
            // A directive can match a structural arm but never a state test.
            let direct = if parent.collect_text && matches!(kind, Syntax::Text(_)) {
                active
            } else {
                0
            };
            let found = self.matches(kind, direct, 0, parent.visibility);
            parent.descendants |= found;
            if found & self.results != 0 {
                emit(position, kind, found);
            }
            if let Syntax::Property { key, value } = kind {
                let cursor = &mut parent.cursor;
                cursor.region = advance_region(cursor.region, parent.entry.region, key);
                for (prop, bit) in &self.properties {
                    if prop.key == key {
                        if matches_property(value, prop) {
                            cursor.styles |= *bit;
                        } else {
                            cursor.styles &= !bit;
                        }
                    }
                }
            }
        })?;
        self.close(&mut frames, 0, &mut emit);
        Ok(())
    }

    fn close<'a>(
        &self,
        frames: &mut Vec<Frame<'a>>,
        depth: usize,
        emit: &mut impl FnMut(usize, Syntax<'a>, u64),
    ) {
        while frames.len() > depth + 1 {
            let mut frame = frames.pop().unwrap();
            let contains = frame.hits.finish(frame.entry.region);
            let found = self.matches(
                frame.kind,
                self.active(frame.entry) | frame.prose | contains,
                frame.descendants,
                frame.visibility,
            );
            if found & self.results != 0 {
                emit(frame.position, frame.kind, found);
            }
            // Only prose propagates. An empty styled inset matches its own
            // property filter but supplies no matching text to its parent.
            let parent = frames.last_mut().unwrap();
            parent.hits.include(frame.hits);
            parent.prose |= frame.prose;
            parent.descendants |= frame.descendants | found;
        }
    }
}
