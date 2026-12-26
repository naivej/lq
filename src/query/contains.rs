//! Each :contains() belongs to a single selector arm and visibility scope.
//! Cache only blocks reached by that test in this query. Enclosing blocks,
//! exclusions and ranges can ask about the same subtree many times.
use super::{Matcher, NodeId, NodeKind, NonOutputScope, TextRegion};
use crate::text_utils::advance_region;
use std::borrow::Cow;
use std::cell::{Cell, OnceCell};

pub(super) struct Contains {
    needle: String,
    accepted: Projection,
    original: Projection,
}

impl Contains {
    pub fn new(needle: String) -> Self {
        Self {
            needle,
            accepted: Projection::new(TextRegion::Deleted),
            original: Projection::new(TextRegion::Inserted),
        }
    }

    pub(super) fn into_needle(self) -> String {
        self.needle
    }

    pub fn matches(
        &self,
        matcher: &Matcher<'_>,
        scope: &NonOutputScope<'_>,
        node: NodeId,
        inherited: TextRegion,
    ) -> bool {
        [&self.accepted, &self.original]
            .iter()
            .any(|projection| projection.search(matcher, scope, &self.needle, node, inherited))
    }
}

/// A change on an inset can exclude its entire subtree from one revision.
/// Keep independent answers so a phrase never crosses revisions.
struct Projection {
    excluded: TextRegion,
    found: OnceCell<Vec<Cell<Option<bool>>>>,
}

impl Projection {
    fn new(excluded: TextRegion) -> Self {
        Self {
            excluded,
            found: OnceCell::new(),
        }
    }

    fn search(
        &self,
        matcher: &Matcher<'_>,
        scope: &NonOutputScope<'_>,
        needle: &str,
        node: NodeId,
        inherited: TextRegion,
    ) -> bool {
        if inherited == self.excluded {
            return false;
        }
        let doc = matcher.doc;
        let found = self
            .found
            .get_or_init(|| vec![Cell::new(None); doc.node_count()]);
        let answer = &found[node.index()];
        if let Some(hit) = answer.get() {
            return hit;
        }

        // A single physical line needs no buffer. Font switches and
        // revision markers may split prose, while blocks break the span.
        let mut span = Cow::Borrowed("");
        let mut region = inherited;
        for &child in &doc.node(node).children {
            match &doc.node(child).kind {
                kind if let Some(text) = kind.prose_text()
                    && region != self.excluded =>
                {
                    if span.is_empty() {
                        span = Cow::Borrowed(text);
                    } else {
                        span.to_mut().push_str(text);
                    }
                }
                NodeKind::Property { key, .. } => region = advance_region(region, inherited, key),
                NodeKind::Block { .. } => {
                    if span.contains(needle)
                        || (scope.permits(doc, matcher.visibility, child)
                            && self.search(matcher, scope, needle, child, region))
                    {
                        answer.set(Some(true));
                        return true;
                    }
                    span = Cow::Borrowed("");
                }
                _ => {}
            }
        }
        let hit = span.contains(needle);
        answer.set(Some(hit));
        hit
    }
}
