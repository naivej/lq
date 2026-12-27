use super::*;
use crate::parser::{parse, parse_saved};
use proptest::prelude::*;
use std::sync::Arc;

/// Resolve one path at a time on an independently parsed, unedited tree.
/// A parent selected anywhere in the list owns all changes inside it.
fn expected(doc: &Document, nodes: &[NodeId], mode: SnapshotMode) -> Vec<SnapshotEntry> {
    let mut paths = Vec::new();
    for &id in nodes {
        let Some(mut path) = find_node_path(doc, id) else {
            continue;
        };
        if mode == SnapshotMode::OnParent || !is_block(doc, id) {
            path.pop();
        }
        if !paths.contains(&path) {
            paths.push(path);
        }
    }
    if let Some(header) = get_header(doc) {
        let path = find_node_path(doc, header).unwrap();
        if !paths.contains(&path) {
            paths.push(path);
        }
    }
    paths
        .iter()
        .filter(|p| !paths.iter().any(|q| q.len() < p.len() && p.starts_with(q)))
        .map(|path| {
            let id = node_at_path(doc, path).unwrap();
            SnapshotEntry {
                path: path.clone(),
                children: doc.children(id).to_vec(),
            }
        })
        .collect()
}

proptest! {
    #[test]
    fn restored_owners_follow_first_selection_order_and_original_tree_paths(
        paragraphs in 1..85usize,
        levels in 0..6usize,
        picks in prop::collection::vec(any::<u16>(), 0..31),
        include_first in any::<bool>(),
        include_header in any::<bool>(),
        on_parent in any::<bool>(),
        saved in any::<bool>(),
    ) {
        let mut text = String::from(
            "#LyX\n\\lyxformat 643\n\\begin_document\n\\begin_header\n\\textclass article\n\\author 1 \"Alice\"\n\\end_header\n\\begin_body\n",
        );
        for n in 0..paragraphs {
            text.push_str("\\begin_layout Standard\n\\emph on\nA\n");
            for _ in 0..n % (levels + 1) {
                text.push_str(
                    "\\begin_inset Foot\nstatus collapsed\n\n\\begin_layout Plain Layout\n",
                );
            }
            text.push_str(&format!("Inner {n}\n"));
            for _ in 0..n % (levels + 1) {
                text.push_str("\\end_layout\n\n\\end_inset\nTail\n");
            }
            text.push_str("\\end_layout\n\n");
        }
        text.push_str("\\end_body\n\\end_document\n");
        let original = parse(&text, false).unwrap();
        let mut doc = if saved {
            parse_saved(Arc::new(text), false).unwrap().document
        } else {
            original.clone()
        };
        let mut nodes = picks
            .into_iter()
            .map(|p| NodeId::from_index(1 + p as usize % (doc.node_count() - 1)))
            .collect::<Vec<_>>();
        if include_first && let Some(&id) = nodes.first() {
            nodes.push(id);
        }
        if include_header {
            nodes.insert(nodes.len() / 2, get_header(&doc).unwrap());
        }
        let mode = if on_parent {
            SnapshotMode::OnParent
        } else {
            SnapshotMode::OnNode
        };
        let expected = expected(&original, &nodes, mode);
        let before = Checkpoint::begin(&mut doc);
        for &id in &nodes {
            let new = crate::ast::alloc_text(&mut doc, "replacement");
            doc.set_children(id, vec![new]);
        }
        prop_assert_eq!(before.snapshots(&doc, &nodes, mode), expected);
    }
}
