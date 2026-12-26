//! The on-disk snapshot is independent of arena IDs and source lines.
//! Write directly from the pre-edit tree and restore detached nodes into
//! the document only for a complete snapshot of the expected file.
use super::{SnapshotEntry, SnapshotFile};
use crate::annotated::OutputNode;
use crate::ast::{Document, NodeId, NodeKind};
use serde::{Deserialize, Serialize, Serializer};
use serde_json::value::RawValue;
use std::fs::File;
use std::io::{self, BufRead, BufReader, BufWriter, Seek, SeekFrom, Write};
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
    output: File,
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
    let mut writer = BufWriter::with_capacity(64 * 1024, output);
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
    let first = reader.fill_buf()?;
    if let Some(rest) = first.strip_prefix(br#"{"filePath":"#) {
        let mut field = serde_json::Deserializer::from_slice(rest).into_iter::<String>();
        if let Some(Ok(owner)) = field.next()
            && rest[field.byte_offset()..].starts_with(br#","entries":"#)
        {
            return Ok(owner);
        }
    } else if first.starts_with(br#"{"entries":["#) {
        // Older versions wrote compact JSON with filePath last. Reading
        // every entry under the undo lock can stall unrelated documents.
        let size = first.len() as i64;
        if first.len() == reader.capacity() {
            reader.seek(SeekFrom::End(-size))?;
        }
        if let Some(owner) = legacy_owner(reader.fill_buf()?) {
            return Ok(owner);
        }
        reader.rewind()?;
    }
    // Fall back to a streaming read for other field orders, whitespace,
    // or a path too long to fit into a single buffer.
    serde_json::from_reader::<_, Owner>(reader)
        .map(|entry| entry.path)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

fn legacy_owner(tail: &[u8]) -> Option<String> {
    // Quotes in paragraph text and file names are escaped. Require the
    // entire final value to be a string followed by the outermost brace.
    const END: &[u8] = br#"],"filePath":"#;
    let object = tail.strip_suffix(b"}")?;
    let field = object.windows(END.len()).rposition(|s| s == END)?;
    serde_json::from_slice(&object[field + END.len()..]).ok()
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Document,
    Block,
    Property,
    Text,
}

// Adjacent levels of a LyX box are separated by four JSON containers.
// Borrow each child array from the input. serde_json skips a RawValue
// iteratively, so its recursion budget never limits the LyX tree.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredNode<'a> {
    #[serde(rename = "type")]
    kind: Kind,
    tag: Option<String>,
    args: Option<String>,
    is_begin_variant: Option<bool>,
    key: Option<String>,
    value: Option<String>,
    text: Option<String>,
    #[serde(borrow, default, deserialize_with = "present_children")]
    children: Option<&'a RawValue>,
}

// A legacy block may omit children. An explicit null, number or other
// non-array value is malformed and must fail validation in restore.
fn present_children<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<&'de RawValue>, D::Error> {
    Deserialize::deserialize(deserializer).map(Some)
}

impl StoredNode<'_> {
    fn kind(self) -> Option<NodeKind> {
        Some(match self.kind {
            Kind::Document => {
                self.children?;
                NodeKind::Document
            }
            Kind::Block => NodeKind::Block {
                tag: self.tag?,
                args: self.args,
                is_begin_variant: self.is_begin_variant?,
            },
            Kind::Property => NodeKind::Property {
                key: self.key?,
                value: self.value,
            },
            Kind::Text => NodeKind::Text { text: self.text? },
        })
    }
}

fn restore(doc: &mut Document, children: &RawValue, depth: usize) -> Option<Vec<NodeId>> {
    if depth > crate::parser::MAX_BLOCK_DEPTH {
        return None;
    }
    let rows: Vec<StoredNode<'_>> = serde_json::from_str(children.get()).ok()?;
    let mut ids = Vec::with_capacity(rows.len());
    for row in rows {
        let nested = row.children;
        let kind = row.kind()?;
        let block = matches!(kind, NodeKind::Document | NodeKind::Block { .. });
        if block && depth == crate::parser::MAX_BLOCK_DEPTH {
            return None;
        }
        let id = doc.alloc(kind);
        if let Some(nested) = nested.filter(|_| block) {
            let contents = restore(doc, nested, depth + 1)?;
            doc.set_children(id, contents);
        }
        ids.push(id);
    }
    Some(ids)
}

pub(super) fn read(
    doc: &mut Document,
    path: &Path,
    expected: Option<&str>,
) -> Option<SnapshotFile> {
    let bytes = std::fs::read(path).ok()?;
    let saved: FileData<String, Vec<Entry<Vec<usize>, &RawValue>>> =
        serde_json::from_slice(&bytes).ok()?;
    if expected.is_some_and(|file| !super::same_snapshot_file(&saved.file_path, file)) {
        return None;
    }
    // Only append detached nodes. Incomplete or corrupt snapshots must
    // leave no changes behind, even if the last entry fails validation.
    let checkpoint = doc.node_count();
    let mut entries = Vec::with_capacity(saved.entries.len());
    for entry in saved.entries {
        let Some(children) = restore(doc, entry.children, entry.path.len()) else {
            doc.discard_appended_nodes(checkpoint);
            return None;
        };
        entries.push(SnapshotEntry {
            path: entry.path,
            children,
        });
    }
    Some(SnapshotFile {
        file_path: saved.file_path,
        entries,
    })
}
