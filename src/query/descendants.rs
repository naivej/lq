//! A strict descendant chain can be matched in one traversal when its
//! ancestors have no positional filters. Repeated paths matter to :nth-match,
//! so leave those and sibling ranges to the general path expansion.
use super::{Combinator, Matcher, NodeId, NonOutputScope, Part, Positions, PseudoName, is_ordinal};

impl Matcher<'_> {
    pub(super) fn descendants(
        &self,
        parts: &[Part<'_>],
        scope: &NonOutputScope<'_>,
    ) -> Option<Vec<NodeId>> {
        let (target, ancestors) = parts.split_last()?;
        // In an editable arena several parents can share a child. The
        // expansion handles these aliases and deduplicates the final IDs.
        self.doc.source_features()?;
        if ancestors.is_empty()
            || parts.iter().any(|p| {
                !p.relations.is_empty() || p.syntax.combinator == Some(Combinator::Sibling)
            })
            || ancestors
                .iter()
                .any(|p| p.syntax.pseudos.iter().any(is_ordinal))
        {
            return None;
        }
        let levels = self.doc.source_depth + 1;
        if parts.len() > levels {
            return Some(vec![]);
        }
        let filters = &target.syntax.pseudos;
        let rank = filters.iter().find(|p| is_ordinal(p)).map(|p| p.name);
        if rank == Some(PseudoName::NthMatch) {
            return None;
        }
        if rank.is_some() && Positions::select(1, filters).ok()?.count == 0 {
            return Some(vec![]);
        }

        let root = self.doc.root();
        if rank == Some(PseudoName::Last) {
            let mut slots = vec![None; levels * parts.len()];
            self.last_descendant(root, parts, scope, &mut slots);
            return Some(slots[0].into_iter().collect());
        }
        let mut results = Vec::new();
        self.collect(root, parts, scope, rank.is_some(), &mut results);
        Some(results)
    }

    /// The earliest matching ancestor already covers every path through
    /// a later one in its subtree. Advancing at the first opportunity visits
    /// each terminal once, in the order of its first occurrence.
    pub(super) fn collect(
        &self,
        parent: NodeId,
        parts: &[Part<'_>],
        scope: &NonOutputScope<'_>,
        first: bool,
        results: &mut Vec<NodeId>,
    ) {
        let part = &parts[0];
        for &node in self.doc.children(parent) {
            let branch = super::is_block(self.doc, node);
            let mut next = parts;
            if (parts.len() == 1 || branch)
                && self.eligible(node, part)
                && self.matches(node, part, scope)
            {
                if parts.len() == 1 {
                    results.push(node);
                } else {
                    next = &parts[1..];
                }
            }
            if first && !results.is_empty() {
                return;
            }
            if branch {
                self.collect(node, next, scope, first, results);
                if first && !results.is_empty() {
                    return;
                }
            }
        }
    }

    /// :last chooses the latest successful ancestor at each step. A nested
    /// anchor can thus win over later text from its enclosing paragraph.
    /// Keep the last terminal for each suffix below this parent. Reverse
    /// postorder examines the more recent anchors first. Slots are reused
    /// across siblings and a suffix can advance only at a strict ancestor.
    fn last_descendant(
        &self,
        parent: NodeId,
        parts: &[Part<'_>],
        scope: &NonOutputScope<'_>,
        slots: &mut [Option<NodeId>],
    ) {
        let (best, deeper) = slots.split_at_mut(parts.len());
        best.fill(None);
        let end = parts.len() - 1;
        for &node in self.doc.children(parent).iter().rev() {
            if !self.doc.children(node).is_empty() {
                self.last_descendant(node, parts, scope, deeper);
                for i in 0..end {
                    if best[i].is_none() {
                        best[i] = deeper[i].or_else(|| {
                            deeper[i + 1].filter(|_| self.matches(node, &parts[i], scope))
                        });
                    }
                }
                if best[0].is_some() {
                    return;
                }
                best[end] = best[end].or(deeper[end]);
            }
            if best[end].is_none()
                && self.eligible(node, &parts[end])
                && self.matches(node, &parts[end], scope)
            {
                best[end] = Some(node);
            }
        }
    }
}
