//! Compile each single-part selector and its exclusions into tests at
//! block close. A bit records whether any descendant satisfied that test.
//! The general matcher handles relations and larger expressions.
use super::{FlatSelector, phrases::Phrase};
use crate::ast::Syntax;
use crate::query::{
    Part, Plan, Positions, SelectorPart, Test, is_ordinal, parse_selector, part_non_output_insets,
};
use crate::text_utils::{TextRegion, args_match_selector, invisible_inset_type};

pub(super) struct Filter {
    syntax: SelectorPart,
    bit: u64,
    required: u64,
    excluded: u64,
    notes: Vec<Option<String>>,
    bare_text: bool,
    scope: Vec<String>,
}

#[derive(Clone, Copy)]
pub(super) struct Visibility {
    permitted: u64,
    note: Option<&'static str>,
}

impl Visibility {
    pub const ROOT: Self = Self {
        permitted: u64::MAX,
        note: None,
    };

    pub(super) fn permits(self, filter: u64) -> bool {
        self.permitted & filter != 0
    }

    pub fn enter(self, plan: &FlatSelector, tag: &str, args: Option<&str>, hidden: bool) -> Self {
        let mut permitted = self.permitted;
        if hidden {
            // An explicit Note or Branch in one arm never exposes its
            // contents to another. All enclosing boundaries must agree.
            for filter in &plan.filters {
                if !filter
                    .scope
                    .iter()
                    .any(|arg| args_match_selector(args, arg))
                {
                    permitted &= !filter.bit;
                }
            }
        }
        Self {
            permitted,
            note: invisible_inset_type(tag, args).or(self.note),
        }
    }
}

impl FlatSelector {
    pub(crate) fn parse(raw: &str, count_only: bool) -> Option<Self> {
        let groups = parse_selector(raw).ok()?;
        let compiled = Plan::new(&groups).ok()?;
        let mut plan = Self {
            structural: true,
            ..Self::default()
        };
        let mut next_test = 0;
        for group in compiled.groups {
            let mut parts = group.parts.into_iter();
            let part = parts.next()?;
            if parts.next().is_some() {
                return None;
            }
            // Text unions retain arm order except for counts.
            if !count_only && groups.len() > 1 && part.syntax.tag.as_deref() == Some("text") {
                return None;
            }
            plan.ordered |= part.syntax.pseudos.iter().any(is_ordinal);
            plan.results |= plan.add_filter(part, &[], &mut next_test)?;
        }
        (plan.results != 0).then_some(plan)
    }

    fn add_filter(
        &mut self,
        part: Part<'_>,
        enclosing: &[String],
        next_test: &mut u32,
    ) -> Option<u64> {
        if part.syntax.combinator.is_some() || !part.relations.is_empty() {
            return None;
        }
        let bare_text = part.syntax.tag.as_deref() == Some("text") && !part.uses_state;
        if part.contains && part.syntax.tag.as_deref() == Some("text") {
            // Let the CLI explain why a text node cannot be searched.
            return None;
        }
        self.needs_visibility |= bare_text || part.contains;
        self.structural &= !bare_text && part.tests.is_empty();
        let mut scope = enclosing.to_vec();
        scope.extend(part_non_output_insets(&part.syntax).map(str::to_owned));
        let mut required = 0;
        let mut excluded = 0;
        let mut notes = Vec::new();
        let mut phrases = Vec::new();
        fn require(next: &mut u32, required: &mut u64) -> Option<u64> {
            let bit = 1u64.checked_shl(*next)?;
            *next += 1;
            *required |= bit;
            Some(bit)
        }

        for test in part.tests {
            match test {
                Test::Not(inner) => excluded |= self.add_filter(*inner, &scope, next_test)?,
                Test::Note(note) => notes.push(note),
                Test::Contains(search) => {
                    phrases.push((search.into_needle(), require(next_test, &mut required)?))
                }
                Test::Change(want) => {
                    let bit = require(next_test, &mut required)?;
                    match want {
                        TextRegion::Current => self.current |= bit,
                        TextRegion::Inserted => self.inserted |= bit,
                        TextRegion::Deleted => self.deleted |= bit,
                    }
                }
                Test::Property(property) => self
                    .properties
                    .push((property, require(next_test, &mut required)?)),
            }
        }
        let bit = 1u64.checked_shl(self.filters.len() as u32)?;
        if !phrases.is_empty() {
            self.with_contains |= bit;
            for (needle, test) in phrases {
                self.phrases.push(Phrase::new(needle, bit, test));
            }
        }
        self.filters.push(Filter {
            syntax: part.syntax.into_owned(),
            bit,
            required,
            excluded,
            notes,
            bare_text,
            scope,
        });
        Some(bit)
    }

    pub(super) fn apply_positions(&self, hits: &mut [u64]) {
        for filter in &self.filters {
            let bit = filter.bit;
            if self.results & bit == 0 || !filter.syntax.pseudos.iter().any(is_ordinal) {
                continue;
            }
            let count = hits.iter().filter(|&&mask| mask & bit != 0).count();
            let selected = Positions::select(count as u128, &filter.syntax.pseudos)
                .expect("a flat arm has at most one hit per source node");
            let mut keep = selected.indices(0..count).peekable();
            for (rank, mask) in hits.iter_mut().filter(|m| **m & bit != 0).enumerate() {
                if keep.next_if_eq(&rank).is_none() {
                    *mask &= !bit;
                }
            }
        }
    }

    pub(super) fn structural_hits(&self, kind: Syntax<'_>) -> u64 {
        self.filters
            .iter()
            .filter(|filter| filter.syntax.matches_syntax(kind))
            .fold(0, |mask, filter| mask | filter.bit)
    }

    pub(super) fn structural_match(&self, kind: Syntax<'_>) -> bool {
        self.filters
            .iter()
            .any(|filter| filter.syntax.matches_syntax(kind))
    }

    pub(super) fn matches(
        &self,
        kind: Syntax<'_>,
        active: u64,
        descendants: u64,
        visibility: Visibility,
    ) -> u64 {
        let mut found = 0;
        for filter in &self.filters {
            if active & filter.required == filter.required
                // An exclusion containing a phrase can also reject the
                // current block. Its inner filter was compiled first.
                && (descendants | (found & self.with_contains)) & filter.excluded == 0
                && filter.syntax.matches_syntax(kind)
                && !(filter.bare_text
                    && matches!(kind, Syntax::Text(_))
                    && !visibility.permits(filter.bit))
                && filter.notes.iter().all(|want| {
                    visibility
                        .note
                        .is_some_and(|name| want.as_deref().is_none_or(|w| w == name))
                })
            {
                found |= filter.bit;
            }
        }
        found
    }
}
