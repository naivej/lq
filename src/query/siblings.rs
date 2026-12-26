//! A sibling step selects a suffix for each anchor. Keep the suffixes
//! shared and only emit repeated hits that later filters can observe.
use super::{
    Matcher, NodeId, NonOutputScope, Positions, PseudoName, QueryError, SelectorPart, is_ordinal,
    is_relation, parse_nth_match_formula,
};
use crate::ast::Document;
use std::collections::{BinaryHeap, HashMap};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Occurrences {
    First(usize),
    Last,
    All,
}

impl Occurrences {
    /// Before the next positional filter every copy of a node has the
    /// same descendants, siblings and relationship tests. Its k+1st copy
    /// cannot contribute to the first k results. The same reasoning from
    /// the end gives :last. An unbounded stride still needs every copy.
    fn needed(steps: &[SelectorPart], consumed: usize) -> Self {
        let next = steps
            .iter()
            .flat_map(|step| &step.pseudos)
            .skip(consumed)
            .find(|p| is_ordinal(p));
        match next.map(|p| p.name) {
            Some(PseudoName::Last) => Self::Last,
            Some(PseudoName::NthMatch) => {
                match next
                    .and_then(|p| p.arg_raw.as_deref())
                    .and_then(parse_nth_match_formula)
                {
                    Some((a, b)) if a <= 0 => Self::First(b.max(1) as usize),
                    _ => Self::All,
                }
            }
            _ => Self::First(1),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct SiblingCtx {
    parent: NodeId,
    index: usize,
}

/// One link per reachable node identifies its sibling range. A snippet's
/// top-level nodes are siblings under the synthetic document root, too.
pub(super) fn build_parent_index(doc: &Document, root: NodeId) -> Vec<Option<SiblingCtx>> {
    fn walk(doc: &Document, parent: NodeId, links: &mut [Option<SiblingCtx>]) {
        for (index, &child) in doc.node(parent).children.iter().enumerate() {
            links[child.index()] = Some(SiblingCtx { parent, index });
            walk(doc, child, links);
        }
    }
    let mut links = vec![None; doc.node_count()];
    walk(doc, root, &mut links);
    links
}

/// All anchors under a parent see suffixes of the same matches. The offsets
/// include descendants of each sibling, in tree order.
#[derive(Default)]
struct SiblingMatches {
    first: usize,
    offsets: Vec<usize>,
    hits: Vec<NodeId>,
    // Each stride residue covers an independent suffix. The k smallest
    // starts tell us where k copies of every later hit have been seen.
    emitted: HashMap<usize, BinaryHeap<usize>>,
}

impl SiblingMatches {
    fn scan(
        &mut self,
        matcher: &Matcher<'_>,
        siblings: &[NodeId],
        part: &SelectorPart,
        scope: &NonOutputScope<'_>,
        allowed: Option<&[bool]>,
    ) -> Result<(), QueryError> {
        for &sibling in &siblings[self.first..] {
            self.offsets.push(self.hits.len());
            if matcher.matches(sibling, part, scope)? {
                self.hits.push(sibling);
            }
            matcher.collect(
                &matcher.doc.node(sibling).children,
                part,
                scope,
                &mut self.hits,
            )?;
        }
        self.offsets.push(self.hits.len());
        if let Some(allowed) = allowed {
            // Compact the matches and their sibling offsets in the same pass.
            let mut read = 0;
            let mut write = 0;
            for offset in &mut self.offsets {
                while read < *offset {
                    let node = self.hits[read];
                    if allowed[node.index()] {
                        self.hits[write] = node;
                        write += 1;
                    }
                    read += 1;
                }
                *offset = write;
            }
            self.hits.truncate(write);
        }
        Ok(())
    }

    fn emit(
        &mut self,
        start: usize,
        preceding: u64,
        positions: Positions,
        keep: Occurrences,
        out: &mut Vec<NodeId>,
    ) {
        let Some((from, to, step)) = positions.segment(preceding, self.hits.len() - start) else {
            return;
        };
        let from = start + from;
        let mut to = start + to;
        if keep != Occurrences::All {
            let limit = match keep {
                Occurrences::First(n) => n,
                _ => 1,
            };
            let starts = self.emitted.entry(from % step).or_default();
            let full_suffix = to == self.hits.len();
            if starts.len() == limit {
                let mut end = starts.peek_mut().expect("positive limit");
                to = to.min(*end);
                if full_suffix && from < *end {
                    *end = from;
                }
            } else if full_suffix {
                // A negative nth-match can end inside one suffix. That
                // partial slice cannot cover the remainder when scanning
                // in reverse, so never add it to the coverage index.
                starts.push(from);
            }
        }
        if from < to {
            let hits = self.hits[from..to].iter().step_by(step);
            if keep == Occurrences::Last {
                out.extend(hits.rev());
            } else {
                out.extend(hits);
            }
        }
    }
}

pub(super) fn sibling_matches(
    matcher: &Matcher<'_>,
    anchors: &[NodeId],
    steps: &[SelectorPart],
    parents: &[Option<SiblingCtx>],
    scope: &NonOutputScope<'_>,
) -> Result<(Vec<NodeId>, usize), QueryError> {
    let part = &steps[0];
    // A relation after a positional filter must see only the selected hits.
    let first_position = part
        .pseudos
        .iter()
        .position(is_ordinal)
        .unwrap_or(part.pseudos.len());
    let mut allowed: Option<Vec<bool>> = None;
    for filter in part.pseudos[..first_position]
        .iter()
        .filter(|p| is_relation(p))
    {
        let mask = matcher.relation(filter, anchors, scope)?;
        if let Some(previous) = &mut allowed {
            for (ok, keep) in previous.iter_mut().zip(mask) {
                *ok &= keep;
            }
        } else {
            allowed = Some(mask);
        }
    }
    let consumed = part.pseudos[first_position..]
        .iter()
        .position(is_relation)
        .map_or(part.pseudos.len(), |i| first_position + i);
    let keep = Occurrences::needed(steps, consumed);
    let mut ranges = HashMap::<NodeId, SiblingMatches>::new();
    let contexts = anchors.iter().filter_map(|id| parents[id.index()]);
    for ctx in contexts.clone() {
        let start = ctx.index + 1;
        ranges
            .entry(ctx.parent)
            .and_modify(|m| m.first = m.first.min(start))
            .or_insert_with(|| SiblingMatches {
                first: start,
                ..Default::default()
            });
    }
    let mut total = 0;
    for ctx in contexts.clone() {
        let matches = ranges.get_mut(&ctx.parent).expect("indexed parent");
        if matches.offsets.is_empty() {
            matches.scan(
                matcher,
                &matcher.doc.node(ctx.parent).children,
                part,
                scope,
                allowed.as_deref(),
            )?;
        }
        let start = matches.offsets[ctx.index + 1 - matches.first];
        total += (matches.hits.len() - start) as u64;
    }
    let positions = Positions::select(total, &part.pseudos[..consumed]);
    let mut out = Vec::new();
    let reverse = keep == Occurrences::Last;
    let mut preceding = if reverse { total } else { 0 };
    let emit = |ctx: SiblingCtx| {
        let matches = ranges.get_mut(&ctx.parent).expect("indexed parent");
        let start = matches.offsets[ctx.index + 1 - matches.first];
        let len = (matches.hits.len() - start) as u64;
        if reverse {
            preceding -= len;
        }
        matches.emit(start, preceding, positions, keep, &mut out);
        if !reverse {
            preceding += len;
        }
    };
    if reverse {
        contexts.rev().for_each(emit);
        out.reverse();
    } else {
        contexts.for_each(emit);
    }
    Ok((out, consumed))
}
