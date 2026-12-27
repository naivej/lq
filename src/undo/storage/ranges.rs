//! The post-save hash already names the untouched parts of a sibling list.
//! Store disjoint replacement ranges in that revision's coordinates. The
//! old format uses an array, so an old reader rejects this object as a
//! whole instead of replacing an entire paragraph with a partial list.

use super::{Children, Document, NodeId, RawValue, SnapshotEntry, Syntax, restore};
use crate::undo::node_at_path;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Ranges<T> {
    count: usize,
    edits: Vec<Edit<T>>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Edit<T> {
    start: usize,
    end: usize,
    restore: T,
}

/// The same block may still contain a changed footnote, cell or caption.
fn unchanged(doc: &Document, id: NodeId) -> bool {
    let now = doc.view(id);
    now == doc.before_edit(id) && now.children.iter().all(|&child| unchanged(doc, child))
}

pub(super) fn compact<'a>(
    doc: &'a Document,
    entry: &'a SnapshotEntry,
) -> Option<Ranges<Children<'a>>> {
    let old = &entry.children;
    // Keep small arrays and arbitrary library snapshots self-contained.
    if old.len() < 3 || !doc.has_checkpoint() || !old.is_sorted_by_key(|id| id.index()) {
        return None;
    }
    let new = doc.children(node_at_path(doc, &entry.path)?);
    let last = old.last()?.index();
    let mut edits = Vec::new();
    let mut next = 0;
    let mut kept = 0;
    let (mut from, mut start) = (0, 0);
    // The parser allocated siblings in document order. Inserted nodes
    // follow the entire input. Keep only an ordered subsequence of the
    // original IDs, so a move can always be undone as a remove and insert.
    for (at, &id) in new.iter().enumerate() {
        if id.index() <= last {
            while next < old.len() && old[next].index() < id.index() {
                next += 1;
            }
            if old.get(next) == Some(&id) && unchanged(doc, id) {
                if at > start || next > from {
                    edits.push(Edit {
                        start,
                        end: at,
                        restore: Children(doc, &old[from..next]),
                    });
                }
                kept += 1;
                next += 1;
                from = next;
                start = at + 1;
                continue;
            }
        }
        // Physical line breaks in an edited field can change the number
        // of siblings on reload. Keep the complete list in that case.
        if match doc.kind(id) {
            Syntax::Text(text) => text.contains('\n'),
            Syntax::Property {
                value: Some(value), ..
            } => value.contains('\n'),
            _ => false,
        } {
            return None;
        }
    }
    if kept < 2 {
        return None;
    }
    if start < new.len() || from < old.len() {
        edits.push(Edit {
            start,
            end: new.len(),
            restore: Children(doc, &old[from..]),
        });
    }
    Some(Ranges {
        count: new.len(),
        edits,
    })
}

/// The CLI consumes these children immediately. The library returns a
/// detached tree, so callers can modify either copy independently.
pub(super) fn expand(
    doc: &mut Document,
    path: &[usize],
    saved: &RawValue,
    detach: bool,
) -> Option<Vec<NodeId>> {
    let ranges: Ranges<&RawValue> = serde_json::from_str(saved.get()).ok()?;
    let owner = node_at_path(doc, path)?;
    let count = doc.children(owner).len();
    if count != ranges.count {
        return None;
    }
    let mut ids = Vec::with_capacity(count);
    let mut next = 0;
    for (i, edit) in ranges.edits.into_iter().enumerate() {
        if (i > 0 && edit.start <= next) || edit.start > edit.end || edit.end > count {
            return None;
        }
        retain(doc, owner, next..edit.start, detach, &mut ids);
        let previous = restore(doc, edit.restore, path.len())?;
        if edit.start == edit.end && previous.is_empty() {
            return None;
        }
        ids.extend(previous);
        next = edit.end;
    }
    retain(doc, owner, next..count, detach, &mut ids);
    Some(ids)
}

fn retain(
    doc: &mut Document,
    owner: NodeId,
    range: std::ops::Range<usize>,
    detach: bool,
    ids: &mut Vec<NodeId>,
) {
    let start = ids.len();
    ids.extend_from_slice(&doc.children(owner)[range]);
    if detach {
        for id in &mut ids[start..] {
            *id = doc.clone_subtree(*id);
        }
    }
}
