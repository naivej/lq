//! Replace selected values or search their original prose for a literal phrase.

use super::common::{CliError, push_warning};
use super::locations::Locations;
use super::mutate::{
    MutationEnv, alloc_text, commit_and_refresh, no_mutation_match, node_label, report_edit,
    set_prop_value, set_text,
};
use crate::ast::{Document, NodeId, Syntax};
use crate::inline_inset::prose_nodes;
use crate::text_utils::{TextRegion, is_change_marker_key, traversal_region};
use crate::tracked_changes::{
    ChangeKind, apply_tracked_delete_to_children, ensure_tracking_changes_in_header,
    paragraph_break_change, restore_paragraph_break, rewrite_layout_text,
    rewrite_tracked_text_nodes, trim_common_affixes, wrap_in_change_markers,
};
use crate::undo::{Checkpoint, SnapshotMode};
use serde_json::json;
use std::borrow::Cow;
use std::collections::HashSet;

mod find;

// Plain set replaces a layout's complete direct prose in one operation.
// An overlapping selector must not edit newly rejected text or its
// authors a second time. Independently selected nested layouts still run.
pub(super) fn remove_covered_runs(doc: &Document, nodes: &mut Vec<NodeId>) {
    let layout = |id: &NodeId| matches!(doc.kind(*id), Syntax::Block { tag: "layout", .. });
    let run = |id: &NodeId| {
        let kind = doc.kind(*id);
        kind.prose_text().is_some()
            || matches!(kind, Syntax::Property {key, ..} if is_change_marker_key(key))
    };
    if !nodes.iter().any(layout) || !nodes.iter().any(run) {
        return;
    }

    let mut covered = vec![false; doc.node_count()];
    for &parent in nodes.iter().filter(|&id| layout(id)) {
        for &child in doc.children(parent) {
            covered[child.index()] = true;
        }
    }
    nodes.retain(|id| !(covered[id.index()] && run(id)));
}

pub fn run_set(
    doc: &mut Document,
    nodes: &[NodeId],
    env: &MutationEnv<'_>,
    text_parents: &Locations,
) -> Result<(), CliError> {
    let flags = env.flags;
    let replace_all = flags.bool("replace-all");
    let find_str = flags.str("find");

    if nodes.is_empty() {
        return Err(no_mutation_match(doc, env, "set", find_str));
    }

    if find_str.is_some() && replace_all {
        return Err(CliError::new(
            "FLAG_CONFLICT",
            "--find and --replace-all are mutually exclusive. --find does surgical substring replacement; --replace-all wipes all children.",
        ));
    }
    if let Some(f) = find_str
        && f.is_empty()
    {
        return Err(CliError::new(
            "INVALID_FLAG",
            "--find requires a non-empty substring to search for.",
        ));
    }
    if env.rest.is_empty() {
        return Err(CliError::new(
            "MISSING_ARGS",
            "A new text value is required for the 'set' command. Usage: lq set FILE SELECTOR \"New text\" [--find OLD]. Run 'lq set --help'.",
        ));
    }
    let new_value = env.rest.join(" ");

    let before = Checkpoint::begin(doc);
    let tracking = env.content_tracking(doc, nodes)?;
    let track_content = tracking.is_some();
    let (author, ts) = tracking.unwrap_or_default();
    let edit = Edit {
        new_value: &new_value,
        author,
        ts: &ts,
    };
    let changed = if let Some(needle) = find_str {
        Cow::Owned(find::replace(doc, nodes, env, text_parents, needle, &edit)?)
    } else {
        replace_values(doc, nodes, env, text_parents, replace_all, &edit)?;
        Cow::Borrowed(nodes)
    };
    if track_content {
        ensure_tracking_changes_in_header(doc);
    }
    let pre_snapshots = before.snapshots(doc, &changed, SnapshotMode::OnNode);
    let lines = commit_and_refresh(doc, &pre_snapshots, env)?;
    report_edit(
        doc,
        &changed,
        Some(&lines),
        None,
        json!({ "modified_nodes": changed.len() }),
    );
    Ok(())
}

struct Edit<'a> {
    new_value: &'a str,
    author: i32,
    ts: &'a str,
}

fn inset_tracking_error() -> CliError {
    CliError::new(
        "TRACKING_ERROR",
        "Cannot track changes inside inset parameters — LyX does not track them either.\n\
Alternatives:\n  - Delete the old inset + insert a new one (both operations are reviewable when tracking is on)\n  - Disable tracking first ('lq init --track-changes off'), then re-run this command\n    (untracked '--find' does surgical edits to inset metadata without corrupting it)",
    )
}

fn replace_values(
    doc: &mut Document,
    nodes: &[NodeId],
    env: &MutationEnv<'_>,
    text_parents: &Locations,
    replace_all: bool,
    edit: &Edit<'_>,
) -> Result<(), CliError> {
    let new_value = edit.new_value;
    let (tc_aid, tc_ts) = (edit.author, edit.ts);
    // A structural edit can change the children that later targets see.
    // Only group uninterrupted selections of direct text.
    let group_text = env.track_changes || new_value.contains('\\');
    let is_text = |id: &NodeId| group_text && text_parents.text_parent(*id).is_some();
    for group in nodes.chunk_by(|a, b| is_text(a) && is_text(b)) {
        let node = group[0];
        if is_text(&node) {
            replace_text_group(doc, group, env, text_parents, edit);
            continue;
        }
        match doc.kind(node) {
            Syntax::Property { key, .. } => {
                let key = key.to_owned();
                set_prop_value(doc, node, &key, Some(new_value));
            }
            Syntax::Block { tag, .. } => {
                if tag == "inset" {
                    if env.track_changes {
                        return Err(inset_tracking_error());
                    }
                    if !replace_all {
                        return Err(CliError::new(
                            "INVALID_CONTEXT",
                            "Default 'set' on an inset would destroy its structure (e.g. wiping LatexCommand and name lines).\n\
Use one of:\n  --find <substring>                 surgical replacement of a parameter value (stays on one line; requires tracking off)\n  --replace-all                      deliberate full replacement — wipes ALL children, including LatexCommand\n  lq insert ... --raw-file <path>    complete structural rewrites via insert",
                        ));
                    }
                }
                if replace_all {
                    let new_text = if tag == "layout" && new_value.contains('\\') {
                        prose_nodes(doc, new_value)
                    } else {
                        vec![alloc_text(doc, new_value)]
                    };
                    let children = if env.track_changes {
                        let old = doc.children(node).to_vec();
                        let mut rewritten = apply_tracked_delete_to_children(
                            doc,
                            &old,
                            |doc, node| !matches!(doc.kind(node), Syntax::Text(text) if text.is_empty()),
                            tc_aid,
                            tc_ts,
                            true,
                        );
                        if !new_value.is_empty() {
                            rewritten.extend(wrap_in_change_markers(
                                doc,
                                &new_text,
                                ChangeKind::Inserted,
                                tc_aid,
                                tc_ts,
                            ));
                        }
                        if let Some(change) = paragraph_break_change(doc, node) {
                            restore_paragraph_break(doc, &mut rewritten, &change);
                        }
                        rewritten
                    } else {
                        new_text
                    };
                    doc.set_children(node, children);
                } else {
                    let tracking = env.track_changes.then_some((tc_aid, tc_ts));
                    let (children, moved) = rewrite_layout_text(
                        doc,
                        node,
                        new_value,
                        tracking,
                        env.traversal.get(&node),
                    );
                    doc.set_children(node, children);
                    if moved > 0 {
                        let label = node_label(doc, node);
                        let insets = if moved == 1 { "inset" } else { "insets" };
                        push_warning(format!(
                            "Moved {moved} {insets} to the end of {label} because the surrounding text changed."
                        ));
                    }
                }
            }
            Syntax::Text(_) => set_text(doc, node, new_value),
            Syntax::Document => {}
        }
    }
    Ok(())
}

/// A replacement in an existing review normalizes the paragraph's flat
/// change markers. Group all such replacements at the last one in selector
/// order. Current text before it goes through that normalization and current
/// text after it keeps the ordinary deletion-before-insertion order.
fn replace_text_group(
    doc: &mut Document,
    nodes: &[NodeId],
    env: &MutationEnv<'_>,
    parents: &Locations,
    edit: &Edit<'_>,
) {
    let parent = |id: &NodeId| {
        parents
            .text_parent(*id)
            .expect("selected text has a layout")
    };
    let pending = |id: &NodeId| {
        env.traversal
            .get(id)
            .is_some_and(|state| traversal_region(state) != TextRegion::Current)
    };

    // A selection can leave a paragraph to visit an inset, then return to
    // the same paragraph. Preserve selector order within every parent.
    let mut ordered = nodes.to_vec();
    ordered.sort_by_key(|id| parent(id).index());
    for group in ordered.chunk_by(|a, b| parent(a) == parent(b)) {
        let owner = parent(&group[0]);
        if !env.track_changes {
            if matches!(doc.kind(owner), Syntax::Block { tag: "layout", .. }) {
                let ids: HashSet<_> = group.iter().copied().collect();
                let old = std::mem::take(doc.children_mut(owner));
                let mut children = Vec::with_capacity(old.len());
                for id in old {
                    if ids.contains(&id) {
                        children.extend(prose_nodes(doc, edit.new_value));
                    } else {
                        children.push(id);
                    }
                }
                doc.set_children(owner, children);
            } else {
                for &id in group {
                    set_text(doc, id, edit.new_value);
                }
            }
            continue;
        }
        let last = group.iter().rposition(pending).map_or(0, |i| i + 1);
        let (reviewed, tail) = group.split_at(last);
        let mut selected = HashSet::new();
        if !reviewed.is_empty() {
            selected.extend(reviewed.iter().filter(|id| !pending(id)).copied());
            if !selected.is_empty() {
                replace_current_runs(
                    doc,
                    owner,
                    |id| selected.contains(&id),
                    None,
                    edit,
                    |_, _| {},
                );
                selected.clear();
            }
            selected.extend(reviewed.iter().filter(|id| pending(id)).copied());
            let children = rewrite_tracked_text_nodes(
                doc,
                owner,
                |id| selected.contains(&id),
                edit.new_value,
                edit.author,
                edit.ts,
                env.traversal.get(&owner),
            );
            doc.set_children(owner, children);
            selected.clear();
        }
        if !tail.is_empty() {
            selected.extend(tail.iter().copied());
            replace_current_runs(
                doc,
                owner,
                |id| selected.contains(&id),
                None,
                edit,
                |_, _| {},
            );
        }
    }
}

fn replace_current_runs(
    doc: &mut Document,
    parent: NodeId,
    selected: impl Fn(NodeId) -> bool,
    find: Option<&str>,
    edit: &Edit<'_>,
    mut record: impl FnMut(NodeId, usize),
) {
    let children = std::mem::take(doc.children_mut(parent));
    let mut updated = Vec::with_capacity(children.len());
    for child in children {
        if selected(child)
            && let Syntax::Text(text) = doc.kind(child)
            && find.is_none_or(|find| text.contains(find))
        {
            let text = text.to_owned();
            let replacement = build_tracked_direct_text_replacement(
                doc,
                &text,
                find,
                edit.new_value,
                edit.author,
                edit.ts,
            );
            record(child, replacement.match_count);
            updated.extend(replacement.nodes);
        } else {
            updated.push(child);
        }
    }
    doc.set_children(parent, updated);
}

struct DirectReplace {
    nodes: Vec<NodeId>,
    match_count: usize,
}

fn build_tracked_direct_text_replacement(
    doc: &mut Document,
    text: &str,
    find_str: Option<&str>,
    new_value: &str,
    author_id: i32,
    ts: &str,
) -> DirectReplace {
    let find = find_str.unwrap_or(text);
    let trimmed = trim_common_affixes(find, new_value);
    let (prefix, old, new) = if find_str.is_some() && find == new_value {
        (0, find, new_value)
    } else {
        (trimmed.prefix_bytes, trimmed.old_mid, trimmed.new_mid)
    };
    let limit = if find_str.is_some() { usize::MAX } else { 1 };
    let mut match_count = 0;
    // LyX Replace All inserts at the start of each match. Plain set keeps
    // the single-replacement order.
    let mut parts = [(old, ChangeKind::Deleted), (new, ChangeKind::Inserted)];
    if find_str.is_some() {
        parts.reverse();
    }
    let mut nodes = Vec::new();
    let mut cursor = 0;
    for (offset, _) in text.match_indices(find).take(limit) {
        match_count += 1;
        let start = offset + prefix;
        if start > cursor {
            nodes.push(alloc_text(doc, &text[cursor..start]));
        }
        for (content, kind) in parts {
            if !content.is_empty() {
                let content = if matches!(kind, ChangeKind::Inserted) && content.contains('\\') {
                    prose_nodes(doc, content)
                } else {
                    vec![alloc_text(doc, content)]
                };
                nodes.extend(wrap_in_change_markers(doc, &content, kind, author_id, ts));
            }
        }
        cursor = start + old.len();
    }
    if cursor < text.len() || nodes.is_empty() {
        nodes.push(alloc_text(doc, &text[cursor..]));
    }
    DirectReplace {
        nodes,
        match_count: if find_str.is_some() { match_count } else { 0 },
    }
}
