//! Preserve multiplicity until the final position filter. For example,
//! A ~ B ~ C visits every C after each B after each A. A later :nth-match
//! counts the same C once for every path to it. Represent the ordered
//! concatenations as a DAG, sharing each subtree and sibling suffix.
//! Stored branches always refer backwards, so substitution is one pass.
//! Only the CST walk recurses. A document may have many thousands of peers.
use super::{
    Combinator, Matcher, NodeId, NonOutputScope, Part, Positions, PseudoClass, PseudoName,
    QueryError, is_ordinal, is_relation,
};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Hits {
    #[default]
    Empty,
    One(NodeId),
    Both(usize),
}

impl Hits {
    fn len(self, lengths: &[u128]) -> u128 {
        match self {
            Self::Empty => 0,
            Self::One(_) => 1,
            Self::Both(i) => lengths[i],
        }
    }
}

#[derive(Default)]
struct Paths {
    root: Hits,
    pairs: Vec<(Hits, Hits)>,
}

impl Paths {
    fn join(&mut self, left: Hits, right: Hits) -> Hits {
        match (left, right) {
            (Hits::Empty, hits) | (hits, Hits::Empty) => hits,
            _ => {
                let index = self.pairs.len();
                self.pairs.push((left, right));
                Hits::Both(index)
            }
        }
    }

    /// Substitute once per branch, even if many previous paths reach it.
    fn replace(self, mut into: Self, leaf: impl Fn(NodeId) -> Hits) -> Self {
        let remap = |hits, mapped: &[Hits]| match hits {
            Hits::Empty => Hits::Empty,
            Hits::One(node) => leaf(node),
            Hits::Both(i) => mapped[i],
        };
        let mut mapped = Vec::with_capacity(self.pairs.len());
        for (left, right) in self.pairs {
            mapped.push(into.join(remap(left, &mapped), remap(right, &mapped)));
        }
        into.root = remap(self.root, &mapped);
        into
    }

    fn nodes(&self, size: usize) -> Vec<NodeId> {
        let mut seen = vec![false; size];
        let mut visited = vec![false; self.pairs.len()];
        let mut out = Vec::new();
        let mut stack = vec![self.root];
        while let Some(hits) = stack.pop() {
            match hits {
                Hits::One(node) if !seen[node.index()] => {
                    seen[node.index()] = true;
                    out.push(node);
                }
                Hits::Both(i) if !visited[i] => {
                    visited[i] = true;
                    let (left, right) = self.pairs[i];
                    stack.extend([right, left]);
                }
                _ => {}
            }
        }
        out
    }

    fn select(
        &mut self,
        filters: &[PseudoClass],
        final_size: Option<usize>,
    ) -> Result<Option<Vec<NodeId>>, QueryError> {
        let Some(first) = filters.iter().find(|p| is_ordinal(p)) else {
            return Ok(None);
        };
        if self.root == Hits::Empty {
            return Ok(None);
        }
        if matches!(first.name, PseudoName::First | PseudoName::Last) {
            while let Hits::Both(i) = self.root {
                let (left, right) = self.pairs[i];
                self.root = if first.name == PseudoName::First {
                    left
                } else {
                    right
                };
            }
            if Positions::select(1, filters)?.count == 0 {
                self.root = Hits::Empty;
            }
            self.pairs.clear();
            return Ok(None);
        }

        let mut lengths = Vec::with_capacity(self.pairs.len());
        for &(left, right) in &self.pairs {
            lengths.push(left.len(&lengths).saturating_add(right.len(&lengths)));
        }
        let total = self.root.len(&lengths);
        let positions = Positions::select(total, filters)?;
        if positions.count == total {
            return Ok(None);
        }
        if positions.count == 0 {
            *self = Self::default();
            return Ok(None);
        }

        if positions.count == 1 {
            let mut skip = positions.first;
            while let Hits::Both(i) = self.root {
                let (left, right) = self.pairs[i];
                let mid = left.len(&lengths);
                if skip < mid {
                    self.root = left;
                } else {
                    skip -= mid;
                    self.root = right;
                }
            }
            self.pairs.clear();
            return Ok(None);
        }
        if let Some(size) = final_size {
            return Ok(Some(self.selected_nodes(size, &lengths, positions)));
        }
        self.retain_positions(&lengths, positions);
        Ok(None)
    }

    /// Subsequent positions may still distinguish two visits to the same
    /// node. Keep the selected paths in a new set of shared branches.
    fn retain_positions(&mut self, lengths: &[u128], positions: Positions) {
        // Visit only intersecting branches. A stride such as 'odd' selects
        // at most two full slices of any shared suffix, one for each phase.
        enum Task {
            Take(Hits, Positions),
            Join(usize, Positions),
        }
        let mut memo = HashMap::new();
        let mut stack = vec![Task::Take(self.root, positions)];
        let mut result = Vec::new();
        while let Some(task) = stack.pop() {
            match task {
                Task::Take(Hits::Both(i), pos) if pos.count != lengths[i] => {
                    if let Some(&hits) = memo.get(&(i, pos)) {
                        result.push(hits);
                        continue;
                    }
                    let (left, right) = self.pairs[i];
                    let mid = left.len(lengths);
                    let before = pos.within(0, mid);
                    let after = pos.within(mid, lengths[i] - mid);
                    if before.is_some() && after.is_some() {
                        stack.push(Task::Join(i, pos));
                    }
                    if let Some(local) = after {
                        stack.push(Task::Take(right, local));
                    }
                    if let Some(local) = before {
                        stack.push(Task::Take(left, local));
                    }
                }
                Task::Take(hits, _) => result.push(hits),
                Task::Join(i, pos) => {
                    let right = result.pop().unwrap();
                    let left = result.pop().unwrap();
                    let both = self.join(left, right);
                    memo.insert((i, pos), both);
                    result.push(both);
                }
            }
        }
        self.root = result.pop().unwrap();
    }

    /// After the final filter, only the first visit to each node matters.
    /// A contiguous run in first-visit order can be sampled by indexing
    /// directly. Skip even noncontiguous branches once their entire span
    /// has been emitted, irrespective of the next visit's stride phase.
    fn selected_nodes(&self, size: usize, lengths: &[u128], positions: Positions) -> Vec<NodeId> {
        #[derive(Clone, Copy)]
        struct Span {
            start: usize,
            end: usize,
            linear: bool,
        }
        let nodes = self.nodes(size);
        let mut rank = vec![0; size];
        for (i, node) in nodes.iter().enumerate() {
            rank[node.index()] = i;
        }
        let span = |hits, spans: &[Span]| match hits {
            Hits::Empty => unreachable!("empty branches are never joined"),
            Hits::One(node) => {
                let start = rank[node.index()];
                Span {
                    start,
                    end: start + 1,
                    linear: true,
                }
            }
            Hits::Both(i) => spans[i],
        };
        let mut spans = Vec::with_capacity(self.pairs.len());
        for &(left, right) in &self.pairs {
            let left = span(left, &spans);
            let right = span(right, &spans);
            spans.push(Span {
                start: left.start.min(right.start),
                end: left.end.max(right.end),
                linear: left.linear && right.linear && left.end == right.start,
            });
        }

        // Removing an index links it to the next index not yet emitted.
        // Compress the path on lookup to skip a completed suffix at once.
        fn next(links: &mut [usize], mut i: usize) -> usize {
            while links[i] != i {
                links[i] = links[links[i]];
                i = links[i];
            }
            i
        }
        let mut unseen = (0..=nodes.len()).collect::<Vec<_>>();
        let mut out = Vec::new();
        let mut visited = HashSet::new();
        let mut stack = vec![(self.root, positions)];
        while let Some((hits, pos)) = stack.pop() {
            let range = span(hits, &spans);
            if next(&mut unseen, range.start) >= range.end {
                continue;
            }
            if range.linear {
                for i in pos.indices(range.start..range.end) {
                    if unseen[i] == i {
                        out.push(nodes[i]);
                        unseen[i] = next(&mut unseen, i + 1);
                    }
                }
                continue;
            }
            let Hits::Both(i) = hits else { unreachable!() };
            // Bound the optional memo by stored branches, even for an
            // exceptionally large number of different stride phases.
            if visited.contains(&(i, pos)) {
                continue;
            }
            if visited.len() < self.pairs.len() * 2 {
                visited.insert((i, pos));
            }
            let (left, right) = self.pairs[i];
            let mid = left.len(lengths);
            if let Some(local) = pos.within(mid, lengths[i] - mid) {
                stack.push((right, local));
            }
            if let Some(local) = pos.within(0, mid) {
                stack.push((left, local));
            }
        }
        out
    }
}

struct Expansion<'a, 'doc> {
    matcher: &'a Matcher<'doc>,
    scope: &'a NonOutputScope<'a>,
    part: &'a Part<'a>,
    anchors: Vec<bool>,
    replacements: Vec<Hits>,
    paths: Paths,
}

impl Expansion<'_, '_> {
    /// For each anchor, remember either the whole sequence of its
    /// descendants or the suffix *after* its subtree. The suffix is
    /// shared by all earlier anchors under the same parent.
    fn walk(&mut self, parent: NodeId, inherited: bool) -> Hits {
        let children = &self.matcher.doc.node(parent).children;
        let sibling = self.part.syntax.combinator == Some(Combinator::Sibling);
        let descendants = inherited || !sibling && self.anchors[parent.index()];
        let first = if sibling {
            children.iter().position(|id| self.anchors[id.index()])
        } else {
            None
        };
        let mut subtree = Hits::Empty;
        let mut suffix = Hits::Empty;
        for (i, &node) in children.iter().enumerate().rev() {
            let direct = first.is_some_and(|start| i > start);
            let inner = self.walk(node, descendants || direct);
            if self.anchors[node.index()] {
                self.replacements[node.index()] = if sibling { suffix } else { inner };
            }
            if !descendants && !direct {
                continue;
            }
            // Raw text outside layouts is eligible as a direct sibling
            // but has no change or formatting state as a descendant.
            let eligible = self.matcher.eligible(node, self.part);
            let matched = (direct || eligible) && self.matcher.matches(node, self.part, self.scope);
            if descendants {
                subtree = self.paths.join(inner, subtree);
                if eligible && matched {
                    subtree = self.paths.join(Hits::One(node), subtree);
                }
            }
            if direct {
                suffix = self.paths.join(inner, suffix);
                if matched {
                    suffix = self.paths.join(Hits::One(node), suffix);
                }
            }
        }
        subtree
    }
}

pub(super) fn select(
    matcher: &Matcher<'_>,
    group: &[Part<'_>],
    scope: &NonOutputScope<'_>,
) -> Result<Vec<NodeId>, QueryError> {
    let doc = matcher.doc;
    let mut paths = Paths {
        root: Hits::One(doc.root()),
        ..Default::default()
    };
    let mut sibling_anchors = Vec::new();
    for (index, part) in group.iter().enumerate() {
        let nodes = paths.nodes(doc.node_count());
        if nodes.is_empty() {
            break;
        }
        let mut expansion = Expansion {
            matcher,
            part,
            scope,
            anchors: vec![false; doc.node_count()],
            replacements: vec![Hits::Empty; doc.node_count()],
            paths: Paths::default(),
        };
        for node in &nodes {
            expansion.anchors[node.index()] = true;
        }
        if part.syntax.combinator == Some(Combinator::Sibling) {
            sibling_anchors = nodes;
        }
        expansion.replacements[doc.root().index()] = expansion.walk(doc.root(), false);
        paths = paths.replace(expansion.paths, |node| expansion.replacements[node.index()]);

        let mut relations = part.relations.iter();
        let mut remaining = &part.syntax.pseudos[..];
        while let Some((filter, rest)) = remaining.split_first() {
            if is_relation(filter) {
                let inner = relations
                    .next()
                    .expect("compiled each relation in source order");
                let allowed = matcher.relation(filter, inner, &sibling_anchors, scope);
                paths = paths.replace(Paths::default(), |node| {
                    if allowed[node.index()] {
                        Hits::One(node)
                    } else {
                        Hits::Empty
                    }
                });
                remaining = rest;
            } else {
                let end = rest
                    .iter()
                    .position(is_relation)
                    .map_or(remaining.len(), |i| i + 1);
                let terminal = index + 1 == group.len() && end == remaining.len();
                if let Some(selected) =
                    paths.select(&remaining[..end], terminal.then_some(doc.node_count()))?
                {
                    return Ok(selected);
                }
                remaining = &remaining[end..];
            }
        }
    }
    Ok(paths.nodes(doc.node_count()))
}
