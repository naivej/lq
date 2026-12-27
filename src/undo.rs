//! Pre-mutation snapshots (Deno `undo.ts`). CLI `undo` command is S10.

use crate::ast::{Document, NodeId, Syntax};
use crate::cache::hash_text;
use crate::paths::StatePaths;
use crate::serializer::{Save, SavedLines};
use crate::tracked_changes::get_header;
mod storage;
#[cfg(test)]
mod tests;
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
    a == b || snapshot_file_identity(a) == snapshot_file_identity(b)
}

fn is_block(doc: &Document, id: NodeId) -> bool {
    matches!(doc.kind(id), Syntax::Block { .. })
}

/// Visit block descendants in preorder. The visitor returns true to stop.
fn walk_node_paths(
    doc: &Document,
    parent: NodeId,
    path: &mut Vec<usize>,
    visit: &mut impl FnMut(NodeId, &[usize]) -> bool,
) -> bool {
    for (i, &id) in doc.children(parent).iter().enumerate() {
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
        let next = *doc.children(current).get(i)?;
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
    // Library callers can keep multiple independent snapshots indefinitely.
    let mut entries = snapshot_entries(doc, nodes, mode, Coverage::All, doc.node_count());
    for entry in &mut entries {
        for child in &mut entry.children {
            *child = doc.clone_subtree(*child);
        }
    }
    entries
}

/// Each CLI operation commits once or drops its document on error. Keep
/// the IDs of the original children and share unmodified descendants.
pub(crate) fn begin_snapshots(
    doc: &mut Document,
    nodes: &[NodeId],
    mode: SnapshotMode,
) -> Vec<SnapshotEntry> {
    Checkpoint::begin(doc).snapshots(doc, nodes, mode)
}

/// A search can identify its actual targets only after rewriting their
/// content. Keep the original tree addressable until that list is known.
pub(crate) struct Checkpoint {
    nodes: usize,
}

impl Checkpoint {
    pub(crate) fn begin(doc: &mut Document) -> Self {
        doc.begin_edit();
        Self {
            nodes: doc.node_count(),
        }
    }

    pub(crate) fn snapshots(
        self,
        doc: &Document,
        targets: &[NodeId],
        mode: SnapshotMode,
    ) -> Vec<SnapshotEntry> {
        snapshot_entries(doc, targets, mode, Coverage::Outermost, self.nodes)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Coverage {
    All,
    Outermost,
}

/// A serialized parent already contains every descendant. During a CLI
/// edit keep only the outermost paths. Library callers can also request
/// individual children and restore their snapshots independently.
struct Plan {
    mode: SnapshotMode,
    coverage: Coverage,
    header: Option<NodeId>,
    targets: Vec<usize>,
    entries: Vec<(usize, SnapshotEntry)>,
}

impl Plan {
    fn collect(&mut self, doc: &Document, parent: NodeId, path: &mut Vec<usize>, mut rank: usize) {
        let children = match self.coverage {
            Coverage::All => doc.children(parent),
            Coverage::Outermost => doc.before_edit(parent).children,
        };
        let start = self.entries.len();
        for (pos, &id) in children.iter().enumerate() {
            // A library document can share children. Only the first
            // occurrence of a target participates, as in find_node_path.
            let first = std::mem::replace(&mut self.targets[id.index()], usize::MAX);
            let block = match self.coverage {
                Coverage::All => is_block(doc, id),
                Coverage::Outermost => matches!(doc.before_edit(id).kind, Syntax::Block { .. }),
            };
            let mut own = if self.mode == SnapshotMode::OnParent || !block {
                rank = rank.min(first);
                usize::MAX
            } else {
                first
            };
            if self.header == Some(id) {
                self.header = None;
                // The implicit header follows all explicit targets.
                own = own.min(usize::MAX - 1);
            }
            if block && (self.coverage == Coverage::All || rank == usize::MAX) {
                path.push(pos);
                self.collect(doc, id, path, own);
                path.pop();
            }
        }
        if rank != usize::MAX {
            if self.coverage == Coverage::Outermost {
                // A later sibling may have selected this container after
                // some of its descendants were already collected.
                self.entries.truncate(start);
            }
            self.entries.push((
                rank,
                SnapshotEntry {
                    path: path.clone(),
                    children: children.to_vec(),
                },
            ));
        }
    }
}

fn snapshot_entries(
    doc: &Document,
    nodes: &[NodeId],
    mode: SnapshotMode,
    coverage: Coverage,
    count: usize,
) -> Vec<SnapshotEntry> {
    let mut targets = vec![usize::MAX; count];
    for (order, &id) in nodes.iter().enumerate().rev() {
        if let Some(rank) = targets.get_mut(id.index()) {
            *rank = order;
        }
    }
    let mut plan = Plan {
        mode,
        coverage,
        header: get_header(doc),
        targets,
        entries: Vec::new(),
    };
    plan.collect(doc, doc.root(), &mut Vec::new(), usize::MAX);
    plan.entries.sort_unstable_by_key(|(rank, _)| *rank);
    plan.entries.into_iter().map(|(_, entry)| entry).collect()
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

// Different documents can have identical post-edit bytes. Updating the
// shared hash and moving its old owner to a private slot is one operation.
// Do not hold this lock while serializing either document or its undo data.
fn lock_snapshots(state: &StatePaths) -> std::io::Result<fs::File> {
    let file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(state.undo.join(".lock"))?;
    file.lock()?;
    Ok(file)
}

pub fn save_snapshot(
    doc: &Document,
    file_path: &Path,
    entries: &[SnapshotEntry],
    post_hash: &str,
    state: &StatePaths,
) -> std::io::Result<()> {
    PendingSnapshot::prepare(doc, file_path, entries, state)?.publish(post_hash, None, state)
}

// Prepare the undo data while the original document is still intact. Do
// not publish it or retire the last successful edit until the save succeeds.
struct PendingSnapshot {
    temp: PathBuf,
    resolved: String,
}

impl Drop for PendingSnapshot {
    fn drop(&mut self) {
        if !self.temp.as_os_str().is_empty() {
            let _ = fs::remove_file(&self.temp);
        }
    }
}

impl PendingSnapshot {
    fn prepare(
        doc: &Document,
        file_path: &Path,
        entries: &[SnapshotEntry],
        state: &StatePaths,
    ) -> std::io::Result<Self> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        fs::create_dir_all(&state.undo)?;
        let (temp, output) = loop {
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = state
                .undo
                .join(format!("snapshot.{}.{n}.tmp", std::process::id()));
            match fs::File::create_new(&path) {
                Ok(file) => break (path, file),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        };
        let pending = Self {
            temp,
            resolved: resolve_file_path(file_path),
        };
        storage::write(output, &pending.resolved, doc, entries)?;
        Ok(pending)
    }

    fn publish(
        mut self,
        post_hash: &str,
        before: Option<&str>,
        state: &StatePaths,
    ) -> std::io::Result<()> {
        let _lock = lock_snapshots(state)?;
        let dest = snapshot_path(post_hash, state);
        let previous = previous_snapshots(&self.resolved, before, state)?;

        if let Ok(owner) = storage::owner(&dest)
            && !same_snapshot_file(&owner, &self.resolved)
        {
            fs::rename(&dest, colliding_snapshot_path(post_hash, &owner, state))?;
        }
        fs::rename(&self.temp, &dest)?;
        self.temp.clear();
        for path in previous {
            if path != dest {
                let _ = fs::remove_file(path);
            }
        }
        Ok(())
    }
}

// One-level undo means the pre-edit bytes identify the only snapshot to
// prune on a consecutive save. Recheck its owner, including the alternate
// slot for a different document with the same content. An external change
// or old state may require searching by file instead.
fn previous_snapshots(
    file: &str,
    before: Option<&str>,
    state: &StatePaths,
) -> std::io::Result<Vec<PathBuf>> {
    let owns =
        |path: &Path| storage::owner(path).is_ok_and(|owner| same_snapshot_file(&owner, file));
    if let Some(hash) = before {
        for path in snapshot_candidates(hash, file, state) {
            if path.symlink_metadata().is_ok_and(|m| m.is_file()) && owns(&path) {
                return Ok(vec![path]);
            }
        }
    }
    let mut previous = Vec::new();
    for ent in fs::read_dir(&state.undo)? {
        let ent = ent?;
        let path = ent.path();
        if path.extension().is_some_and(|s| s == "json")
            && ent.file_type()?.is_file()
            && owns(&path)
        {
            previous.push(path);
        }
    }
    Ok(previous)
}

fn snapshot_candidates(hash: &str, file: &str, state: &StatePaths) -> [PathBuf; 2] {
    [
        snapshot_path(hash, state),
        colliding_snapshot_path(hash, file, state),
    ]
}

pub fn load_snapshot(
    doc: &mut Document,
    file_hash: &str,
    state: &StatePaths,
) -> Option<SnapshotFile> {
    storage::read(doc, &snapshot_path(file_hash, state), file_hash, None)
}

pub(crate) fn load_snapshot_for_file(
    doc: &mut Document,
    file_path: &Path,
    file_hash: &str,
    state: &StatePaths,
) -> Option<SnapshotFile> {
    let resolved = resolve_file_path(file_path);
    for path in snapshot_candidates(file_hash, &resolved, state) {
        if let Some(snapshot) = storage::read(doc, &path, file_hash, Some(&resolved)) {
            return Some(snapshot);
        }
    }
    None
}

pub fn clear_snapshot(file_hash: &str, state: &StatePaths) {
    if let Ok(_lock) = lock_snapshots(state) {
        let _ = fs::remove_file(snapshot_path(file_hash, state));
    }
}

pub(crate) fn clear_snapshot_for_file(file_path: &Path, file_hash: &str, state: &StatePaths) {
    let Ok(_lock) = lock_snapshots(state) else {
        return;
    };
    let resolved = resolve_file_path(file_path);
    for path in snapshot_candidates(file_hash, &resolved, state) {
        if storage::owner(&path).is_ok_and(|owner| same_snapshot_file(&owner, &resolved)) {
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
    commit_mutation_with_lines(doc, file_path, pre_snapshots, state, false, None)
        .map(|(result, _)| result)
}

pub(crate) fn commit_mutation_with_lines(
    doc: &Document,
    file_path: &Path,
    pre_snapshots: &[SnapshotEntry],
    state: &StatePaths,
    source_lines: bool,
    before: Option<&str>,
) -> std::io::Result<(CommitResult, SavedLines)> {
    let revision = Save::prepare(doc, source_lines)?;
    let pending = PendingSnapshot::prepare(doc, file_path, pre_snapshots, state).ok();
    let (lines, hash) = revision.write(file_path, pending.is_some())?;
    let snapshot_ok = pending.zip(hash).is_some_and(|(snapshot, hash)| {
        // Retrying the same edit can leave the file byte-identical.
        // Keep the last useful snapshot, including its original owner.
        before == Some(hash.as_str()) || snapshot.publish(&hash, before, state).is_ok()
    });
    Ok((CommitResult { snapshot_ok }, lines))
}
