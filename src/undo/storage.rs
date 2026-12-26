//! The on-disk snapshot is independent of arena IDs and source lines.
//! Write directly from the pre-edit tree. Read into typed nodes before
//! allocating any of them in the document, so invalid input has no effect.
use super::{SnapshotEntry, SnapshotFile};
use crate::annotated::OutputNode;
use crate::ast::{Document, NodeId, NodeKind};
use serde::{Deserialize, Serialize, Serializer};
use std::fs::File;
use std::io::{self, BufRead, BufReader, BufWriter, Write};
use std::path::Path;

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FileData<P, E> {
    file_path: P,
    entries: E,
}

#[derive(Serialize, Deserialize)]
struct Entry<P, C> {
    path: P,
    children: C,
}

struct Children<'a>(&'a Document, &'a [NodeId]);

impl Serialize for Children<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.1.iter().map(|&id| {
            let node = self.0.before_edit(id);
            OutputNode {
                kind: node.kind.syntax(),
                line: None,
                region: None,
                children: Children(self.0, &node.children),
            }
        }))
    }
}

pub(super) fn write(
    path: &Path,
    file_path: &str,
    doc: &Document,
    entries: &[SnapshotEntry],
) -> io::Result<()> {
    let entries: Vec<_> = entries
        .iter()
        .map(|entry| Entry {
            path: &entry.path,
            children: Children(doc, &entry.children),
        })
        .collect();
    let mut writer = BufWriter::with_capacity(64 * 1024, File::create(path)?);
    serde_json::to_writer(&mut writer, &FileData { file_path, entries })
        .map_err(io::Error::other)?;
    writer.flush()
}

/// Pruning and collision checks need only the owner. New snapshots put
/// filePath first so unrelated documents' change trees need not be read.
#[derive(Deserialize)]
struct Owner {
    #[serde(rename = "filePath")]
    path: String,
}

pub(super) fn owner(path: &Path) -> io::Result<String> {
    let mut reader = BufReader::new(File::open(path)?);
    if let Some(rest) = reader.fill_buf()?.strip_prefix(br#"{"filePath":"#) {
        let mut field = serde_json::Deserializer::from_slice(rest).into_iter::<String>();
        if let Some(Ok(owner)) = field.next()
            && rest[field.byte_offset()..].starts_with(br#","entries":"#)
        {
            return Ok(owner);
        }
    }
    // Legacy JSON has entries first. fill_buf did not consume any input.
    serde_json::from_reader::<_, Owner>(reader)
        .map(|entry| entry.path)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum StoredNode {
    Document {
        children: Vec<Self>,
    },
    Block {
        tag: String,
        args: Option<String>,
        #[serde(rename = "isBeginVariant")]
        is_begin_variant: bool,
        #[serde(default)]
        children: Vec<Self>,
    },
    Property {
        key: String,
        value: Option<String>,
    },
    Text {
        text: String,
    },
}

impl StoredNode {
    fn restore(self, doc: &mut Document) -> NodeId {
        let (kind, children) = match self {
            Self::Document { children } => (NodeKind::Document, children),
            Self::Block {
                tag,
                args,
                is_begin_variant,
                children,
            } => (
                NodeKind::Block {
                    tag,
                    args,
                    is_begin_variant,
                },
                children,
            ),
            Self::Property { key, value } => return doc.alloc(NodeKind::Property { key, value }),
            Self::Text { text } => return doc.alloc(NodeKind::Text { text }),
        };
        let id = doc.alloc(kind);
        for child in children {
            let child = child.restore(doc);
            doc.push_child(id, child);
        }
        id
    }
}

pub(super) fn read(
    doc: &mut Document,
    path: &Path,
    expected: Option<&str>,
) -> Option<SnapshotFile> {
    type Data = FileData<String, Vec<Entry<Vec<usize>, Vec<StoredNode>>>>;
    let bytes = std::fs::read(path).ok()?;
    let saved: Data = serde_json::from_slice(&bytes).ok()?;
    drop(bytes);
    if expected.is_some_and(|file| !super::same_snapshot_file(&saved.file_path, file)) {
        return None;
    }
    let entries = saved
        .entries
        .into_iter()
        .map(|entry| SnapshotEntry {
            path: entry.path,
            children: entry
                .children
                .into_iter()
                .map(|node| node.restore(doc))
                .collect(),
        })
        .collect();
    Some(SnapshotFile {
        file_path: saved.file_path,
        entries,
    })
}
