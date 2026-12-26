//! A paragraph rewrite is planned against the immutable input. It can reuse
//! original source lines, even when an edit later coalesces two insertions.
//! Only the final plan may allocate nodes in the document's arena.

use super::{RegionState, is_layout, js_int_gt, paragraph_break_change, same_region};
use crate::ast::{Document, NodeId, NodeKind};

enum Piece {
    Saved(NodeId),
    Text(String),
    Marker(RegionState),
}

pub(super) struct Plan {
    pieces: Vec<Piece>,
    prose: bool,
}

impl Plan {
    pub(super) fn apply(self, doc: &mut Document) -> Vec<NodeId> {
        self.pieces
            .into_iter()
            .map(|piece| match piece {
                Piece::Saved(node) => node,
                Piece::Text(text) if self.prose && text == "\\" => {
                    crate::ast::alloc_prop(doc, "backslash", None)
                }
                Piece::Text(text) => doc.alloc(NodeKind::Text { text }),
                Piece::Marker(region) => region.marker(doc),
            })
            .collect()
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
                pieces: Vec::new(),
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
        if let Some(id) = self.pending.take()
            && self.doc.node(id).kind == region.marker_kind()
        {
            return Piece::Saved(id);
        }
        Piece::Marker(region.clone())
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
            self.plan.pieces[self.opener] = self.marker(region);
        } else {
            self.opener = self.plan.pieces.len();
            let marker = self.marker(region);
            self.plan.pieces.push(marker);
        }
        self.current.clone_from(region);
    }

    pub(super) fn property(&mut self, node: NodeId) {
        self.plan.pieces.push(Piece::Saved(node));
    }

    pub(super) fn cancel_style(&mut self, key: &str) -> bool {
        if let Some(Piece::Saved(id)) = self.plan.pieces.last()
            && matches!(&self.doc.node(*id).kind, NodeKind::Property {key: prev, ..} if prev == key)
        {
            self.plan.pieces.pop();
            return true;
        }
        false
    }

    pub(super) fn keep(&mut self, node: NodeId, region: &RegionState) {
        if !matches!(&self.doc.node(node).kind, NodeKind::Text { text } if text.is_empty()) {
            self.begin(region);
        }
        self.plan.pieces.push(Piece::Saved(node));
    }

    pub(super) fn slice(
        &mut self,
        node: NodeId,
        range: std::ops::Range<usize>,
        region: &RegionState,
    ) {
        let value = self.doc.node(node).kind.prose_text().expect("a prose run");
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
        self.plan.pieces.push(Piece::Text(text));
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
            self.plan.pieces.push(marker);
        }
        self.plan
    }
}
