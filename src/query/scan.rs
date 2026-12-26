//! Read flat unions of structural, style and change tests without a tree.
//! Track which tests hold at the current cursor. At block close combine
//! the state on entry with the tests witnessed on actual descendant prose.
use super::{
    PropertyArg, ScopeState, SelectorPart, StatePred, group_scope, matches_property, parse_selector,
};
use crate::ast::Syntax;
use crate::parser::{ParseError, visit_document};
use crate::text_utils::{TextRegion, advance_region, branches::HiddenInsets};
use crate::traversal::collects_text;

pub(crate) struct FlatSelector {
    arms: Vec<(SelectorPart, u64)>,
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
            Self::Direct(plan) => plan.matches(kind, 0, false),
            Self::Recorded(flags) => flags.next().unwrap_or(false),
        }
    }
}

impl FlatSelector {
    pub(crate) fn parse(raw: &str, count_only: bool) -> Option<Self> {
        let mut plan = Self {
            arms: Vec::new(),
            structural: false,
            visible_text: false,
            properties: Vec::new(),
            current: 0,
            inserted: 0,
            deleted: 0,
        };
        let mut count = 0;
        let groups = parse_selector(raw).ok()?;
        // Unions targeting text runs respect arm order. Only a tally
        // can merge those arms in source order.
        let text_in_order = count_only || groups.len() == 1;
        for group in groups {
            let [part] = group.as_slice() else {
                return None;
            };
            let predicates = group_scope(&group).ok()?;
            if part.combinator.is_some() || part.pseudos.len() != predicates.len() {
                return None;
            }
            if part.tag.as_deref()? == "text" {
                if !text_in_order {
                    return None;
                }
                plan.visible_text |= predicates.is_empty();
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
        plan.structural = count == 0 && !plan.visible_text;
        (!plan.arms.is_empty()).then_some(plan)
    }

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

    fn matches(&self, kind: Syntax<'_>, active: u64, hidden_text: bool) -> bool {
        self.arms.iter().any(|(part, needed)| {
            (!hidden_text || *needed != 0)
                && active & needed == *needed
                && part.matches_syntax(kind)
        })
    }

    pub(crate) fn visit<'a>(
        &self,
        text: &'a str,
        mut emit: impl FnMut(usize, Syntax<'a>),
    ) -> Result<(), ParseError> {
        let mut next = 0;
        if self.structural {
            return visit_document(text, |_, _, kind| {
                if self.matches(kind, 0, false) {
                    emit(next, kind);
                }
                next += 1;
            });
        }
        let hidden = self
            .visible_text
            .then(|| HiddenInsets::scan(text))
            .transpose()?;
        let mut hidden_depth = None;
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
        }];
        visit_document(text, |depth, line, kind| {
            let position = next;
            next += 1;
            self.close(&mut frames, depth, &mut emit);
            let parent = &mut frames[depth];
            if hidden_depth.is_some_and(|boundary| depth <= boundary) {
                hidden_depth = None;
            }
            if let Syntax::Block { tag, args, .. } = kind {
                if hidden_depth.is_none()
                    && hidden
                        .as_ref()
                        .is_some_and(|index| index.hidden(line, tag, args))
                {
                    hidden_depth = Some(depth);
                }
                let entry = parent.cursor;
                let collect_text = collects_text(tag, parent.collect_text);
                frames.push(Frame {
                    kind,
                    position,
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
            // Only a bare text arm observes visibility. Explicit change
            // and style arms in the same count can still select hidden text.
            let hidden_text = hidden_depth.is_some() && matches!(kind, Syntax::Text(_));
            if self.matches(kind, direct, hidden_text) {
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
            if self.matches(frame.kind, self.active(frame.entry) | frame.prose, false) {
                emit(frame.position, frame.kind);
            }
            // Only prose propagates. An empty styled inset matches its own
            // property filter but supplies no matching text to its parent.
            frames.last_mut().unwrap().prose |= frame.prose;
        }
    }
}
