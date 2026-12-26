//! Compile each single-part selector and its exclusions into tests at
//! block close. A bit records whether any descendant satisfied that test.
//! The general matcher handles relations, positions and larger expressions.
use super::FlatSelector;
use crate::ast::Syntax;
use crate::query::{Part, Plan, SelectorPart, Test, parse_selector, part_non_output_insets};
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
        if part.syntax.combinator.is_some() || part.syntax.pseudos.len() != part.tests.len() {
            return None;
        }
        let bare_text = part.syntax.tag.as_deref() == Some("text") && !part.uses_state;
        self.visible_text |= bare_text;
        self.structural &= !bare_text && part.tests.is_empty();
        let mut scope = enclosing.to_vec();
        scope.extend(part_non_output_insets(&part.syntax).map(str::to_owned));
        let mut required = 0;
        let mut excluded = 0;
        let mut notes = Vec::new();
        for test in part.tests {
            match test {
                Test::Not(inner) => excluded |= self.add_filter(*inner, &scope, next_test)?,
                Test::Note(note) => notes.push(note),
                Test::Contains(_) => return None,
                Test::Change(_) | Test::Property(_) => {
                    let bit = 1u64.checked_shl(*next_test)?;
                    *next_test += 1;
                    required |= bit;
                    match test {
                        Test::Change(TextRegion::Current) => self.current |= bit,
                        Test::Change(TextRegion::Inserted) => self.inserted |= bit,
                        Test::Change(TextRegion::Deleted) => self.deleted |= bit,
                        Test::Property(property) => self.properties.push((property, bit)),
                        _ => unreachable!(),
                    }
                }
            }
        }
        let bit = 1u64.checked_shl(self.filters.len() as u32)?;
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
                && descendants & filter.excluded == 0
                && filter.syntax.matches_syntax(kind)
                && !(filter.bare_text
                    && matches!(kind, Syntax::Text(_))
                    && visibility.permitted & filter.bit == 0)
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
