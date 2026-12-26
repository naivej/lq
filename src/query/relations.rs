//! A node's eligibility for :adjacent and :until is independent of how many
//! sibling ranges reach it. Determine it once in saved order, before counting.
use super::{
    Matcher, NodeId, NodeKind, NonOutputScope, PseudoClass, PseudoName, QueryError,
    inner_non_output_scope, parse_selector_part,
};
use crate::ast::Document;

pub(super) fn is_relation(filter: &PseudoClass) -> bool {
    matches!(filter.name, PseudoName::Until | PseudoName::Adjacent)
}

pub(super) fn is_ordinal(filter: &PseudoClass) -> bool {
    matches!(
        filter.name,
        PseudoName::First | PseudoName::Last | PseudoName::NthMatch
    )
}

impl Matcher<'_> {
    pub(super) fn relation(
        &self,
        filter: &PseudoClass,
        anchors: &[NodeId],
        scope: &NonOutputScope<'_>,
    ) -> Result<Vec<bool>, QueryError> {
        let inner = parse_selector_part(filter.arg_raw.as_deref().unwrap_or(""), true)?;
        let scope = inner_non_output_scope(scope, &inner);
        let matches = |node| self.matches(node, &inner, &scope);
        let mut allowed = vec![false; self.doc.node_count()];
        if filter.name == PseudoName::Adjacent {
            adjacent(self.doc, self.doc.root(), &matches, &mut allowed)?;
        } else {
            let mut starts = vec![false; self.doc.node_count()];
            for &anchor in anchors {
                starts[anchor.index()] = true;
            }
            until(
                self.doc,
                self.doc.root(),
                &matches,
                &starts,
                &mut allowed,
                Range::Outside,
            )?;
        }
        Ok(allowed)
    }
}

fn adjacent(
    doc: &Document,
    parent: NodeId,
    matches: &impl Fn(NodeId) -> Result<bool, QueryError>,
    allowed: &mut [bool],
) -> Result<(), QueryError> {
    let mut previous = false;
    for &node in &doc.node(parent).children {
        allowed[node.index()] = previous;
        if matches!(doc.node(node).kind, NodeKind::Block { .. }) {
            previous = matches(node)?;
            adjacent(doc, node, matches, allowed)?;
        }
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Range {
    Outside,
    Open,
    Closed,
}

/// An anchor starts a range *after* its subtree, only at its own sibling
/// level. A boundary inside a child closes the outer range, even when another
/// anchor inside that child starts a new, local range before returning.
fn until(
    doc: &Document,
    parent: NodeId,
    matches: &impl Fn(NodeId) -> Result<bool, QueryError>,
    starts: &[bool],
    allowed: &mut [bool],
    mut state: Range,
) -> Result<bool, QueryError> {
    let mut hit = false;
    for &node in &doc.node(parent).children {
        if state == Range::Open && matches(node)? {
            state = Range::Closed;
            hit = true;
        }
        allowed[node.index()] = state != Range::Closed;
        if !doc.node(node).children.is_empty()
            && until(doc, node, matches, starts, allowed, state)?
            && state == Range::Open
        {
            state = Range::Closed;
            hit = true;
        }
        if starts[node.index()] {
            state = Range::Open;
        }
    }
    Ok(hit)
}
