//! The on-disk snapshot is independent of arena IDs and source lines.
//! Write directly from the pre-edit tree and restore detached nodes into
//! the document only for a complete snapshot of the expected file.
mod ranges;

use super::{SnapshotEntry, SnapshotFile};
use crate::annotated::{OutputNode, Sequence};
use crate::ast::{Document, NodeId, Syntax};
use serde::de::{Error as _, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::value::RawValue;
use std::borrow::Cow;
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
                kind: node.kind,
                line: None,
                region: None,
                children: Children(self.0, node.children),
            }
        }))
    }
}

#[derive(Serialize)]
#[serde(untagged)]
enum Contents<'a> {
    All(Children<'a>),
    Ranges(ranges::Ranges<Children<'a>>),
}

pub(super) fn write(
    output: File,
    file_path: &str,
    doc: &Document,
    entries: &[SnapshotEntry],
) -> io::Result<()> {
    let entries = Sequence(|| {
        entries.iter().map(|entry| Entry {
            path: &entry.path,
            children: ranges::compact(doc, entry)
                .map(Contents::Ranges)
                .unwrap_or_else(|| Contents::All(Children(doc, &entry.children))),
        })
    });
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

// Most saved fields are slices of the JSON input. Only escaped strings
// need their own decoded buffer.
#[derive(Deserialize)]
struct Field<'a>(#[serde(borrow)] Cow<'a, str>);

impl Field<'_> {
    fn text(&self) -> &str {
        &self.0
    }
}

// Adjacent levels of a LyX box are separated by four JSON containers.
// Borrow each child array from the input. serde_json skips a RawValue
// iteratively, so its recursion budget never limits the LyX tree.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredNode<'a> {
    #[serde(rename = "type")]
    kind: Kind,
    tag: Option<Field<'a>>,
    args: Option<Field<'a>>,
    is_begin_variant: Option<bool>,
    key: Option<Field<'a>>,
    value: Option<Field<'a>>,
    text: Option<Field<'a>>,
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
    fn kind(&self) -> Option<Syntax<'_>> {
        Some(match self.kind {
            Kind::Document => {
                self.children?;
                Syntax::Document
            }
            Kind::Block => Syntax::Block {
                tag: self.tag.as_ref()?.text(),
                args: self.args.as_ref().map(Field::text),
                is_begin_variant: self.is_begin_variant?,
            },
            Kind::Property => Syntax::Property {
                key: self.key.as_ref()?.text(),
                value: self.value.as_ref().map(Field::text),
            },
            Kind::Text => Syntax::Text(self.text.as_ref()?.text()),
        })
    }
}

// Keep the sibling list as IDs from the outset. Queue nested arrays as
// borrowed slices so neither a long paragraph nor a deep stack of boxes
// requires an intermediate tree of decoded strings.
struct Restore<'a, 'de> {
    doc: &'a mut Document,
    pending: &'a mut Vec<(NodeId, &'de RawValue, usize)>,
    depth: usize,
}

impl<'de> Visitor<'de> for Restore<'_, 'de> {
    type Value = Vec<NodeId>;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("an array of saved LyX nodes")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut input: A) -> Result<Self::Value, A::Error> {
        let mut ids = Vec::new();
        while let Some(row) = input.next_element::<StoredNode<'de>>()? {
            let kind = row
                .kind()
                .ok_or_else(|| A::Error::custom("incomplete snapshot node"))?;
            let id = self.doc.alloc_syntax(kind);
            if matches!(kind, Syntax::Document | Syntax::Block { .. }) {
                if self.depth == crate::parser::MAX_BLOCK_DEPTH {
                    return Err(A::Error::custom(
                        "snapshot nesting exceeds the LyX document limit",
                    ));
                }
                if let Some(nested) = row.children {
                    self.pending.push((id, nested, self.depth + 1));
                }
            }
            ids.push(id);
        }
        Ok(ids)
    }
}

fn restore(doc: &mut Document, children: &RawValue, depth: usize) -> Option<Vec<NodeId>> {
    if depth > crate::parser::MAX_BLOCK_DEPTH {
        return None;
    }
    let mut pending = Vec::new();
    let roots = serde_json::Deserializer::from_str(children.get())
        .deserialize_seq(Restore {
            doc,
            pending: &mut pending,
            depth,
        })
        .ok()?;
    while let Some((parent, children, depth)) = pending.pop() {
        let ids = serde_json::Deserializer::from_str(children.get())
            .deserialize_seq(Restore {
                doc,
                pending: &mut pending,
                depth,
            })
            .ok()?;
        doc.set_children(parent, ids);
    }
    Some(roots)
}

pub(super) fn read(
    doc: &mut Document,
    path: &Path,
    file_hash: &str,
    expected: Option<&str>,
) -> Option<SnapshotFile> {
    let bytes = std::fs::read(path).ok()?;
    let saved: FileData<String, Vec<Entry<Vec<usize>, &RawValue>>> =
        serde_json::from_slice(&bytes).ok()?;
    if expected.is_some_and(|file| !super::same_snapshot_file(&saved.file_path, file)) {
        return None;
    }
    let detach = expected.is_none();
    if detach
        && saved
            .entries
            .iter()
            .any(|entry| entry.children.get().starts_with('{'))
        && crate::hash_text(&crate::serialize(doc)) != file_hash
    {
        return None;
    }
    // Incomplete snapshots must leave no changes behind, even if the last
    // entry fails validation. Attach restored children only after reading.
    let checkpoint = doc.node_count();
    let mut entries = Vec::with_capacity(saved.entries.len());
    for entry in saved.entries {
        let restored = if entry.children.get().starts_with('[') {
            restore(doc, entry.children, entry.path.len())
        } else {
            ranges::expand(doc, &entry.path, entry.children, detach)
        };
        let Some(children) = restored else {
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
