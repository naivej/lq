//! `lq delete` (Deno `cli.ts` delete branch).

use super::common::{CliError, print_json, push_warning};
use super::mutate::{MutationEnv, commit_and_refresh, now_ts, report_edit};
use crate::ast::{Document, NodeId, Syntax};
use crate::text_utils::{TextRegion, traversal_region};
use crate::tracked_changes::{
    ChangeKind, apply_tracked_delete_to_children, ensure_tracking_changes_in_header,
    is_content_node, paragraph_break_change, restore_paragraph_break, wrap_with_tracking,
};
use crate::undo::{SnapshotMode, begin_snapshots};
use serde_json::json;
use std::collections::HashSet;

pub fn run_delete(
    doc: &mut Document,
    nodes: &[NodeId],
    env: &MutationEnv<'_>,
) -> Result<(), CliError> {
    if nodes.is_empty() {
        let selector = env.selector.unwrap_or("");
        return Err(CliError::new(
            "NO_MATCH",
            format!(
                "Selector matched no nodes to delete. Run 'lq read {} \"{selector}\" --count' to verify or refine the selector.",
                env.file_path
            ),
        ));
    }

    if env.track_changes {
        let selected_count = nodes.len();
        let nodes: Vec<_> = nodes
            .iter()
            .copied()
            .filter(|&n| can_mark_deleted(doc, n, env))
            .collect();
        let skipped = selected_count - nodes.len();
        if skipped > 0 {
            push_warning(format!(
                "Skipped already-deleted content in {skipped} of {selected_count} selected nodes."
            ));
        }
        if nodes.is_empty() {
            print_json(json!({"tracked_deleted_nodes": 0, "changes": []}));
            return Ok(());
        }
        // A tracked paragraph keeps its slot. Only its children change.
        // A text run or inset can rewrite the enclosing marker sequence,
        // so mixed selections still need the parent snapshot.
        let mode = if nodes
            .iter()
            .all(|&id| matches!(doc.kind(id), Syntax::Block { tag: "layout", .. }))
        {
            SnapshotMode::OnNode
        } else {
            SnapshotMode::OnParent
        };
        let pre = begin_snapshots(doc, &nodes, mode);
        let author_id = env.resolve_author_id(doc)?;
        let delete_ts = now_ts();
        ensure_tracking_changes_in_header(doc);
        let mark: HashSet<NodeId> = nodes.iter().copied().collect();
        for parent in affected_parents(doc, &mark) {
            mark_as_deleted(doc, parent, &mark, author_id, &delete_ts, env)?;
        }
        let lines = commit_and_refresh(doc, &pre, env)?;
        report_edit(
            doc,
            &nodes,
            Some(&lines),
            None,
            json!({ "tracked_deleted_nodes": nodes.len() }),
        );
        return Ok(());
    }

    let pre = begin_snapshots(doc, nodes, SnapshotMode::OnParent);
    let to_delete: HashSet<NodeId> = nodes.iter().copied().collect();
    for parent in affected_parents(doc, &to_delete) {
        doc.children_mut(parent)
            .retain(|id| !to_delete.contains(id));
    }
    commit_and_refresh(doc, &pre, env)?;
    report_edit(
        doc,
        nodes,
        None,
        None,
        json!({ "deleted_nodes": nodes.len() }),
    );
    Ok(())
}

fn can_mark_deleted(doc: &Document, target: NodeId, env: &MutationEnv<'_>) -> bool {
    let already_deleted = |id: NodeId| {
        env.traversal
            .get(&id)
            .is_some_and(|state| traversal_region(state) == TextRegion::Deleted)
    };
    if already_deleted(target) {
        return false;
    }
    let node = doc.view(target);
    if matches!(node.kind, Syntax::Block { tag: "layout", .. }) {
        return node
            .children
            .iter()
            .any(|&child| is_content_node(doc, child) && !already_deleted(child));
    }
    true
}

// Only rewrite containers with a direct target. Selecting a whole block
// subsumes its descendants even if the selector also matched them.
fn affected_parents(doc: &Document, selected: &HashSet<NodeId>) -> Vec<NodeId> {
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

fn mark_as_deleted(
    doc: &mut Document,
    parent: NodeId,
    mark: &HashSet<NodeId>,
    author_id: i32,
    ts: &str,
    env: &MutationEnv<'_>,
) -> Result<(), CliError> {
    let in_paragraph =
        parent == doc.root() || matches!(doc.kind(parent), Syntax::Block { tag: "layout", .. });
    let original = doc.children(parent).to_vec();
    let mut children = if in_paragraph {
        apply_tracked_delete_to_children(
            doc,
            &original,
            |_, n| mark.contains(&n),
            author_id,
            ts,
            false,
        )
    } else {
        original
    };
    let mut i = children.len();
    while i > 0 {
        i -= 1;
        let child = children[i];
        if mark.contains(&child) {
            if let Syntax::Block { tag, .. } = doc.kind(child) {
                if tag == "inset" {
                    if !in_paragraph {
                        return Err(CliError::new(
                            "TRACKING_ERROR",
                            format!(
                                "Cannot track-delete an inset nested inside another inset.\n\
Use 'lq set' on the enclosing inset's text content to mark changes,\n\
or delete the enclosing structure.\n\
Run 'lq read {} \"{}\" --count' to verify the target.",
                                env.file_path,
                                env.selector.unwrap_or("")
                            ),
                        ));
                    }
                } else {
                    let inner = doc.children(child).to_vec();
                    let folded = apply_tracked_delete_to_children(
                        doc,
                        &inner,
                        |_, _| true,
                        author_id,
                        ts,
                        true,
                    );
                    doc.set_children(child, folded);
                }
            } else if matches!(doc.kind(child), Syntax::Text(_)) && !in_paragraph {
                let wrapped =
                    wrap_with_tracking(doc, &[child], ChangeKind::Deleted, author_id, Some(ts));
                children.splice(i..i + 1, wrapped);
            }
        }
    }
    if children != doc.children(parent) {
        if let Some(change) = paragraph_break_change(doc, parent) {
            restore_paragraph_break(doc, &mut children, &change);
        }
        doc.set_children(parent, children);
    }
    Ok(())
}
