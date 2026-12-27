//! Test ancestors on entry and the target with its exclusions on exit.
//! The general matcher handles sibling relations and larger expressions.
use super::{Matches, ScanPlan, phrases::Phrase};
use crate::ast::Syntax;
use crate::query::{
    Part, Plan, Positions, SelectorPart, Test, is_ordinal, parse_selector, part_non_output_insets,
};
use crate::text_utils::{TextRegion, args_match_selector, invisible_inset_type};

pub(super) struct Filter {
    pub(super) syntax: SelectorPart,
    bit: u64,
    ancestor: u64,
    required: u64,
    excluded: u64,
    notes: Vec<Option<String>>,
    bare_text: bool,
    scope: Vec<String>,
}

/// One bit per step of a strict descendant chain. Siblings receive the
/// same parent path, so a closed block cannot enable a later sibling.
pub(super) struct Ancestor {
    syntax: SelectorPart,
    bit: u64,
    previous: u64,
    ordered: bool,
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

    pub fn enter(self, plan: &ScanPlan, tag: &str, args: Option<&str>, hidden: bool) -> Self {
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

impl Filter {
    pub(super) fn apply_positions(&self, hits: Matches, matches: &mut Matches) {
        let count = hits.count();
        if count == 0 {
            return;
        }
        let selected = Positions::select(count as u128, &self.syntax.pseudos)
            .expect("the scan has at most one hit per source node");
        let mut keep = selected.indices(0..count).peekable();
        for (rank, position) in hits.positions().enumerate() {
            if keep.peek().is_none() {
                break;
            }
            if keep.next_if_eq(&rank).is_some() {
                matches.insert(position);
            }
        }
    }
}

impl ScanPlan {
    pub(crate) fn parse(raw: &str, count_only: bool) -> Option<Self> {
        let groups = parse_selector(raw).ok()?;
        let compiled = Plan::new(&groups).ok()?;
        let mut plan = Self {
            structural: true,
            ..Self::default()
        };
        let mut next_test = 0;
        for mut group in compiled.groups {
            let part = group.parts.pop()?;
            // Text unions retain arm order except for counts.
            plan.arm_order |=
                !count_only && groups.len() > 1 && part.syntax.tag.as_deref() == Some("text");
            let ordered = part.syntax.pseudos.iter().any(is_ordinal);
            let mut ancestor = 0;
            let mut scope = Vec::new();
            for step in group.parts {
                if step.syntax.combinator.is_some() || !step.syntax.pseudos.is_empty() {
                    return None;
                }
                plan.structural = false;
                scope.extend(part_non_output_insets(&step.syntax).map(str::to_owned));
                let bit = 1u64.checked_shl(plan.ancestors.len() as u32)?;
                plan.ancestors.push(Ancestor {
                    syntax: step.syntax.into_owned(),
                    previous: ancestor,
                    bit,
                    ordered,
                });
                ancestor = bit;
            }
            let bit = plan.add_filter(part, &scope, ancestor, &mut next_test)?;
            plan.results |= bit;
            if ordered {
                plan.ordered |= bit;
            }
        }
        (plan.results != 0).then_some(plan)
    }

    fn add_filter(
        &mut self,
        part: Part<'_>,
        enclosing: &[String],
        ancestor: u64,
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
                Test::Not(inner) => excluded |= self.add_filter(*inner, &scope, 0, next_test)?,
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
            ancestor,
            required,
            excluded,
            notes,
            bare_text,
            scope,
        });
        Some(bit)
    }

    pub(super) fn enter(&self, parent: u64, kind: Syntax<'_>) -> (u64, bool) {
        let mut path = parent;
        let mut overlap = false;
        for step in &self.ancestors {
            // Test the inherited path, never a bit set by the same opener.
            if parent & step.previous == step.previous && step.syntax.matches_syntax(kind) {
                // Repeated anchors can reach a node by multiple paths. Its
                // position then belongs to the general path matcher, which
                // preserves duplicates until the last positional filter.
                overlap |= step.ordered && parent & step.bit != 0;
                path |= step.bit;
            }
        }
        (path, overlap)
    }

    pub(super) fn structural_hits(&self, kind: Syntax<'_>) -> u64 {
        self.filters
            .iter()
            .filter(|filter| filter.syntax.matches_syntax(kind))
            .fold(0, |mask, filter| mask | filter.bit)
    }

    pub(super) fn matches(
        &self,
        kind: Syntax<'_>,
        active: u64,
        descendants: u64,
        visibility: Visibility,
        path: u64,
    ) -> u64 {
        let mut found = 0;
        for filter in &self.filters {
            if path & filter.ancestor == filter.ancestor
                && active & filter.required == filter.required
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

/// A search owner is in scope if it or an ancestor matched, and the
/// matching arm permits every intervening hidden inset. Keep one mask
/// per open block, including blocks outside the main body.
pub(crate) struct BlockScope<'p> {
    plan: &'p ScanPlan,
    roots: Vec<Matches>,
    next: usize,
    open: Vec<ScopeFrame>,
}

#[derive(Clone, Copy)]
struct ScopeFrame {
    path: u64,
    visibility: Visibility,
    selected: u64,
}

impl ScanPlan {
    pub(crate) fn immediate_scope(&self) -> bool {
        self.ordered == 0
            && self
                .filters
                .iter()
                .all(|f| f.required == 0 && f.excluded == 0)
    }

    pub(crate) fn blocks(&self) -> BlockScope<'_> {
        BlockScope {
            plan: self,
            roots: Vec::new(),
            next: 0,
            open: Vec::new(),
        }
    }

    pub(crate) fn scoped_blocks(
        &self,
        source: &str,
    ) -> Result<Option<BlockScope<'_>>, crate::parser::ParseError> {
        let mut scope = self.blocks();
        if !self.immediate_scope() {
            let mut ranks = super::Ranks::separate(self, self.results);
            if !self.scan(source, |index, _, mask| ranks.record(index, mask))? {
                return Ok(None);
            }
            scope.roots = ranks.resolved();
        }
        Ok(Some(scope))
    }
}

impl BlockScope<'_> {
    pub(crate) fn includes(
        &mut self,
        depth: usize,
        line: u32,
        kind: Syntax<'_>,
        hidden: &crate::text_utils::branches::HiddenInsets,
    ) -> bool {
        let index = self.next;
        self.next += 1;
        let Syntax::Block { tag, args, .. } = kind else {
            return false;
        };
        self.open.truncate(depth);
        let parent = self.open.last().copied().unwrap_or(ScopeFrame {
            path: 0,
            visibility: Visibility::ROOT,
            selected: 0,
        });
        let visibility =
            parent
                .visibility
                .enter(self.plan, tag, args, hidden.hidden(line, tag, args));
        let (matches, path) = if self.roots.is_empty() {
            (
                self.plan.matches(kind, 0, 0, visibility, parent.path),
                self.plan.enter(parent.path, kind).0,
            )
        } else {
            let mut matches = 0;
            for (arm, roots) in self.roots.iter().enumerate() {
                if roots.contains(index) {
                    matches |= 1 << arm;
                }
            }
            (matches, 0)
        };
        let selected = (parent.selected | matches) & visibility.permitted;
        self.open.push(ScopeFrame {
            path,
            visibility,
            selected,
        });
        selected != 0
    }
}
