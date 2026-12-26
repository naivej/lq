//! Borrow the CST while serializing CLI results and undo records. A depth cutoff needs
//! only the immediate child kinds. No JSON tree or discarded descendants.
use crate::ast::{Document, NodeId, NodeKind};
use crate::text_utils::TextRegion;
use serde::ser::{Serialize, SerializeMap, SerializeSeq, Serializer};

#[derive(Clone, Copy)]
pub(crate) struct Annotated<'a> {
    doc: &'a Document,
    id: NodeId,
    region: Option<TextRegion>,
    depth: usize,
    line: Option<u32>,
    wrap: bool,
}

impl<'a> Annotated<'a> {
    pub(crate) fn node(
        doc: &'a Document,
        id: NodeId,
        region: TextRegion,
        line: Option<u32>,
    ) -> Self {
        Self {
            doc,
            id,
            region: Some(region),
            depth: usize::MAX,
            line,
            wrap: false,
        }
    }

    /// Undo files store the original marker properties without view metadata.
    pub(crate) fn stored(doc: &'a Document, id: NodeId) -> Self {
        Self {
            region: None,
            ..Self::node(doc, id, TextRegion::Current, None)
        }
    }

    /// Dump wraps each selected node in a virtual document at depth zero.
    pub(crate) fn document(mut self, depth: Option<usize>) -> Self {
        self.wrap = self.id != self.doc.root();
        self.depth = depth.unwrap_or(usize::MAX);
        self
    }
}

impl Serialize for Annotated<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(None)?;
        let node = self.doc.node(self.id);
        let kind = if self.wrap {
            &NodeKind::Document
        } else {
            &node.kind
        };
        let label = match kind {
            NodeKind::Text { .. } => {
                match self.region.unwrap_or(TextRegion::Current) {
                    TextRegion::Deleted => map.serialize_entry("changeStatus", "deleted")?,
                    TextRegion::Inserted => map.serialize_entry("changeStatus", "inserted")?,
                    TextRegion::Current => {}
                }
                "text"
            }
            NodeKind::Property { key, .. } => {
                map.serialize_entry("key", key)?;
                "property"
            }
            NodeKind::Block {
                args,
                is_begin_variant,
                ..
            } => {
                if let Some(a) = args {
                    map.serialize_entry("args", a)?;
                }
                map.serialize_entry("children", &Children(*self, &node.children))?;
                map.serialize_entry("isBeginVariant", is_begin_variant)?;
                "block"
            }
            NodeKind::Document => {
                let children = if self.wrap {
                    std::slice::from_ref(&self.id)
                } else {
                    &node.children
                };
                map.serialize_entry("children", &Children(*self, children))?;
                "document"
            }
        };
        if let Some(line) = self.line {
            map.serialize_entry("line", &line)?;
        }
        match kind {
            NodeKind::Block { tag, .. } => map.serialize_entry("tag", tag)?,
            NodeKind::Text { text } => map.serialize_entry("text", text)?,
            _ => {}
        }
        map.serialize_entry("type", label)?;
        if let NodeKind::Property {
            value: Some(value), ..
        } = kind
        {
            map.serialize_entry("value", value)?;
        }
        map.end()
    }
}

struct Children<'a>(Annotated<'a>, &'a [NodeId]);

impl Serialize for Children<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let Self(parent, children) = self;
        if parent.depth == 0 {
            return [child_counts(parent.doc, children)].serialize(serializer);
        }
        let mut seq = serializer.serialize_seq(Some(children.len()))?;
        let mut region = parent.region;
        for &id in *children {
            seq.serialize_element(&Annotated {
                doc: parent.doc,
                id,
                region,
                depth: parent.depth - 1,
                line: None,
                wrap: false,
            })?;
            if region.is_some()
                && let NodeKind::Property { key, .. } = &parent.doc.node(id).kind
            {
                region = match key.as_str() {
                    "change_inserted" => Some(TextRegion::Inserted),
                    "change_deleted" => Some(TextRegion::Deleted),
                    "change_unchanged" => parent.region,
                    _ => region,
                };
            }
        }
        seq.end()
    }
}

fn child_counts(doc: &Document, children: &[NodeId]) -> String {
    let mut counts = [0usize; 3];
    for &id in children {
        counts[match doc.node(id).kind {
            NodeKind::Block { .. } => 0,
            NodeKind::Text { .. } => 1,
            NodeKind::Property { .. } => 2,
            NodeKind::Document => continue,
        }] += 1;
    }
    let mut parts: Vec<_> = counts
        .into_iter()
        .zip(["blocks", "text nodes", "properties"])
        .filter(|(n, _)| *n > 0)
        .map(|(n, label)| format!("{n} {label}"))
        .collect();
    if parts.is_empty() {
        parts.push(format!("{} children", children.len()));
    }
    format!("... ({})", parts.join(", "))
}
