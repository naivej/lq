//! `lq set` (Deno `cli.ts` set branch).

use super::common::{CliError, push_warning};
use super::mutate::{
    MutationEnv, alloc_text, commit_and_refresh, count_occurrences, hidden_prose_hint,
    no_mutation_match, node_label, report_edit, set_prop_value, set_text,
};
use crate::ast::{Document, NodeId, NodeKind};
use crate::query::{ScopePredicate, mutation_scopes};
use crate::text_utils::{
    REJECTED_TEXT_HINT, TextRegion, document_branches, prose_owners, region_at,
    rejected_text_contains,
};
use crate::tracked_changes::{
    ChangeKind, apply_cross_node_replace, apply_cross_node_replace_in_selection,
    apply_tracked_delete_to_children, ensure_tracking_changes_in_header, paragraph_break_change,
    restore_paragraph_break, rewrite_layout_text, rewrite_tracked_text_nodes, trim_common_affixes,
    wrap_in_change_markers,
};
use crate::undo::{SnapshotMode, collect_snapshots};
use serde_json::json;
use std::collections::{HashMap, HashSet};

pub fn run_set(
    doc: &mut Document,
    nodes: &[NodeId],
    env: &MutationEnv<'_>,
    text_parents: &HashMap<NodeId, (NodeId, usize)>,
) -> Result<(), CliError> {
    let flags = env.flags;
    let replace_all = flags.bool("replace-all");
    let find_str = flags.str("find").map(str::to_string);

    if nodes.is_empty() {
        return Err(no_mutation_match(doc, env, "set", find_str.as_deref()));
    }

    if find_str.is_some() && replace_all {
        return Err(CliError::new(
            "FLAG_CONFLICT",
            "--find and --replace-all are mutually exclusive. --find does surgical substring replacement; --replace-all wipes all children.",
        ));
    }
    if let Some(ref f) = find_str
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
    let selector = env.selector.expect("invariant: set requires a selector");
    let scopes = mutation_scopes(doc, selector, nodes, find_str.is_some())
        .map_err(|e| CliError::new("INVALID_SELECTOR", e.message))?;
    let branches = document_branches(doc);

    let mut total_find_matches = 0usize;
    let mut find_nodes_with_hits = 0usize;
    let mut rejected_text_match = false;
    let mut total_crossed_inset = 0usize;
    let mut find_per_node: Vec<(String, usize)> = Vec::new();

    let mut processed_parents: HashSet<NodeId> = HashSet::new();
    let batches = batchable_paragraphs(nodes, env, text_parents, find_str.is_some());
    let selected_text: HashSet<_> = if find_str.is_some() || !batches.is_empty() {
        nodes
            .iter()
            .copied()
            .filter(|node| matches!(&doc.node(*node).kind, NodeKind::Text { .. }))
            .collect()
    } else {
        HashSet::new()
    };

    let pre_snapshots = collect_snapshots(doc, nodes, SnapshotMode::OnNode);

    let tracking = env.content_tracking(doc, nodes)?;
    let track_content = tracking.is_some();
    let (tc_aid, tc_ts) = tracking.unwrap_or_default();

    for &node in nodes {
        let batch = text_parents
            .get(&node)
            .is_some_and(|(parent, _)| batches.contains(parent));
        if batch && !processed_parents.insert(text_parents[&node].0) {
            continue;
        }
        let scope = scopes.get(&node);
        let include_deleted = scope.is_some_and(ScopePredicate::includes_deleted);
        match &doc.node(node).kind.clone() {
            NodeKind::Property { value, key } => {
                let key = key.clone();
                if let Some(ref find) = find_str {
                    if let Some(val) = value.clone() {
                        let count = count_occurrences(&val, find);
                        if count > 0 {
                            let replaced = val.replace(find, &new_value);
                            set_prop_value(doc, node, &key, Some(&replaced));
                            total_find_matches += count;
                            find_nodes_with_hits += 1;
                            add_count(&mut find_per_node, "property", count);
                        }
                    }
                } else {
                    set_prop_value(doc, node, &key, Some(&new_value));
                }
            }
            NodeKind::Block { tag, .. } => {
                let tag = tag.clone();
                let mut owners = Vec::new();
                if find_str.is_some() {
                    owners = prose_owners(doc, node, &branches);
                }
                if tag == "inset" {
                    if env.track_changes && owners.is_empty() {
                        return Err(CliError::new(
                            "TRACKING_ERROR",
                            "Cannot track changes inside inset parameters — LyX does not track them either.\n\
Alternatives:\n  - Delete the old inset + insert a new one (both operations are reviewable when tracking is on)\n  - Disable tracking first ('lq init --track-changes off'), then re-run this command\n    (untracked '--find' does surgical edits to inset metadata without corrupting it)",
                        ));
                    }
                    if find_str.is_none() && !replace_all {
                        return Err(CliError::new(
                            "INVALID_CONTEXT",
                            "Default 'set' on an inset would destroy its structure (e.g. wiping LatexCommand and name lines).\n\
Use one of:\n  --find <substring>                 surgical replacement of a parameter value (stays on one line; requires tracking off)\n  --replace-all                      deliberate full replacement — wipes ALL children, including LatexCommand\n  lq insert ... --raw-file <path>    complete structural rewrites via insert",
                        ));
                    }
                    if find_str.is_some()
                        && !env.track_changes
                        && !crate::table::is_tabular(doc, node)
                    {
                        owners.insert(0, node);
                    }
                }
                if let Some(ref find) = find_str {
                    let mut hits = 0;
                    for owner in owners {
                        if !processed_parents.insert(owner) {
                            continue;
                        }
                        let result = apply_cross_node_replace(
                            doc,
                            owner,
                            find,
                            &new_value,
                            env.track_changes,
                            tc_aid,
                            &tc_ts,
                            scope,
                            env.traversal.get(&owner),
                        );
                        hits += result.match_count;
                        total_crossed_inset += result.crossed_inset_count;
                        if result.match_count > 0 {
                            doc.set_children(owner, result.new_children);
                        } else if !include_deleted {
                            rejected_text_match |=
                                rejected_text_contains(doc, owner, find, env.traversal.get(&owner));
                        }
                    }
                    if hits > 0 {
                        total_find_matches += hits;
                        find_nodes_with_hits += 1;
                        add_count(&mut find_per_node, &node_label(doc, node), hits);
                    }
                } else if replace_all {
                    let new_text = alloc_text(doc, &new_value);
                    let children = if env.track_changes {
                        let old = doc.node(node).children.clone();
                        let mut rewritten = apply_tracked_delete_to_children(
                            doc,
                            &old,
                            |doc, node| !matches!(&doc.node(node).kind, NodeKind::Text { text } if text.is_empty()),
                            tc_aid,
                            &tc_ts,
                            true,
                        );
                        if !new_value.is_empty() {
                            rewritten.extend(wrap_in_change_markers(
                                doc,
                                &[new_text],
                                ChangeKind::Inserted,
                                tc_aid,
                                &tc_ts,
                            ));
                        }
                        if let Some(change) = paragraph_break_change(doc, node) {
                            restore_paragraph_break(doc, &mut rewritten, &change);
                        }
                        rewritten
                    } else {
                        vec![new_text]
                    };
                    doc.set_children(node, children);
                } else {
                    let tracking = env.track_changes.then_some((tc_aid, tc_ts.as_str()));
                    let (children, moved) = rewrite_layout_text(
                        doc,
                        node,
                        &new_value,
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
            NodeKind::Text { text } => {
                let parent_ctx = text_parents.get(&node).copied();
                let node_region = if let Some(state) = env.traversal.get(&node) {
                    crate::text_utils::traversal_region(state)
                } else if let Some((parent, index)) = parent_ctx {
                    region_at(doc, parent, index)
                } else {
                    TextRegion::Current
                };
                if let Some(find) = find_str.as_deref() {
                    if node_region == TextRegion::Deleted && !include_deleted {
                        rejected_text_match |= text.contains(find);
                        continue;
                    }
                    if let Some((parent, _)) = parent_ctx
                        && node_region != TextRegion::Current
                    {
                        if !processed_parents.insert(parent) {
                            continue;
                        }
                        let inherited = env.traversal.get(&parent);
                        let result = apply_cross_node_replace_in_selection(
                            doc,
                            parent,
                            find,
                            &new_value,
                            env.track_changes,
                            tc_aid,
                            &tc_ts,
                            scope,
                            inherited,
                            Some(&selected_text),
                        );
                        total_find_matches += result.match_count;
                        total_crossed_inset += result.crossed_inset_count;
                        if result.match_count > 0 {
                            find_nodes_with_hits += 1;
                            add_count(&mut find_per_node, "text", result.match_count);
                            doc.set_children(parent, result.new_children);
                        } else if !include_deleted {
                            rejected_text_match |=
                                rejected_text_contains(doc, parent, find, inherited);
                        }
                        continue;
                    }
                }
                if env.track_changes
                    && let Some((parent, _)) = parent_ctx
                {
                    let selected = |id| {
                        if batch {
                            selected_text.contains(&id)
                        } else {
                            id == node
                        }
                    };
                    if node_region == TextRegion::Current {
                        let (hits, runs) = replace_current_runs(
                            doc,
                            parent,
                            selected,
                            find_str.as_deref(),
                            &new_value,
                            tc_aid,
                            &tc_ts,
                        );
                        if hits > 0 {
                            total_find_matches += hits;
                            find_nodes_with_hits += runs;
                            add_count(&mut find_per_node, "text", hits);
                        }
                    } else {
                        let children = rewrite_tracked_text_nodes(
                            doc,
                            parent,
                            selected,
                            &new_value,
                            tc_aid,
                            &tc_ts,
                            env.traversal.get(&parent),
                        );
                        doc.set_children(parent, children);
                    }
                } else if let Some(find) = find_str.as_deref() {
                    let count = count_occurrences(text, find);
                    if count > 0 {
                        set_text(doc, node, &text.replace(find, &new_value));
                        total_find_matches += count;
                        find_nodes_with_hits += 1;
                        add_count(&mut find_per_node, "text", count);
                    }
                } else {
                    set_text(doc, node, &new_value);
                }
            }
            NodeKind::Document => {}
        }
    }

    if let Some(ref find) = find_str {
        if total_find_matches == 0 {
            let mut msg = format!(
                "--find '{find}' matched no occurrences within the targeted nodes. Run 'lq read {} \"{selector}\" --text-only' to inspect their text. Select a footnote or other collapsible inset directly to search its prose.",
                env.file_path
            );
            if total_crossed_inset > 0 {
                msg.push_str(
                    " The phrase spans an inset (citation/footnote) — matches cannot cross an inset; split the phrase or use full 'set' to replace the whole text.",
                );
            }
            if let Some(hint) = hidden_prose_hint(doc, env, find) {
                msg.push_str(hint);
            }
            if rejected_text_match {
                msg.push_str(REJECTED_TEXT_HINT);
            }
            return Err(CliError::new("NO_MATCH", msg));
        }
        let plural = if total_find_matches == 1 { "" } else { "s" };
        let node_list = find_per_node
            .iter()
            .map(|(k, c)| {
                let occ = if *c == 1 { "" } else { "s" };
                format!("{k} ({c} occurrence{occ})")
            })
            .collect::<Vec<_>>()
            .join(", ");
        let find_msg = format!(
            "--find matched {total_find_matches} occurrence{plural} of '{find}' across {find_nodes_with_hits} node(s): {node_list}. To target a specific occurrence, use a longer unique substring (include surrounding words)."
        );
        push_warning(find_msg);
    }

    if track_content {
        ensure_tracking_changes_in_header(doc);
    }
    let lines = commit_and_refresh(doc, &pre_snapshots, env)?;
    let reported = if find_str.is_some() {
        find_nodes_with_hits
    } else {
        nodes.len()
    };
    report_edit(
        doc,
        nodes,
        Some(&lines),
        None,
        json!({ "modified_nodes": reported }),
    );
    Ok(())
}

fn add_count(find_per_node: &mut Vec<(String, usize)>, key: &str, count: usize) {
    if let Some((_, n)) = find_per_node.iter_mut().find(|(k, _)| k == key) {
        *n += count;
    } else {
        find_per_node.push((key.to_string(), count));
    }
}

/// Adjacent current runs use LyX's direct replacement order. Existing changes
/// use the revision-aware rewrite instead. Keep selector order for a mixture
/// of the two or for selectors that also edit an enclosing block.
fn batchable_paragraphs(
    nodes: &[NodeId],
    env: &MutationEnv<'_>,
    parents: &HashMap<NodeId, (NodeId, usize)>,
    find: bool,
) -> HashSet<NodeId> {
    if !env.track_changes || nodes.len() < 2 || parents.is_empty() {
        return HashSet::new();
    }
    let mut counts = HashMap::<NodeId, (usize, usize)>::new();
    for id in nodes {
        let Some(&(parent, _)) = parents.get(id) else {
            return HashSet::new();
        };
        let (total, current) = counts.entry(parent).or_default();
        *total += 1;
        if env
            .traversal
            .get(id)
            .is_some_and(|state| crate::text_utils::traversal_region(state) == TextRegion::Current)
        {
            *current += 1;
        }
    }
    counts
        .into_iter()
        .filter_map(|(parent, (total, current))| {
            (total > 1 && (current == total || (!find && current == 0))).then_some(parent)
        })
        .collect()
}

fn replace_current_runs(
    doc: &mut Document,
    parent: NodeId,
    selected: impl Fn(NodeId) -> bool,
    find: Option<&str>,
    new_value: &str,
    author: i32,
    ts: &str,
) -> (usize, usize) {
    let children = std::mem::take(&mut doc.node_mut(parent).children);
    let mut updated = Vec::with_capacity(children.len());
    let mut hits = 0;
    let mut runs = 0;
    for child in children {
        if selected(child)
            && let NodeKind::Text { text } = &doc.node(child).kind
            && find.is_none_or(|find| text.contains(find))
        {
            let text = text.clone();
            let replacement =
                build_tracked_direct_text_replacement(doc, &text, find, new_value, author, ts);
            hits += replacement.match_count;
            runs += 1;
            updated.extend(replacement.nodes);
        } else {
            updated.push(child);
        }
    }
    doc.set_children(parent, updated);
    (hits, runs)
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
    let matches = if find_str.is_some() {
        text.match_indices(find)
            .map(|(offset, _)| offset)
            .collect::<Vec<_>>()
    } else {
        vec![0]
    };
    // LyX Replace All inserts at the start of each match. Plain set keeps
    // the single-replacement order.
    let mut parts = [(old, ChangeKind::Deleted), (new, ChangeKind::Inserted)];
    if find_str.is_some() {
        parts.reverse();
    }
    let mut nodes = Vec::new();
    let mut cursor = 0;
    for &offset in &matches {
        let start = offset + prefix;
        if start > cursor {
            nodes.push(alloc_text(doc, &text[cursor..start]));
        }
        for (content, kind) in parts {
            if !content.is_empty() {
                let node = alloc_text(doc, content);
                nodes.extend(wrap_in_change_markers(doc, &[node], kind, author_id, ts));
            }
        }
        cursor = start + old.len();
    }
    if cursor < text.len() || nodes.is_empty() {
        nodes.push(alloc_text(doc, &text[cursor..]));
    }
    DirectReplace {
        nodes,
        match_count: if find_str.is_some() { matches.len() } else { 0 },
    }
}
