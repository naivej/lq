//! Borrow the CST while serializing CLI results and undo records. A depth cutoff needs
//! only the immediate child kinds. No JSON tree or discarded descendants.
use crate::ast::{Document, NodeId, NodeKind, Syntax};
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
        let node = self.doc.node(self.id);
        let (kind, children) = if self.wrap {
            (Syntax::Document, std::slice::from_ref(&self.id))
        } else {
            (node.kind.syntax(), node.children.as_slice())
        };
        OutputNode {
            kind,
            line: self.line,
            region: self.region,
            children: Children(*self, children),
        }
        .serialize(serializer)
    }
}

/// The editable tree, borrowed read results and undo files share the same JSON node schema.
pub(crate) struct OutputNode<'a, C> {
    pub kind: Syntax<'a>,
    pub region: Option<TextRegion>,
    pub line: Option<u32>,
    pub children: C,
}

impl<C: Serialize> Serialize for OutputNode<'_, C> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(None)?;
        let kind = self.kind;
        let label = match kind {
            Syntax::Text(_) => {
                match self.region.unwrap_or(TextRegion::Current) {
                    TextRegion::Deleted => map.serialize_entry("changeStatus", "deleted")?,
                    TextRegion::Inserted => map.serialize_entry("changeStatus", "inserted")?,
                    TextRegion::Current => {}
                }
                "text"
            }
            Syntax::Property { key, .. } => {
                map.serialize_entry("key", key)?;
                "property"
            }
            Syntax::Block {
                args,
                is_begin_variant,
                ..
            } => {
                if let Some(a) = args {
                    map.serialize_entry("args", a)?;
                }
                map.serialize_entry("children", &self.children)?;
                map.serialize_entry("isBeginVariant", &is_begin_variant)?;
                "block"
            }
            Syntax::Document => {
                map.serialize_entry("children", &self.children)?;
                "document"
            }
        };
        if let Some(line) = self.line {
            map.serialize_entry("line", &line)?;
        }
        match kind {
            Syntax::Block { tag, .. } => map.serialize_entry("tag", tag)?,
            Syntax::Text(text) => map.serialize_entry("text", text)?,
            _ => {}
        }
        map.serialize_entry("type", label)?;
        if let Syntax::Property {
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
            let mut counts = ChildCounts::default();
            for &child in *children {
                counts.add(parent.doc.node(child).kind.syntax());
            }
            return counts.serialize(serializer);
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
            if let (Some(current), Some(inherited)) = (region, parent.region)
                && let NodeKind::Property { key, .. } = &parent.doc.node(id).kind
            {
                region = Some(advance_region(current, inherited, key));
            }
        }
        seq.end()
    }
}

pub(crate) fn advance_region(current: TextRegion, inherited: TextRegion, key: &str) -> TextRegion {
    match key {
        "change_inserted" => TextRegion::Inserted,
        "change_deleted" => TextRegion::Deleted,
        "change_unchanged" => inherited,
        _ => current,
    }
}

#[derive(Default)]
pub(crate) struct ChildCounts([usize; 3]);

impl ChildCounts {
    pub(crate) fn add(&mut self, kind: Syntax<'_>) {
        self.0[match kind {
            Syntax::Block { .. } => 0,
            Syntax::Text(_) => 1,
            Syntax::Property { .. } => 2,
            Syntax::Document => return,
        }] += 1;
    }
}

impl Serialize for ChildCounts {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut parts: Vec<_> = self
            .0
            .into_iter()
            .zip(["blocks", "text nodes", "properties"])
            .filter(|(n, _)| *n > 0)
            .map(|(n, label)| format!("{n} {label}"))
            .collect();
        if parts.is_empty() {
            parts.push("0 children".into());
        }
        [format!("... ({})", parts.join(", "))].serialize(serializer)
    }
}
