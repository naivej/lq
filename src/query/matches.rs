//! Membership sets for streaming queries and subtree scopes.
use super::{
    Document, NodeId, NonOutputIndex, NonOutputScope, QueryError, group_non_output_scope,
    parse_selector, query_groups,
};

/// Queries number candidates by opening event or by syntax node ID.
/// Each set uses just one of these domains throughout its lifetime.
#[derive(Default)]
pub(crate) struct Matches {
    words: Vec<u64>,
}

impl Matches {
    pub(super) fn insert(&mut self, position: usize) -> bool {
        let word = position / 64;
        if word >= self.words.len() {
            self.words.resize(word + 1, 0);
        }
        let bit = 1 << (position % 64);
        let new = self.words[word] & bit == 0;
        self.words[word] |= bit;
        new
    }

    pub(super) fn is_empty(&self) -> bool {
        self.words.is_empty()
    }

    /// Retain and claim only the positions not already claimed by a prior arm.
    pub(super) fn take_new(&mut self, seen: &mut Self) -> bool {
        if seen.words.len() < self.words.len() {
            seen.words.resize(self.words.len(), 0);
        }
        let mut any = false;
        for (bits, old) in self.words.iter_mut().zip(&mut seen.words) {
            *bits &= !*old;
            *old |= *bits;
            any |= *bits != 0;
        }
        any
    }

    fn extend(&mut self, other: Self) {
        if self.words.len() < other.words.len() {
            self.words.resize(other.words.len(), 0);
        }
        for (word, extra) in self.words.iter_mut().zip(other.words) {
            *word |= extra;
        }
    }

    pub(super) fn contains(&self, position: usize) -> bool {
        self.words
            .get(position / 64)
            .is_some_and(|bits| bits & (1 << (position % 64)) != 0)
    }

    pub(super) fn count(&self) -> usize {
        self.words.iter().map(|w| w.count_ones() as usize).sum()
    }

    pub(super) fn positions(&self) -> impl Iterator<Item = usize> {
        self.positions_in(0..usize::MAX)
    }

    pub(super) fn positions_in(
        &self,
        range: std::ops::Range<usize>,
    ) -> impl Iterator<Item = usize> {
        self.words
            .iter()
            .copied()
            .enumerate()
            .take(range.end.div_ceil(64))
            .skip(range.start / 64)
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
            .filter(move |index| range.contains(index))
    }
}

pub(crate) struct ScopedNodes(Matches);

impl ScopedNodes {
    pub(crate) fn contains(&self, node: NodeId) -> bool {
        self.0.contains(node.index())
    }
}

/// A previous arm can have included the same parent while excluding
/// different children. Prune revisits only within one arm.
pub(crate) fn scoped_nodes(
    doc: &Document,
    selector: &str,
    visibility: &NonOutputIndex,
) -> Result<ScopedNodes, QueryError> {
    fn collect(
        doc: &Document,
        node: NodeId,
        visibility: &NonOutputIndex,
        scope: &NonOutputScope<'_>,
        visited: &mut Matches,
    ) {
        if scope.permits(doc, visibility, node) && visited.insert(node.index()) {
            for &child in doc.children(node) {
                collect(doc, child, visibility, scope, visited);
            }
        }
    }

    let groups = parse_selector(selector)?;
    let roots = query_groups(doc, &groups, visibility)?;
    let mut selected = Matches::default();
    for (group, roots) in groups.iter().zip(roots) {
        let scope = group_non_output_scope(group);
        let mut visited = Matches::default();
        for root in roots {
            collect(doc, root, visibility, &scope, &mut visited);
        }
        selected.extend(visited);
    }
    Ok(ScopedNodes(selected))
}
