//! Capture the original locations of edit targets before rewrites move
//! them. Small selections follow only their ancestor paths in the input.
use crate::ast::{Document, NodeId, Syntax};
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Location {
    pub parent: NodeId,
    pub inside_inset: bool,
    text: bool,
}

impl Location {
    fn root(doc: &Document) -> Self {
        Self {
            parent: doc.root(),
            inside_inset: false,
            text: false,
        }
    }
}

fn sparse(doc: &Document, count: usize) -> bool {
    doc.source_features().is_some() && count < doc.node_count() / 8
}

/// In a pristine input each sibling starts a consecutive subtree. Yield
/// the ancestors and their exclusive ends, from the root to the parent.
fn ancestors(doc: &Document, node: NodeId) -> impl Iterator<Item = (NodeId, usize)> + '_ {
    let mut current = (doc.root(), doc.node_count());
    std::iter::from_fn(move || {
        let (parent, limit) = current;
        if parent == node {
            return None;
        }
        let children = doc.children(parent);
        let end = children.partition_point(|id| id.index() <= node.index());
        let child = children[end.checked_sub(1)?];
        current = (child, children.get(end).map_or(limit, |id| id.index()));
        Some((parent, limit))
    })
}

pub(super) enum Locations {
    All(Vec<Location>),
    Selected(HashMap<NodeId, Location>),
}

impl Default for Locations {
    fn default() -> Self {
        Self::All(Vec::new())
    }
}

impl Locations {
    pub fn new(doc: &Document, nodes: &[NodeId]) -> Self {
        let root = Location::root(doc);
        if sparse(doc, nodes.len()) {
            return Self::Selected(
                nodes
                    .iter()
                    .map(|&node| {
                        let mut location = root;
                        for (parent, _) in ancestors(doc, node) {
                            location.parent = parent;
                            location.inside_inset |=
                                matches!(doc.kind(parent), Syntax::Block { tag: "inset", .. });
                        }
                        location.text = matches!(doc.kind(node), Syntax::Text(_));
                        (node, location)
                    })
                    .collect(),
            );
        }

        fn visit(doc: &Document, parent: NodeId, entries: &mut [Location]) {
            let inside_inset = entries[parent.index()].inside_inset
                || matches!(doc.kind(parent), Syntax::Block { tag: "inset", .. });
            for &id in doc.children(parent) {
                let node = doc.view(id);
                entries[id.index()] = Location {
                    parent,
                    inside_inset,
                    text: matches!(node.kind, Syntax::Text(_)),
                };
                if !node.children.is_empty() {
                    visit(doc, id, entries);
                }
            }
        }
        let mut entries = vec![root; doc.node_count()];
        visit(doc, doc.root(), &mut entries);
        Self::All(entries)
    }

    pub fn get(&self, id: NodeId) -> Option<Location> {
        match self {
            Self::All(entries) => entries.get(id.index()).copied(),
            Self::Selected(entries) => entries.get(&id).copied(),
        }
    }

    pub fn text_parent(&self, id: NodeId) -> Option<NodeId> {
        let location = self.get(id)?;
        location.text.then_some(location.parent)
    }
}

/// Selecting an entire block subsumes any selected descendants. Keep
/// parents in postorder so nested changes are applied before their owners.
pub(super) fn affected_parents(doc: &Document, selected: &HashSet<NodeId>) -> Vec<NodeId> {
    if sparse(doc, selected.len()) {
        let mut owners = Vec::new();
        'target: for &id in selected {
            let mut owner = None;
            for (parent, end) in ancestors(doc, id) {
                if selected.contains(&parent) {
                    continue 'target;
                }
                owner = Some((parent, end));
            }
            owners.extend(owner);
        }
        owners.sort_unstable_by_key(|&(id, end)| (end, Reverse(id.index())));
        owners.dedup();
        return owners.into_iter().map(|(parent, _)| parent).collect();
    }

    fn visit(doc: &Document, parent: NodeId, selected: &HashSet<NodeId>, out: &mut Vec<NodeId>) {
        let mut affected = false;
        for &id in doc.children(parent) {
            if selected.contains(&id) {
                affected = true;
            } else if !doc.children(id).is_empty() {
                visit(doc, id, selected, out);
            }
        }
        if affected {
            out.push(parent);
        }
    }
    let mut parents = Vec::new();
    visit(doc, doc.root(), selected, &mut parents);
    parents
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::{parse, parse_saved};
    use proptest::prelude::*;
    use std::sync::Arc;

    proptest! {
        #[test]
        fn original_paths_agree_with_a_full_walk(
            paragraphs in prop::collection::vec((0usize..5, any::<bool>()), 3..55),
            picks in prop::collection::vec(0usize..4000, 1..36),
        ) {
            let mut text = String::from("#LyX\n\\begin_document\n\\begin_body\n");
            for (depth, formula) in paragraphs {
                text.push_str("\\begin_layout Standard\nStart\n");
                for _ in 0..depth {
                    text.push_str(
                        "\\begin_inset Foot\nstatus open\n\\begin_layout Plain Layout\nChild\n",
                    );
                }
                if formula {
                    text.push_str("\\begin_inset Formula $x$\n\\end_inset\n");
                }
                for _ in 0..depth {
                    text.push_str("\\end_layout\n\\end_inset\n");
                }
                text.push_str("\\end_layout\n");
            }
            text.push_str("\\end_body\n\\end_document\n");
            let plain = parse(&text, false).unwrap();
            let saved = parse_saved(Arc::new(text), false).unwrap().document;
            let nodes: Vec<_> = picks
                .into_iter()
                .map(|index| NodeId::from_index(1 + index % (plain.node_count() - 1)))
                .collect();
            let expected = Locations::new(&plain, &nodes);
            let actual = Locations::new(&saved, &nodes);
            for &node in &nodes {
                prop_assert_eq!(actual.get(node), expected.get(node));
                prop_assert_eq!(actual.text_parent(node), expected.text_parent(node));
            }
            let targets = nodes.into_iter().collect();
            prop_assert_eq!(
                affected_parents(&saved, &targets),
                affected_parents(&plain, &targets)
            );
        }
    }
}
