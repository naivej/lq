//! Traversal state is constant across runs of nodes. Store one snapshot for
//! unchanged content and a small arena index per node. Text outside paragraphs
//! deliberately has no entry, which matters for :change(current).
use crate::ast::{Document, NodeId, NodeKind};
use crate::registry::is_inline_style_key;
use crate::text_utils::{
    TraversalState, advance_traversal_state, create_traversal_state, enter_traversal_state,
    is_change_marker_key,
};
use std::collections::HashMap;

#[derive(Default)]
pub(crate) struct TraversalIndex {
    slots: Vec<u32>,
    states: Vec<TraversalState>,
}

impl TraversalIndex {
    pub(crate) fn changes(doc: &Document) -> Self {
        Self::build(doc, |_| false)
    }

    pub(crate) fn styles(doc: &Document) -> Self {
        Self::build(doc, is_inline_style_key)
    }

    fn build(doc: &Document, include_property: fn(&str) -> bool) -> Self {
        let mut slots = vec![u32::MAX; doc.node_count()];
        let mut states = vec![create_traversal_state()];
        visit(doc, doc.root(), include_property, &mut |id, state| {
            let slot = if state == &states[0] {
                0
            } else {
                if states.last() != Some(state) {
                    states.push(state.clone());
                }
                (states.len() - 1) as u32
            };
            slots[id.index()] = slot;
        });
        Self { slots, states }
    }

    /// Mutations can add new nodes after indexing. They have no saved state.
    pub(crate) fn get(&self, id: &NodeId) -> Option<&TraversalState> {
        self.states.get(*self.slots.get(id.index())? as usize)
    }
}

/// Preserve the library's owned map, including arbitrary saved properties.
pub fn build_traversal_state_index(
    doc: &Document,
    root: NodeId,
) -> HashMap<NodeId, TraversalState> {
    let mut index = HashMap::new();
    visit(doc, root, |_| true, &mut |node, state| {
        index.insert(node, state.clone());
    });
    index
}

fn visit(
    doc: &Document,
    root: NodeId,
    include_property: fn(&str) -> bool,
    record: &mut impl FnMut(NodeId, &TraversalState),
) {
    fn walk(
        doc: &Document,
        parent: NodeId,
        inherited: &TraversalState,
        collect_text: bool,
        include_property: fn(&str) -> bool,
        record: &mut impl FnMut(NodeId, &TraversalState),
    ) {
        let mut state = enter_traversal_state(inherited);
        for &id in &doc.node(parent).children {
            let kind = &doc.node(id).kind;
            if collect_text || !matches!(kind, NodeKind::Text { .. }) {
                record(id, &state);
            }
            match kind {
                NodeKind::Block { tag, .. } => {
                    let in_layout = match tag.as_str() {
                        "layout" => true,
                        "inset" => false,
                        _ => collect_text,
                    };
                    walk(doc, id, &state, in_layout, include_property, record);
                }
                NodeKind::Property { key, value }
                    if is_change_marker_key(key) || include_property(key) =>
                {
                    advance_traversal_state(&mut state, key, value.as_deref());
                }
                _ => {}
            }
        }
    }
    walk(
        doc,
        root,
        &create_traversal_state(),
        false,
        include_property,
        record,
    );
}
