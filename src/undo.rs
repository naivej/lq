//! Pre-mutation snapshots (Deno `undo.ts`). CLI `undo` command is S10.

use crate::ast::{Document, NodeId, NodeKind};
use crate::cache::{hash_text, node_from_json, node_to_json};
use crate::paths::{StatePaths, read_text_file};
use crate::serializer::{SavedLines, serialize_for_save};
use crate::tracked_changes::get_header;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SnapshotEntry {
    pub path: Vec<usize>,
    pub children: Vec<NodeId>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SnapshotFile {
    pub file_path: String,
    pub entries: Vec<SnapshotEntry>,
}

/// Deno `collectSnapshots` mode (`"self"` | `"parent"`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnapshotMode {
    /// Deno `"self"`: snapshot the matched block's own children.
    OnNode,
    /// Deno `"parent"`: snapshot the parent container (insert/untracked delete).
    OnParent,
}

fn snapshot_path(hash: &str, state: &StatePaths) -> PathBuf {
    state.undo.join(format!("{hash}.json"))
}

fn colliding_snapshot_path(hash: &str, file_path: &str, state: &StatePaths) -> PathBuf {
    let identity = snapshot_file_identity(file_path);
    state.undo.join(format!(
        "{hash}-{}.json",
        hash_text(&identity.to_string_lossy())
    ))
}

fn snapshot_file_identity(file_path: &str) -> PathBuf {
    fs::canonicalize(file_path).unwrap_or_else(|_| PathBuf::from(file_path))
}

fn same_snapshot_file(a: &str, b: &str) -> bool {
    snapshot_file_identity(a) == snapshot_file_identity(b)
}

fn is_block(doc: &Document, id: NodeId) -> bool {
    matches!(doc.node(id).kind, NodeKind::Block { .. })
}

/// Visit block descendants in preorder. The visitor returns true to stop.
fn walk_node_paths(
    doc: &Document,
    parent: NodeId,
    path: &mut Vec<usize>,
    visit: &mut impl FnMut(NodeId, &[usize]) -> bool,
) -> bool {
    for (i, &id) in doc.node(parent).children.iter().enumerate() {
        path.push(i);
        if visit(id, path) || (is_block(doc, id) && walk_node_paths(doc, id, path, visit)) {
            return true;
        }
        path.pop();
    }
    false
}

pub fn find_node_path(doc: &Document, target: NodeId) -> Option<Vec<usize>> {
    let mut found = None;
    walk_node_paths(doc, doc.root(), &mut Vec::new(), &mut |id, path| {
        if id == target {
            found = Some(path.to_vec());
        }
        found.is_some()
    });
    found
}

pub fn node_at_path(doc: &Document, path: &[usize]) -> Option<NodeId> {
    let mut current = doc.root();
    for &i in path {
        let next = *doc.node(current).children.get(i)?;
        if !is_block(doc, next) {
            return None;
        }
        current = next;
    }
    Some(current)
}

pub fn collect_snapshots(
    doc: &mut Document,
    nodes: &[NodeId],
    mode: SnapshotMode,
) -> Vec<SnapshotEntry> {
    let header = get_header(doc);
    let mut remaining: HashSet<_> = nodes.iter().copied().chain(header).collect();
    let mut paths = HashMap::with_capacity(remaining.len());
    if !remaining.is_empty() {
        walk_node_paths(doc, doc.root(), &mut Vec::new(), &mut |id, path| {
            if remaining.remove(&id) {
                paths.insert(id, path.to_vec());
            }
            remaining.is_empty()
        });
    }

    let mut entries = Vec::new();
    let mut seen = HashSet::new();
    let targets = nodes
        .iter()
        .map(|&node| (node, mode))
        .chain(header.map(|node| (node, SnapshotMode::OnNode)));
    for (node, mode) in targets {
        let Some(mut path) = paths.get(&node).map(Vec::as_slice) else {
            continue;
        };
        if mode == SnapshotMode::OnParent || !is_block(doc, node) {
            path = &path[..path.len() - 1];
        }
        if !seen.insert(path) {
            continue;
        }
        let Some(target) = node_at_path(doc, path) else {
            continue;
        };
        let kids = doc.node(target).children.clone();
        let children = kids.into_iter().map(|c| doc.clone_subtree(c)).collect();
        entries.push(SnapshotEntry {
            path: path.to_vec(),
            children,
        });
    }
    entries
}

fn resolve_file_path(file_path: &Path) -> String {
    std::path::absolute(file_path)
        .unwrap_or_else(|_| {
            std::env::current_dir()
                .map(|cwd| cwd.join(file_path))
                .unwrap_or_else(|_| file_path.to_path_buf())
        })
        .to_string_lossy()
        .into_owned()
}

fn entries_to_json(doc: &Document, entries: &[SnapshotEntry]) -> Value {
    Value::Array(
        entries
            .iter()
            .map(|e| {
                json!({
                    "path": e.path,
                    "children": e.children.iter().map(|&id| node_to_json(doc, id)).collect::<Vec<_>>(),
                })
            })
            .collect(),
    )
}

fn entries_from_json(doc: &mut Document, value: &Value) -> Option<Vec<SnapshotEntry>> {
    let arr = value.as_array()?;
    let mut entries = Vec::new();
    for e in arr {
        let path_val = e.get("path")?.as_array()?;
        let mut path = Vec::new();
        for p in path_val {
            path.push(p.as_u64()? as usize);
        }
        let children_val = e.get("children")?.as_array()?;
        let mut children = Vec::new();
        for c in children_val {
            children.push(node_from_json(doc, c)?);
        }
        entries.push(SnapshotEntry { path, children });
    }
    Some(entries)
}

pub fn save_snapshot(
    doc: &Document,
    file_path: &Path,
    entries: &[SnapshotEntry],
    post_hash: &str,
    state: &StatePaths,
) -> std::io::Result<()> {
    save_snapshot_inner(doc, file_path, entries, post_hash, state)
}

fn save_snapshot_inner(
    doc: &Document,
    file_path: &Path,
    entries: &[SnapshotEntry],
    post_hash: &str,
    state: &StatePaths,
) -> std::io::Result<()> {
    fs::create_dir_all(&state.undo)?;
    let resolved = resolve_file_path(file_path);
    for ent in fs::read_dir(&state.undo)? {
        let ent = ent?;
        let path = ent.path();
        if !ent.file_type()?.is_file() {
            continue;
        }
        if path.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        match read_text_file(&path) {
            Ok(json) => match serde_json::from_str::<Value>(&json) {
                Ok(existing)
                    if existing
                        .get("filePath")
                        .and_then(Value::as_str)
                        .is_some_and(|owner| same_snapshot_file(owner, &resolved)) =>
                {
                    let _ = fs::remove_file(&path);
                }
                Ok(_) => {}
                Err(_) => {
                    let _ = fs::remove_file(&path);
                }
            },
            Err(_) => {
                let _ = fs::remove_file(&path);
            }
        }
    }

    let snapshot = json!({
        "filePath": resolved,
        "entries": entries_to_json(doc, entries),
    });
    let dest = snapshot_path(post_hash, state);
    // Keep the most recent hash-only lookup while retaining other files' undo.
    if let Some(existing) = read_snapshot_value(&dest)
        && let Some(other_path) = existing.get("filePath").and_then(Value::as_str)
        && !same_snapshot_file(other_path, &resolved)
    {
        fs::rename(&dest, colliding_snapshot_path(post_hash, other_path, state))?;
    }
    let tmp = dest.with_extension("json.tmp");
    fs::write(
        &tmp,
        serde_json::to_string(&snapshot).map_err(std::io::Error::other)?,
    )?;
    if dest.exists() {
        let _ = fs::remove_file(&dest);
    }
    fs::rename(&tmp, &dest)?;
    Ok(())
}

pub fn load_snapshot(
    doc: &mut Document,
    file_hash: &str,
    state: &StatePaths,
) -> Option<SnapshotFile> {
    let value = read_snapshot_value(&snapshot_path(file_hash, state))?;
    snapshot_from_value(doc, &value)
}

fn read_snapshot_value(path: &Path) -> Option<Value> {
    let json = read_text_file(path).ok()?;
    serde_json::from_str(&json).ok()
}

fn snapshot_from_value(doc: &mut Document, value: &Value) -> Option<SnapshotFile> {
    let file_path = value.get("filePath")?.as_str()?.to_string();
    let entries_val = value.get("entries")?;
    if !entries_val.is_array() {
        return None;
    }
    let entries = entries_from_json(doc, entries_val)?;
    Some(SnapshotFile { file_path, entries })
}

pub(crate) fn load_snapshot_for_file(
    doc: &mut Document,
    file_path: &Path,
    file_hash: &str,
    state: &StatePaths,
) -> Option<SnapshotFile> {
    let resolved = resolve_file_path(file_path);
    for path in [
        snapshot_path(file_hash, state),
        colliding_snapshot_path(file_hash, &resolved, state),
    ] {
        let Some(value) = read_snapshot_value(&path) else {
            continue;
        };
        if value
            .get("filePath")
            .and_then(Value::as_str)
            .is_some_and(|owner| same_snapshot_file(owner, &resolved))
        {
            return snapshot_from_value(doc, &value);
        }
    }
    None
}

pub fn clear_snapshot(file_hash: &str, state: &StatePaths) {
    let _ = fs::remove_file(snapshot_path(file_hash, state));
}

pub(crate) fn clear_snapshot_for_file(file_path: &Path, file_hash: &str, state: &StatePaths) {
    let resolved = resolve_file_path(file_path);
    for path in [
        snapshot_path(file_hash, state),
        colliding_snapshot_path(file_hash, &resolved, state),
    ] {
        if read_snapshot_value(&path).is_some_and(|value| {
            value
                .get("filePath")
                .and_then(Value::as_str)
                .is_some_and(|owner| same_snapshot_file(owner, &resolved))
        }) {
            let _ = fs::remove_file(path);
        }
    }
}

pub struct CommitResult {
    pub snapshot_ok: bool,
}

pub fn commit_mutation(
    doc: &Document,
    file_path: &Path,
    pre_snapshots: &[SnapshotEntry],
    state: &StatePaths,
) -> std::io::Result<CommitResult> {
    commit_mutation_with_lines(doc, file_path, pre_snapshots, state, false)
        .map(|(result, _)| result)
}

pub(crate) fn commit_mutation_with_lines(
    doc: &Document,
    file_path: &Path,
    pre_snapshots: &[SnapshotEntry],
    state: &StatePaths,
    source_lines: bool,
) -> std::io::Result<(CommitResult, SavedLines)> {
    let (new_file_text, lines) = serialize_for_save(doc, source_lines);
    let post_hash = hash_text(&new_file_text);
    let snapshot_ok = save_snapshot(doc, file_path, pre_snapshots, &post_hash, state).is_ok();
    fs::write(file_path, new_file_text)?;
    Ok((CommitResult { snapshot_ok }, lines))
}
