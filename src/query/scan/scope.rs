//! A search scope can depend on prose that occurs after its owner.
//! Keep the source of an undecided page so its paragraphs can still
//! be searched without reopening a file that may have changed.
use super::{Matches, Ranks, ScanPlan, Visibility, reader::Filtered};
use crate::ast::{SavedSyntax, Syntax};
use crate::parser::{
    ParseError,
    stream::{SavedWindow, Window},
};
use crate::text_utils::{branches::HiddenInsets, is_change_marker_key};
use std::collections::VecDeque;

/// A search owner is in scope if it or an ancestor matched, and the
/// matching arm permits every intervening hidden inset. Keep one mask
/// per open block, including blocks outside the main body.
pub(crate) struct BlockScope<'p> {
    plan: &'p ScanPlan,
    pending: Option<Box<Pending<'p>>>,
    roots: Vec<Matches>,
    latest: Option<usize>,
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
    fn immediate_scope(&self) -> bool {
        self.ordered == 0
            && self
                .filters
                .iter()
                .all(|f| f.required == 0 && f.excluded == 0)
    }

    fn blocks(&self) -> BlockScope<'_> {
        BlockScope {
            plan: self,
            pending: None,
            roots: Vec::new(),
            latest: None,
            next: 0,
            open: Vec::new(),
        }
    }

    pub(crate) fn window_scope(&self) -> Option<BlockScope<'_>> {
        let mut scope = self.blocks();
        if !self.immediate_scope() {
            scope
                .roots
                .resize_with(self.filters.len(), Matches::default);
            scope.pending = Some(Box::new(Pending {
                filter: self.filtered(true)?,
                pages: VecDeque::new(),
                ready: 0,
            }));
        }
        Some(scope)
    }

    pub(crate) fn scoped_blocks(&self, source: &str) -> Result<Option<BlockScope<'_>>, ParseError> {
        let mut scope = self.blocks();
        if !self.immediate_scope() {
            let mut ranks = Ranks::separate(self, self.results);
            if !self.scan(source, |index, _, mask| ranks.record(index, mask))? {
                return Ok(None);
            }
            scope.roots = ranks.resolved();
        }
        Ok(Some(scope))
    }
}

struct Pending<'p> {
    filter: Filtered<'p>,
    pages: VecDeque<ScopePage>,
    ready: usize,
}

pub(crate) struct ScopePage {
    first: usize,
    end: usize,
    source: SavedWindow,
    depth: usize,
    trail: Option<Vec<(u32, u16, SavedSyntax)>>,
}

impl ScopePage {
    pub(crate) fn source(self) -> SavedWindow {
        self.source
    }

    pub(crate) fn first_line(&self) -> usize {
        self.source.first_line()
    }

    pub(crate) fn structure<'a>(&'a self, mut visit: impl FnMut(usize, u32, Syntax<'a>)) -> usize {
        for &(line, depth, kind) in self.trail.as_ref().expect("sparse replay") {
            visit(depth.into(), line, self.source.syntax(kind));
        }
        self.depth
    }
}

impl BlockScope<'_> {
    /// A simple scope is known on entry. More complex filters may need
    /// later lines, so return only pages whose ranks can no longer change.
    pub(crate) fn prepare<'a>(
        &mut self,
        window: Window<'a>,
    ) -> Result<Option<Window<'a>>, ParseError> {
        let Some(pending) = &mut self.pending else {
            return Ok(Some(window));
        };
        if pending.filter.overlap() {
            window.visit(|_, _, _| {})?;
            return Ok(None);
        }
        let text = window.text();
        let mut page = ScopePage {
            first: pending.filter.next(),
            end: 0,
            source: window.save(),
            depth: 0,
            // Only keep shortcuts for two adjacent windows. A scope
            // such as body:contains(...) can stay open until EOF.
            trail: (pending.pages.len() < 2).then(Vec::new),
        };
        let last = pending.filter.takes_last();
        let previous = self.latest;
        // A rejected page still affects addresses, document boundaries
        // and the change state inherited by the next selected owner.
        let open = pending.filter.visit(
            window,
            |depth, line, kind| {
                if let Some(trail) = &mut page.trail
                    && (depth <= 1
                    || matches!(kind, Syntax::Block { .. })
                    || matches!(kind, Syntax::Property { key, .. } if is_change_marker_key(key)))
                {
                    // A page of short directives may cost more to index
                    // than to scan normally. Its original source is intact.
                    if trail.len() >= 4096 {
                        page.trail=None;
                    } else {
                        trail.push((line, depth as u16, SavedSyntax::new(text, kind)));
                    }
                }
            },
            |pos, mut mask| {
                if last {
                    self.latest = Some(pos);
                    return;
                }
                while mask != 0 {
                    self.roots[mask.trailing_zeros() as usize].insert(pos);
                    mask &= mask - 1;
                }
            },
        )?;
        page.end = pending.filter.next();
        page.depth = pending.filter.depth();
        pending.pages.push_back(page);
        if previous != self.latest {
            for frame in &mut self.open {
                frame.selected = 0;
            }
        }
        pending.ready = open.map_or(pending.pages.len(), |position| {
            pending.pages.partition_point(|page| page.first <= position) - 1
        });
        Ok(None)
    }

    /// Earlier owners become ineligible if a later :last winner appears.
    pub(crate) fn latest(&self) -> Option<usize> {
        self.latest
    }

    pub(crate) fn next_page(&mut self) -> Option<ScopePage> {
        let pending = self.pending.as_mut()?;
        pending.ready = pending.ready.checked_sub(1)?;
        pending.pages.pop_front()
    }

    pub(crate) fn needed(&self, page: &ScopePage) -> bool {
        debug_assert_eq!(self.next, page.first);
        let range = page.first..page.end;
        page.trail.is_none()
            || self.open.iter().any(|f| f.selected != 0)
            || if let Some(winner) = self.latest {
                range.contains(&winner)
            } else {
                self.roots
                    .iter()
                    .any(|set| set.positions_in(range.clone()).next().is_some())
            }
    }

    pub(crate) fn resume_after(&mut self, page: &ScopePage) {
        self.next = page.end;
        self.open.truncate(page.depth);
    }

    pub(crate) fn complete(&self) -> bool {
        self.pending
            .as_ref()
            .is_none_or(|p| !p.filter.overlap() && p.pages.is_empty())
    }

    pub(crate) fn includes(
        &mut self,
        depth: usize,
        line: u32,
        kind: Syntax<'_>,
        hidden: &HiddenInsets,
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
        } else if let Some(winner) = self.latest {
            (
                if index == winner {
                    self.plan.results
                } else {
                    0
                },
                0,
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
