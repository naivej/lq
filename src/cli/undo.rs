//! `lq undo` (Deno `cli.ts` undo branch).

use super::common::{CliError, print_json, push_warning, with_line};
use super::mutate::{
    MutationEnv, alloc_prop, block_tag, brief_children_text, commit_and_refresh, warn_refresh_post,
};
use crate::ast::{Document, NodeId, NodeKind};
use crate::cache::hash_file;
use crate::registry::is_inline_style_key;
use crate::serializer::serialize_for_save;
use crate::table::{is_tabular, replay_table_lines};
use crate::tracked_changes::{
    RegionState, get_header, has_direct_tracked_changes, has_tracked_changes, is_change_opener,
    paragraph_break_change, parse_change_marker, saved_author_id, scan_region_end,
};
use crate::undo::{
    SnapshotMode, clear_snapshot_for_file, collect_snapshots, find_node_path,
    load_snapshot_for_file, node_at_path,
};
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::path::Path;

pub fn run_undo(
    doc: &mut Document,
    nodes: &[NodeId],
    env: &MutationEnv<'_>,
) -> Result<(), CliError> {
    let substring = if env.rest.is_empty() {
        None
    } else {
        Some(env.rest.join(" "))
    };

    if env.selector.is_none() {
        return snapshot_undo(doc, env);
    }

    if nodes.is_empty() {
        let selector = env.selector.unwrap_or("");
        return Err(CliError::new(
            "NO_MATCH",
            format!(
                "Selector matched no nodes to undo. Run 'lq read {} \"{selector}\" --count' to verify or refine the selector.",
                env.file_path
            ),
        ));
    }

    let undo_author_id =
        saved_author_id(doc, env.author_name).map_err(|err| env.author_error(err))?;
    let mut reject_breaks = HashSet::new();
    for &node in nodes {
        if let Some(RegionState::Inserted { author, .. }) = paragraph_break_change(doc, node)
            && Some(author) == undo_author_id
            && substring
                .as_ref()
                .is_none_or(|s| terminal_insertion_text(doc, node, author).contains(s))
        {
            reject_breaks.insert(node);
        }
    }
    let mut joins = Vec::new();
    if !reject_breaks.is_empty() {
        collect_paragraph_joins(doc, doc.root(), &mut None, &reject_breaks, &mut joins);
    }
    let pre = if joins.is_empty() {
        collect_snapshots(doc, nodes, SnapshotMode::OnNode)
    } else {
        // Joining paragraphs shifts saved paths throughout the body, including
        // those of selected descendants and unselected following paragraphs.
        let document = doc
            .node(doc.root())
            .children
            .iter()
            .copied()
            .find(|&id| block_tag(doc, id) == Some("document"))
            .unwrap_or_else(|| doc.root());
        let body = doc
            .node(document)
            .children
            .iter()
            .copied()
            .find(|&id| block_tag(doc, id) == Some("body"))
            .unwrap_or(document);
        if body == doc.root() {
            let root_child = doc.node(body).children[0];
            collect_snapshots(doc, &[root_child], SnapshotMode::OnParent)
        } else {
            collect_snapshots(doc, &[body], SnapshotMode::OnNode)
        }
    };
    let mut undone_count = 0usize;
    let mut any_contains_other = false;
    let mut reverted = Vec::new();
    let mut nodes_with_reverts = 0usize;
    let mut mixed_axis = false;
    let mut last_line_skipped = false;
    let mut skipped_last_row = false;
    let mut skipped_last_column = false;

    for &node in nodes {
        if !matches!(doc.node(node).kind, NodeKind::Block { .. }) {
            continue;
        }
        let mut node_undone = 0usize;
        if is_tabular(doc, node) {
            let line = replay_table_lines(doc, node, undo_author_id, substring.as_deref());
            mixed_axis |= line.mixed_axis;
            last_line_skipped |= line.last_line_skipped;
            skipped_last_row |= line.skipped_last_row;
            skipped_last_column |= line.skipped_last_column;
            any_contains_other |= line.other_author_substring;
            node_undone += line.labels.len();
            undone_count += line.labels.len();
            reverted.extend(line.labels.into_iter().map(|label| (node, label)));
        }
        let mut new_children: Vec<NodeId> = Vec::new();
        let children = doc.node(node).children.clone();
        let mut i = 0;
        let mut open_inserted = false;
        let mut open_deleted = false;
        while i < children.len() {
            let child = children[i];
            if let NodeKind::Property { key, value } = &doc.node(child).kind
                && is_change_opener(key)
            {
                let marker_type = key.clone();
                let change_author = parse_change_marker(value.as_deref()).author_id;
                let scanned = scan_region_end(doc, &children, i + 1, &marker_type, true);
                // LyX can keep a change active up to the paragraph break.
                let region_end = scanned
                    .closer
                    .or(scanned.next_opener)
                    .unwrap_or(children.len());
                let next_start = scanned.closer.map_or(region_end, |c| c + 1);
                let text_parts = run_text(doc, &children[i + 1..region_end]);
                let should_undo = substring.as_ref().is_none_or(|s| text_parts.contains(s));
                let will_undo = Some(change_author) == undo_author_id && should_undo;
                if substring.is_some() && should_undo && !will_undo {
                    any_contains_other = true;
                }
                if will_undo {
                    if marker_type == "change_deleted" {
                        if open_inserted {
                            new_children.push(alloc_prop(doc, "change_unchanged", None));
                            open_inserted = false;
                        }
                        if open_deleted {
                            new_children.push(alloc_prop(doc, "change_unchanged", None));
                            open_deleted = false;
                        }
                        // LyX merges adjacent deletions by this reviewer even
                        // when their timestamps differ. Revert every opener
                        // in that run or it will delete the following text.
                        new_children.extend(children[i + 1..region_end].iter().copied().filter(|&id| {
                            !matches!(&doc.node(id).kind, NodeKind::Property { key, .. } if is_change_opener(key))
                        }));
                    }
                    if marker_type == "change_inserted" {
                        if open_deleted {
                            new_children.push(alloc_prop(doc, "change_unchanged", None));
                            open_deleted = false;
                        }
                        if open_inserted {
                            new_children.push(alloc_prop(doc, "change_unchanged", None));
                            open_inserted = false;
                        }
                    }
                    i = next_start;
                    undone_count += 1;
                    node_undone += 1;
                    let label_text = if text_parts.len() > 60 {
                        let mut end = 60;
                        while !text_parts.is_char_boundary(end) {
                            end -= 1;
                        }
                        format!("{}...", &text_parts[..end])
                    } else {
                        text_parts
                    };
                    reverted.push((node, format!("{marker_type}{{{label_text}}}")));
                } else {
                    new_children.extend_from_slice(&children[i..next_start]);
                    i = next_start;
                    if marker_type == "change_inserted" {
                        open_deleted = false;
                        open_inserted = scanned.closer.is_none();
                    } else if marker_type == "change_deleted" {
                        open_inserted = false;
                        open_deleted = scanned.closer.is_none();
                    }
                }
            } else {
                new_children.push(child);
                i += 1;
            }
        }
        doc.set_children(node, new_children);
        if node_undone > 0 {
            nodes_with_reverts += 1;
        }
    }

    if !joins.is_empty() {
        let survivors = join_paragraphs(doc, joins);
        for (owner, _) in &mut reverted {
            if let Some(&survivor) = survivors.get(owner) {
                *owner = survivor;
            }
        }
    }

    if mixed_axis {
        let sub = substring.as_deref().unwrap_or("");
        push_warning(format!(
            "Substring '{sub}' appears on both a marked row and a marked column. Replay of a table needs a substring that sits on only one of those, or omit the substring to revert every line of this author."
        ));
    }
    if last_line_skipped {
        let what = match (skipped_last_row, skipped_last_column) {
            (true, true) => "row and column",
            (true, false) => "row",
            _ => "column",
        };
        push_warning(format!(
            "The last remaining {what} of a table was left as it is (LyX keeps at least one). Its mark stays."
        ));
    }
    if let Some(ref sub) = substring
        && undone_count == 0
        && !mixed_axis
    {
        if any_contains_other {
            push_warning(format!(
                "A tracked change matching '{sub}' exists but belongs to another author. Undo only reverts author '{}'.",
                env.author_name
            ));
        } else {
            push_warning(format!(
                "No tracked change matching '{sub}' found. It may have already been undone. To revert the last undo, run 'lq undo {}'.",
                env.file_path
            ));
        }
    }
    if substring.is_none() && undone_count == 0 && !last_line_skipped {
        let has_block = nodes
            .iter()
            .any(|&n| matches!(doc.node(n).kind, NodeKind::Block { .. }));
        if !has_block {
            push_warning(
                "Replay undo operates on layout/inset blocks; the selector matched only text/property nodes. Use a block selector such as 'layout[Standard]'.",
            );
        } else {
            let has_any = nodes.iter().any(|&n| {
                matches!(doc.node(n).kind, NodeKind::Block { .. })
                    && has_tracked_changes(doc, &doc.node(n).children)
            });
            if !has_any {
                push_warning("No tracked changes found in the matched nodes.");
            } else {
                let has_direct = nodes.iter().any(|&n| {
                    matches!(doc.node(n).kind, NodeKind::Block { .. })
                        && has_direct_tracked_changes(doc, &doc.node(n).children)
                });
                if !has_direct {
                    push_warning(
                        "Tracked changes exist in the matched nodes but nested inside an inset/layout. Refine the selector to the innermost layout (e.g. 'layout[Plain Layout]').",
                    );
                } else {
                    push_warning(format!(
                        "Tracked changes exist in the matched nodes but none belong to author '{}'.",
                        env.author_name
                    ));
                }
            }
        }
    }
    if undone_count > 0 && nodes.len() > 1 {
        push_warning(format!(
            "Selector matches {} nodes; the current author's changes were reverted in {nodes_with_reverts} of them. To undo this undo, run 'lq undo {}'.",
            nodes.len(),
            env.file_path
        ));
    }
    let lines = (undone_count > 0)
        .then(|| commit_and_refresh(doc, &pre, env))
        .transpose()?;
    let changes: Vec<_> = reverted
        .into_iter()
        .map(|(owner, label)| {
            with_line(
                json!({ "label": label }),
                lines.as_ref().and_then(|lines| lines.line(owner)),
            )
        })
        .collect();
    print_json(json!({
        "undone_changes": undone_count,
        "changes": changes,
        "method": "replay",
    }));
    Ok(())
}

fn run_text(doc: &Document, run: &[NodeId]) -> String {
    run.iter()
        .filter_map(|&n| match &doc.node(n).kind {
            NodeKind::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

fn terminal_insertion_text(doc: &Document, node: NodeId, author: i32) -> String {
    let children = &doc.node(node).children;
    let mut start = children.len();
    for (i, &child) in children.iter().enumerate().rev() {
        if let NodeKind::Property { key, value } = &doc.node(child).kind
            && let Some(change) = RegionState::from_marker(key, value.as_deref())
        {
            if !matches!(change, RegionState::Inserted { author: id, .. } if id == author) {
                break;
            }
            start = i + 1;
        }
    }
    run_text(doc, &children[start..])
}

fn collect_paragraph_joins(
    doc: &Document,
    container: NodeId,
    previous: &mut Option<NodeId>,
    reject_breaks: &HashSet<NodeId>,
    joins: &mut Vec<(NodeId, NodeId)>,
) {
    for &child in &doc.node(container).children {
        match block_tag(doc, child) {
            Some("deeper") => {
                // LyX stores depth on paragraphs within the same text inset.
                collect_paragraph_joins(doc, child, previous, reject_breaks, joins);
            }
            Some(tag) => {
                if tag == "layout"
                    && let Some(left) = previous.replace(child)
                    && reject_breaks.contains(&left)
                {
                    joins.push((left, child));
                }
                collect_paragraph_joins(doc, child, &mut None, reject_breaks, joins);
            }
            None => {}
        }
    }
}

fn join_paragraphs(doc: &mut Document, joins: Vec<(NodeId, NodeId)>) -> HashMap<NodeId, NodeId> {
    let language = get_header(doc)
        .and_then(|header| {
            doc.node(header)
                .children
                .iter()
                .find_map(|&child| match &doc.node(child).kind {
                    NodeKind::Property { key, value } if key == "language" => value.clone(),
                    _ => None,
                })
        })
        .unwrap_or_else(|| "english".into());
    let mut survivors = HashMap::with_capacity(joins.len());
    for (left, right) in joins {
        let survivor = survivors.get(&left).copied().unwrap_or(left);
        let mut boundary = Vec::new();
        if paragraph_break_change(doc, left).is_some() {
            boundary.push(alloc_prop(doc, "change_unchanged", None));
        }
        let mut styles = Vec::new();
        for &child in doc.node(left).children.iter().rev() {
            if let NodeKind::Property { key, value } = &doc.node(child).kind
                && is_inline_style_key(key)
                && !styles.iter().any(|(seen, _, _)| seen == key)
            {
                let reset = match key.as_str() {
                    "lang" => language.as_str(),
                    "color" => "inherit",
                    _ => "default",
                };
                styles.push((key.clone(), reset, value.as_deref() != Some(reset)));
            }
        }
        for (key, reset, needs_reset) in styles {
            if needs_reset {
                boundary.push(alloc_prop(doc, &key, Some(reset)));
            }
        }
        let moved: Vec<_> = doc
            .node(right)
            .children
            .iter()
            .copied()
            .filter(|&child| {
                !matches!(&doc.node(child).kind, NodeKind::Property { key, .. }
                if matches!(
                    key.as_str(),
                    "noindent" | "indent" | "indent-toggle" | "leftindent" | "start_of_appendix"
                        | "paragraph_spacing" | "align" | "labelwidthstring"
                ))
            })
            .collect();
        let children = &mut doc.node_mut(survivor).children;
        children.extend(boundary);
        children.extend(moved);
        survivors.insert(right, survivor);
    }
    remove_joined_paragraphs(doc, doc.root(), &survivors);
    survivors
}

fn remove_joined_paragraphs(
    doc: &mut Document,
    container: NodeId,
    joined: &HashMap<NodeId, NodeId>,
) -> bool {
    let mut children = std::mem::take(&mut doc.node_mut(container).children);
    let count = children.len();
    children.retain(|&child| {
        if joined.contains_key(&child) {
            return false;
        }
        if let Some(tag) = block_tag(doc, child) {
            let deeper = tag == "deeper";
            let removed = remove_joined_paragraphs(doc, child, joined);
            // The paragraph depth block may be empty after removing its last paragraph.
            if deeper
                && removed
                && !doc.node(child).children.iter().any(|&descendant| {
                    matches!(block_tag(doc, descendant), Some("layout" | "deeper"))
                })
            {
                return false;
            }
        }
        true
    });
    let removed = children.len() != count;
    doc.set_children(container, children);
    removed
}

// Arena IDs and saved lines differ after loading an undo file. Compare the
// reachable CST directly, stopping at the first changed node.
fn same_children(doc: &Document, a: &[NodeId], b: &[NodeId]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(&a, &b)| {
            let (left, right) = (doc.node(a), doc.node(b));
            left.kind == right.kind && same_children(doc, &left.children, &right.children)
        })
}

fn snapshot_undo(doc: &mut Document, env: &MutationEnv<'_>) -> Result<(), CliError> {
    let mut snapshot_failure =
        "No snapshot found for this file path and current content.".to_string();
    let current_hash = match hash_file(Path::new(env.file_path)) {
        Ok(h) => h,
        Err(_) => {
            return Err(CliError::new(
                "FILE_NOT_FOUND",
                format!("Could not read file: {}", env.file_path),
            ));
        }
    };
    if let Some(snapshot) =
        load_snapshot_for_file(doc, Path::new(env.file_path), &current_hash, env.state)
    {
        let mut restored_count = 0usize;
        let mut missing_count = 0usize;
        let mut restored = Vec::new();
        let header_path = get_header(doc).and_then(|h| find_node_path(doc, h));
        let mut sorted = snapshot.entries;
        let entries_len = sorted.len();
        sorted.sort_by_key(|e| e.path.len());
        for entry in sorted {
            let Some(target) = node_at_path(doc, &entry.path) else {
                missing_count += 1;
                continue;
            };
            let changed = !same_children(doc, &doc.node(target).children, &entry.children);
            doc.set_children(target, entry.children);
            if changed {
                restored_count += 1;
                let is_header = header_path.as_ref().is_some_and(|hp| hp == &entry.path);
                let label = if is_header {
                    "header".into()
                } else {
                    format!(
                        "restored [{}] \"{}\"",
                        entry
                            .path
                            .iter()
                            .map(|i| i.to_string())
                            .collect::<Vec<_>>()
                            .join("."),
                        brief_children_text(doc, &doc.node(target).children, 60)
                    )
                };
                restored.push((target, label));
            }
        }
        if restored_count > 0 {
            if missing_count > 0 {
                push_warning(format!(
                    "Restored {restored_count} of {entries_len} snapshot entries — the document structure changed since the snapshot. Verify with 'lq read {}'.",
                    env.file_path
                ));
            }
            let (new_text, lines) = serialize_for_save(doc, env.source_lines);
            if let Err(e) = std::fs::write(env.file_path, &new_text) {
                return Err(CliError::new(
                    "WRITE_ERROR",
                    format!(
                        "Failed to write file: {e}. Check the file path and write permissions."
                    ),
                ));
            }
            clear_snapshot_for_file(Path::new(env.file_path), &current_hash, env.state);
            warn_refresh_post(env.file_path, env.refresh);
            let changes: Vec<_> = restored
                .into_iter()
                .map(|(owner, label)| with_line(json!({ "label": label }), lines.line(owner)))
                .collect();
            print_json(json!({
                "undone_changes": restored_count,
                "changes": changes,
                "method": "snapshot",
            }));
            return Ok(());
        }
        snapshot_failure =
            "A snapshot was found, but the document structure changed before it could be restored."
                .into();
    }

    match std::fs::metadata(&env.state.undo) {
        Ok(metadata) if !metadata.is_dir() => {
            return Err(CliError::new(
                "UNDO_SNAPSHOT_UNAVAILABLE",
                format!(
                    "The undo path '{}' is not a directory. Remove or rename that file so lq can create a writable undo directory before the next edit.",
                    env.state.undo.display()
                ),
            ));
        }
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            return Err(CliError::new(
                "UNDO_SNAPSHOT_UNAVAILABLE",
                format!(
                    "Could not access the undo directory '{}': {error}. Check its permissions.",
                    env.state.undo.display()
                ),
            ));
        }
        _ => {}
    }
    if !has_tracked_changes(doc, &doc.node(doc.root()).children) {
        return Err(CliError::new(
            "UNDO_STALE",
            format!(
                "Nothing to undo. No snapshot found and no tracked changes to revert. Inspect changes with 'lq outline {} change' or restore an earlier copy in LyX.",
                env.file_path
            ),
        ));
    }
    Err(CliError::new(
        "UNDO_SNAPSHOT_UNAVAILABLE",
        format!(
            "{snapshot_failure} Possibly because a previous 'undo' already consumed the snapshot \
(snapshot undo is 1-level) or because the file was changed externally. \
To run replay undo on tracked changes, provide a selector: \
'lq undo <file> <selector> [<substring>]'. \
For a table row or column mark, find its grid_at with 'lq outline {} table' (or use 'inset[Tabular]'). \
Replay undo does not restore a paired set edit as one unit.",
            env.file_path
        ),
    ))
}
