//! Read flat unions of structural, style and change tests without a tree.
//! Track which tests hold at the current cursor. At block close combine
//! the state on entry with the tests witnessed on actual descendant prose.
mod filters;
#[cfg(test)]
mod tests;

use super::{PropertyArg, matches_property};
use crate::ast::Syntax;
use crate::parser::{ParseError, visit_document};
use crate::text_utils::{TextRegion, advance_region, branches::HiddenInsets};
use crate::traversal::collects_text;
use filters::{Filter, Visibility};

#[derive(Default)]
pub(crate) struct FlatSelector {
    filters: Vec<Filter>,
    results: u64,
    structural: bool,
    visible_text: bool,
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
}

/// Structural tests can decide on entry. A block's style predicates may
/// first be satisfied by its last descendant. In that case replay the
/// same scanner events using the matches recorded on the first pass.
pub(crate) enum Selection<'a> {
    Direct(&'a FlatSelector),
    Recorded(std::vec::IntoIter<bool>),
}

impl Selection<'_> {
    pub(crate) fn next_matches(&mut self, kind: Syntax<'_>) -> bool {
        match self {
            Self::Direct(plan) => plan.structural_match(kind),
            Self::Recorded(flags) => flags.next().unwrap_or(false),
        }
    }
}

impl FlatSelector {
    pub(crate) fn select(&self, text: &str) -> Result<Selection<'_>, ParseError> {
        if self.structural {
            return Ok(Selection::Direct(self));
        }
        let mut flags = Vec::new();
        self.visit(text, |index, _| {
            if index >= flags.len() {
                flags.resize(index + 1, false);
            }
            flags[index] = true;
        })?;
        Ok(Selection::Recorded(flags.into_iter()))
    }

    fn active(&self, state: State) -> u64 {
        state.styles
            | match state.region {
                TextRegion::Current => self.current,
                TextRegion::Inserted => self.inserted,
                TextRegion::Deleted => self.deleted,
            }
    }

    pub(crate) fn visit<'a>(
        &self,
        text: &'a str,
        mut emit: impl FnMut(usize, Syntax<'a>),
    ) -> Result<(), ParseError> {
        let mut next = 0;
        if self.structural {
            return visit_document(text, |_, _, kind| {
                if self.structural_match(kind) {
                    emit(next, kind);
                }
                next += 1;
            });
        }
        let hidden = self
            .visible_text
            .then(|| HiddenInsets::scan(text))
            .transpose()?;
        let start = State {
            region: TextRegion::Current,
            styles: 0,
        };
        let mut frames = vec![Frame {
            kind: Syntax::Document,
            position: 0,
            entry: start,
            cursor: start,
            prose: 0,
            collect_text: false,
            descendants: 0,
            visibility: Visibility::ROOT,
        }];
        visit_document(text, |depth, line, kind| {
            let position = next;
            next += 1;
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
                });
                return;
            }
            let active = self.active(parent.cursor);
            let eligible = parent.collect_text || !matches!(kind, Syntax::Text(_));
            if eligible && kind.prose_text().is_some() {
                parent.prose |= active;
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
                emit(position, kind);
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
        emit: &mut impl FnMut(usize, Syntax<'a>),
    ) {
        while frames.len() > depth + 1 {
            let frame = frames.pop().unwrap();
            let found = self.matches(
                frame.kind,
                self.active(frame.entry) | frame.prose,
                frame.descendants,
                frame.visibility,
            );
            if found & self.results != 0 {
                emit(frame.position, frame.kind);
            }
            // Only prose propagates. An empty styled inset matches its own
            // property filter but supplies no matching text to its parent.
            let parent = frames.last_mut().unwrap();
            parent.prose |= frame.prose;
            parent.descendants |= frame.descendants | found;
        }
    }
}
