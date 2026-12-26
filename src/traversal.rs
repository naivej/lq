//! Traversal state is constant across runs of nodes. Store one snapshot for
//! unchanged content and a small arena index per node. Text outside paragraphs
//! deliberately has no entry, which matters for :change(current).
use crate::ast::{Document, NodeId, NodeKind};
#[cfg(test)]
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
        Self::build(doc, &|_| false, true)
    }

    pub(crate) fn filtered(doc: &Document, properties: &[String], attribution: bool) -> Self {
        Self::build(
            doc,
            &|key| properties.iter().any(|wanted| wanted == key),
            attribution,
        )
    }

    #[cfg(test)]
    fn styles(doc: &Document) -> Self {
        Self::build(doc, &is_inline_style_key, true)
    }

    // A reader tests current/inserted/deleted only. Different authors and
    // timestamps must remain distinct when rewriting a tracked paragraph.
    pub(crate) fn regions(doc: &Document) -> Self {
        Self::build(doc, &|_| false, false)
    }

    fn build(doc: &Document, include_property: &dyn Fn(&str) -> bool, attribution: bool) -> Self {
        let mut table = StateTable {
            index: Self {
                slots: vec![u32::MAX; doc.node_count()],
                states: vec![create_traversal_state()],
            },
            include_property,
            attribution,
            seen: HashMap::new(),
        };
        visit(doc, doc.root(), Cursor::default(), false, &mut table);
        table.index
    }

    /// Mutations can add new nodes after indexing. They have no saved state.
    pub(crate) fn get(&self, id: &NodeId) -> Option<&TraversalState> {
        self.states.get(*self.slots.get(id.index())? as usize)
    }
}

type Setting<'a> = (&'a str, Option<&'a str>);

/// Borrow the last assignment of each key. Unlike an owned snapshot, this
/// representation needs no author parsing or string copies at each marker.
#[derive(Clone, Default, Hash, PartialEq, Eq)]
struct StateKey<'a> {
    outer: Option<Setting<'a>>,
    current: Option<Setting<'a>>,
    styles: Vec<Setting<'a>>,
}

impl StateKey<'_> {
    fn expand(&self) -> TraversalState {
        let mut state = create_traversal_state();
        if let Some((key, value)) = self.outer {
            advance_traversal_state(&mut state, key, value);
            state = enter_traversal_state(&state);
        }
        for (key, value) in self.current.iter().chain(&self.styles) {
            advance_traversal_state(&mut state, key, *value);
        }
        state
    }
}

#[derive(Default)]
struct Cursor<'a> {
    key: StateKey<'a>,
    // Every node up to the next marker shares the same slot.
    slot: Option<u32>,
}

struct StateTable<'a> {
    index: TraversalIndex,
    include_property: &'a dyn Fn(&str) -> bool,
    attribution: bool,
    seen: HashMap<StateKey<'a>, u32>,
}

impl<'a> StateTable<'a> {
    fn slot(&mut self, key: &StateKey<'a>) -> u32 {
        if key.current.is_none() && key.outer.is_none() && key.styles.is_empty() {
            return 0;
        }
        if let Some(&slot) = self.seen.get(key) {
            return slot;
        }
        let slot = self.index.states.len() as u32;
        self.index.states.push(key.expand());
        self.seen.insert(key.clone(), slot);
        slot
    }
}

/// The node eligibility and block boundaries are shared with the public
/// snapshot API. Only the way the current state is stored differs.
trait Recorder<'a> {
    type State;
    fn record(&mut self, id: NodeId, state: &mut Self::State);
    fn enter(state: &Self::State) -> Self::State;
    fn advance(&self, state: &mut Self::State, key: &'a str, value: Option<&'a str>);
}

impl<'a> Recorder<'a> for StateTable<'a> {
    type State = Cursor<'a>;

    fn record(&mut self, id: NodeId, state: &mut Cursor<'a>) {
        let slot = *state.slot.get_or_insert_with(|| self.slot(&state.key));
        self.index.slots[id.index()] = slot;
    }

    fn enter(state: &Cursor<'a>) -> Cursor<'a> {
        let mut key = state.key.clone();
        let mut slot = state.slot;
        if let Some(current) = key.current.take() {
            key.outer = Some(current);
            slot = None;
        }
        Cursor { key, slot }
    }

    fn advance(&self, state: &mut Cursor<'a>, key: &'a str, value: Option<&'a str>) {
        if is_change_marker_key(key) {
            let value = if self.attribution { value } else { None };
            state.key.current = (key != "change_unchanged").then_some((key, value));
        } else if (self.include_property)(key) {
            // Sorted keys make the order of independent font switches irrelevant.
            let styles = &mut state.key.styles;
            match styles.binary_search_by_key(&key, |&(name, _)| name) {
                Ok(pos) => styles[pos].1 = value,
                Err(pos) => styles.insert(pos, (key, value)),
            }
        } else {
            return;
        }
        state.slot = None;
    }
}

/// Preserve the library's owned map, including arbitrary saved properties.
pub fn build_traversal_state_index(
    doc: &Document,
    root: NodeId,
) -> HashMap<NodeId, TraversalState> {
    let mut index = HashMap::new();
    visit(doc, root, create_traversal_state(), false, &mut index);
    index
}

impl Recorder<'_> for HashMap<NodeId, TraversalState> {
    type State = TraversalState;

    fn record(&mut self, id: NodeId, state: &mut TraversalState) {
        self.insert(id, state.clone());
    }

    fn enter(state: &TraversalState) -> TraversalState {
        enter_traversal_state(state)
    }

    fn advance(&self, state: &mut TraversalState, key: &str, value: Option<&str>) {
        advance_traversal_state(state, key, value);
    }
}

pub(crate) fn collects_text(tag: &str, parent: bool) -> bool {
    match tag {
        "layout" => true,
        "inset" => false,
        _ => parent,
    }
}

fn visit<'a, R: Recorder<'a>>(
    doc: &'a Document,
    parent: NodeId,
    mut state: R::State,
    collect_text: bool,
    recorder: &mut R,
) {
    for &id in &doc.node(parent).children {
        let kind = &doc.node(id).kind;
        if collect_text || !matches!(kind, NodeKind::Text { .. }) {
            recorder.record(id, &mut state);
        }
        match kind {
            NodeKind::Block { tag, .. } => {
                let in_layout = collects_text(tag, collect_text);
                visit(doc, id, R::enter(&state), in_layout, recorder);
            }
            NodeKind::Property { key, value } => {
                recorder.advance(&mut state, key, value.as_deref());
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::parse;
    use proptest::prelude::*;

    proptest! {
        #[test]
        fn recurring_styles_and_nested_changes_match_independent_owned_snapshots(
            runs in prop::collection::vec((0..4usize, 0..4usize, any::<bool>(), any::<bool>()), 1..15),
            copies in 2..8usize,
        ) {
            let markers = ["\\change_unchanged", "\\change_inserted 3 100",
                "\\change_deleted 8 123", "\\change_inserted 1 99"];
            let mut text = String::new();
            for (active, inner, bold, emph) in runs {
                let series = if bold { "bold" } else { "default" };
                let emph = if emph { "on" } else { "off" };
                text.push_str(&format!("\\begin_layout Standard\n\\align left\n\\series {series}\n\\emph {emph}\n{}\nOld\n\\begin_inset Foot\nstatus collapsed\n\\begin_layout Plain Layout\nFirst\n{}\n\\family sans\nChanged\n\\change_unchanged\nAfter\n\\end_layout\n\\end_inset\nTrailing\n\\end_layout\n",markers[active],markers[inner]));
            }
            let single = parse(&text,true).unwrap();
            let doc = parse(&text.repeat(copies),true).unwrap();
            let mut owned = build_traversal_state_index(&doc,doc.root());
            for s in owned.values_mut() {
                s.properties.retain(|key,_| is_inline_style_key(key));
            }
            let index = TraversalIndex::styles(&doc);
            let only_changes = TraversalIndex::changes(&doc);
            let regions = TraversalIndex::regions(&doc);
            for (id, mut expected) in owned {
                prop_assert_eq!(index.get(&id),Some(&expected));
                prop_assert_eq!(
                    regions.get(&id).map(crate::text_utils::traversal_region),
                    Some(crate::text_utils::traversal_region(&expected))
                );
                expected.properties.clear();
                prop_assert_eq!(only_changes.get(&id),Some(&expected));
            }
            // Repeating an unchanged paragraph must never duplicate the
            // snapshot arena, including state restored after a footnote.
            prop_assert_eq!(index.states.len(),TraversalIndex::styles(&single).states.len());
            prop_assert_eq!(only_changes.states.len(),TraversalIndex::changes(&single).states.len());
        }
    }
}
