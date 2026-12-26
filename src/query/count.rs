//! Flat unions of style and change tests can be counted without a tree.
//! Track which tests hold at the current cursor. At block close combine
//! the state on entry with the tests witnessed on actual descendant prose.
use super::{
    PropertyArg, ScopeState, SelectorPart, StatePred, group_scope, matches_property, parse_selector,
};
use crate::ast::Syntax;
use crate::parser::{ParseError, visit_document};
use crate::text_utils::{TextRegion, advance_region};
use crate::traversal::collects_text;

pub(crate) struct StateCount {
    arms: Vec<(SelectorPart, u64)>,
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
    entry: State,
    cursor: State,
    prose: u64,
    collect_text: bool,
}

impl StateCount {
    pub(crate) fn parse(raw: &str) -> Option<Self> {
        let mut plan = Self {
            arms: Vec::new(),
            properties: Vec::new(),
            current: 0,
            inserted: 0,
            deleted: 0,
        };
        let mut count = 0;
        for group in parse_selector(raw).ok()? {
            let [part] = group.as_slice() else {
                return None;
            };
            let predicates = group_scope(&group).ok()?;
            // A bare text selector also needs document branch visibility.
            if part.combinator.is_some()
                || part.pseudos.len() != predicates.len()
                || (part.tag.as_deref()? == "text" && predicates.is_empty())
            {
                return None;
            }
            let mut required = 0;
            for predicate in predicates {
                // One flag per test. Larger expressions use the general matcher.
                let bit = 1u64.checked_shl(count)?;
                count += 1;
                required |= bit;
                match predicate {
                    StatePred::Change(ScopeState::Current) => plan.current |= bit,
                    StatePred::Change(ScopeState::Inserted) => plan.inserted |= bit,
                    StatePred::Change(ScopeState::Deleted) => plan.deleted |= bit,
                    StatePred::Property(prop) => plan.properties.push((prop, bit)),
                }
            }
            plan.arms.push((group.into_iter().next()?, required));
        }
        (count > 0).then_some(plan)
    }

    fn active(&self, state: State) -> u64 {
        state.styles
            | match state.region {
                TextRegion::Current => self.current,
                TextRegion::Inserted => self.inserted,
                TextRegion::Deleted => self.deleted,
            }
    }

    fn matches(&self, kind: Syntax<'_>, active: u64) -> bool {
        self.arms
            .iter()
            .any(|(part, needed)| active & needed == *needed && part.matches_syntax(kind))
    }

    pub(crate) fn visit<'a>(
        &self,
        text: &'a str,
        mut emit: impl FnMut(Syntax<'a>),
    ) -> Result<(), ParseError> {
        let start = State {
            region: TextRegion::Current,
            styles: 0,
        };
        let mut frames = vec![Frame {
            kind: Syntax::Document,
            entry: start,
            cursor: start,
            prose: 0,
            collect_text: false,
        }];
        visit_document(text, |depth, _, kind| {
            self.close(&mut frames, depth, &mut emit);
            let parent = &mut frames[depth];
            if let Syntax::Block { tag, .. } = kind {
                let entry = parent.cursor;
                let collect_text = collects_text(tag, parent.collect_text);
                frames.push(Frame {
                    kind,
                    entry,
                    cursor: entry,
                    prose: 0,
                    collect_text,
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
            if self.matches(kind, direct) {
                emit(kind);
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
        emit: &mut impl FnMut(Syntax<'a>),
    ) {
        while frames.len() > depth + 1 {
            let frame = frames.pop().unwrap();
            if self.matches(frame.kind, self.active(frame.entry) | frame.prose) {
                emit(frame.kind);
            }
            // Only prose propagates. An empty styled inset matches its own
            // property filter but supplies no matching text to its parent.
            frames.last_mut().unwrap().prose |= frame.prose;
        }
    }
}
