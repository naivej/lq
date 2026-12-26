//! A paragraph rewrite is planned against the immutable input. It can reuse
//! original source lines, even when an edit later coalesces two insertions.
//! Only the final plan may allocate nodes in the document's arena.

use super::{RegionState, is_layout, js_int_gt, paragraph_break_change, same_region};
use crate::ast::{Document, NodeId, NodeKind, Syntax};

enum Piece {
    Saved(NodeId),
    Text(String),
    Marker(RegionState),
}

// Retained lines are cheap even in a long wrapped paragraph. Defer
// allocating new nodes until all edits and marker merges have settled.
pub(super) struct Plan {
    retained: Vec<NodeId>,
    insertions: Vec<(usize, Piece)>,
    prose: bool,
}

impl Plan {
    fn insert(&mut self, piece: Piece) {
        self.insertions.push((self.retained.len(), piece));
    }

    pub(super) fn apply(self, doc: &mut Document) -> Vec<NodeId> {
        if self.insertions.is_empty() {
            return self.retained;
        }
        let mut result = Vec::with_capacity(self.retained.len() + self.insertions.len());
        let mut start = 0;
        for (at, piece) in self.insertions {
            result.extend_from_slice(&self.retained[start..at]);
            start = at;
            result.push(match piece {
                Piece::Saved(node) => node,
                Piece::Text(text) if self.prose && text == "\\" => {
                    crate::ast::alloc_prop(doc, "backslash", None)
                }
                Piece::Text(text) => doc.alloc(NodeKind::Text { text }),
                Piece::Marker(region) => region.marker(doc),
            });
        }
        result.extend_from_slice(&self.retained[start..]);
        result
    }
}

pub(super) struct Writer<'a> {
    doc: &'a Document,
    plan: Plan,
    current: RegionState,
    opener: usize,
    pending: Option<NodeId>,
}

impl<'a> Writer<'a> {
    pub(super) fn new(doc: &'a Document, parent: NodeId) -> Self {
        Self {
            doc,
            plan: Plan {
                retained: Vec::new(),
                insertions: Vec::new(),
                prose: is_layout(doc, parent),
            },
            current: RegionState::Current,
            opener: 0,
            pending: None,
        }
    }

    // Change markers take effect at the next content node. A formatting
    // directive, empty line or removed run can intervene.
    pub(super) fn observe(&mut self, marker: NodeId) {
        self.pending = Some(marker);
    }

    fn marker(&mut self, region: &RegionState) -> Piece {
        region
            .saved_marker(self.doc, self.pending.take())
            .map_or_else(|| Piece::Marker(region.clone()), Piece::Saved)
    }

    fn begin(&mut self, region: &RegionState) {
        if self.current == *region {
            return;
        }
        if let (
            RegionState::Inserted {
                author: previous,
                ts: old_ts,
            },
            RegionState::Inserted { author, ts },
        ) = (&self.current, region)
            && previous == author
        {
            if !js_int_gt(ts, old_ts) {
                return;
            }
            self.plan.insertions[self.opener].1 = self.marker(region);
        } else {
            self.opener = self.plan.insertions.len();
            let marker = self.marker(region);
            self.plan.insert(marker);
        }
        self.current.clone_from(region);
    }

    pub(super) fn property(&mut self, node: NodeId) {
        self.plan.retained.push(node);
    }

    pub(super) fn cancel_style(&mut self, key: &str) -> bool {
        if self
            .plan
            .insertions
            .last()
            .is_none_or(|(at, _)| *at < self.plan.retained.len())
            && let Some(&id) = self.plan.retained.last()
            && matches!(self.doc.kind(id), Syntax::Property {key: prev, ..} if prev == key)
        {
            self.plan.retained.pop();
            return true;
        }
        false
    }

    pub(super) fn keep(&mut self, node: NodeId, region: &RegionState) {
        if !matches!(self.doc.kind(node), Syntax::Text(text) if text.is_empty()) {
            self.begin(region);
        }
        self.plan.retained.push(node);
    }

    pub(super) fn slice(
        &mut self,
        node: NodeId,
        range: std::ops::Range<usize>,
        region: &RegionState,
    ) {
        let value = self.doc.kind(node).prose_text().expect("a prose run");
        if range.len() == value.len() {
            self.keep(node, region);
        } else if !range.is_empty() {
            self.text(value[range].to_owned(), region);
        }
    }

    pub(super) fn text(&mut self, text: String, region: &RegionState) {
        if !text.is_empty() {
            self.begin(region);
        }
        self.plan.insert(Piece::Text(text));
    }

    pub(super) fn replacement(&mut self, text: &str, region: &RegionState) {
        if self.plan.prose && text.contains('\\') {
            for part in crate::inline_inset::literal_parts(text) {
                self.text(part.to_owned(), region);
            }
        } else {
            self.text(text.to_owned(), region);
        }
    }

    pub(super) fn finish(mut self, parent: NodeId) -> Plan {
        let end = paragraph_break_change(self.doc, parent).unwrap_or(RegionState::Current);
        if !same_region(&self.current, &end) {
            let marker = self.marker(&end);
            self.plan.insert(marker);
        }
        self.plan
    }
}
