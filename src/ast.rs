//! CST types (Deno `ast.ts`). Arena of nodes; identity is [`NodeId`].

/// Index into [`Document::nodes`].
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct NodeId(u32);

impl NodeId {
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NodeKind {
    Document,
    Block {
        tag: String,
        args: Option<String>,
        is_begin_variant: bool,
    },
    Property {
        key: String,
        value: Option<String>,
    },
    Text {
        text: String,
    },
}

/// A node borrowed from the input text or from an editable document.
#[derive(Clone, Copy)]
pub(crate) enum Syntax<'a> {
    Document,
    Block {
        tag: &'a str,
        args: Option<&'a str>,
        is_begin_variant: bool,
    },
    Property {
        key: &'a str,
        value: Option<&'a str>,
    },
    Text(&'a str),
}

impl NodeKind {
    pub(crate) fn syntax(&self) -> Syntax<'_> {
        match self {
            Self::Document => Syntax::Document,
            Self::Block {
                tag,
                args,
                is_begin_variant,
            } => Syntax::Block {
                tag,
                args: args.as_deref(),
                is_begin_variant: *is_begin_variant,
            },
            Self::Property { key, value } => Syntax::Property {
                key,
                value: value.as_deref(),
            },
            Self::Text { text } => Syntax::Text(text),
        }
    }
}

impl Syntax<'_> {
    pub(crate) fn label(self) -> String {
        match self {
            Self::Block { tag, args, .. } => format!("{tag}[{}]", args.unwrap_or("").trim()),
            Self::Property { key, .. } => format!("property[{key}]"),
            Self::Text(_) => "text".into(),
            Self::Document => "document".into(),
        }
    }

    pub(crate) fn into_owned(self) -> NodeKind {
        match self {
            Self::Document => NodeKind::Document,
            Self::Block {
                tag,
                args,
                is_begin_variant,
            } => NodeKind::Block {
                tag: tag.into(),
                args: args.map(str::to_owned),
                is_begin_variant,
            },
            Self::Property { key, value } => NodeKind::Property {
                key: key.into(),
                value: value.map(str::to_owned),
            },
            Self::Text(text) => NodeKind::Text { text: text.into() },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeData {
    pub kind: NodeKind,
    pub children: Vec<NodeId>,
}

#[derive(Clone, Debug)]
pub struct Document {
    nodes: Vec<NodeData>,
    lines: Vec<u32>,
    root: NodeId,
}

impl PartialEq for Document {
    fn eq(&self, other: &Self) -> bool {
        // Compare the CST structure independently of the source locations.
        self.root == other.root && self.nodes == other.nodes
    }
}

impl Eq for Document {}

impl Document {
    pub fn new() -> Self {
        let mut doc = Self {
            nodes: Vec::new(),
            lines: Vec::new(),
            root: NodeId(0),
        };
        doc.root = doc.alloc(NodeKind::Document);
        doc
    }

    pub fn root(&self) -> NodeId {
        self.root
    }

    pub fn node(&self, id: NodeId) -> &NodeData {
        &self.nodes[id.index()]
    }

    pub fn node_mut(&mut self, id: NodeId) -> &mut NodeData {
        &mut self.nodes[id.index()]
    }

    pub fn alloc(&mut self, kind: NodeKind) -> NodeId {
        self.alloc_at(kind, 0)
    }

    pub(crate) fn alloc_at(&mut self, kind: NodeKind, line: u32) -> NodeId {
        let id = NodeId(self.nodes.len() as u32);
        self.nodes.push(NodeData {
            kind,
            children: Vec::new(),
        });
        self.lines.push(line);
        id
    }

    /// One-based line in the parsed input. Synthetic nodes have no source line.
    pub fn line(&self, id: NodeId) -> Option<u32> {
        self.lines.get(id.index()).copied().filter(|&line| line > 0)
    }

    pub(crate) fn node_count(&self) -> usize {
        self.nodes.len()
    }

    pub fn push_child(&mut self, parent: NodeId, child: NodeId) {
        self.nodes[parent.index()].children.push(child);
    }

    pub fn set_children(&mut self, id: NodeId, children: Vec<NodeId>) {
        self.nodes[id.index()].children = children;
    }

    pub fn set_kind(&mut self, id: NodeId, kind: NodeKind) {
        self.nodes[id.index()].kind = kind;
    }

    /// Deep copy of `id` and its descendants into new arena slots (Deno `structuredClone`).
    pub fn clone_subtree(&mut self, id: NodeId) -> NodeId {
        let kind = self.node(id).kind.clone();
        let children = self.node(id).children.clone();
        let new_id = self.alloc(kind);
        for child in children {
            let cloned = self.clone_subtree(child);
            self.push_child(new_id, cloned);
        }
        new_id
    }
}

pub(crate) fn alloc_text(doc: &mut Document, text: &str) -> NodeId {
    doc.alloc(NodeKind::Text { text: text.into() })
}

pub(crate) fn alloc_prop(doc: &mut Document, key: &str, value: Option<&str>) -> NodeId {
    doc.alloc(NodeKind::Property {
        key: key.into(),
        value: value.map(str::to_owned),
    })
}

pub(crate) fn alloc_block(doc: &mut Document, tag: &str, args: Option<&str>) -> NodeId {
    doc.alloc(NodeKind::Block {
        tag: tag.into(),
        args: args.map(str::to_owned),
        is_begin_variant: true,
    })
}

impl Default for Document {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{parser::parse, serializer::serialize};

    #[test]
    fn parsed_source_lines_preserve_structural_equality() {
        let mut original = Document::new();
        let node = alloc_text(&mut original, "Example");
        original.push_child(original.root(), node);

        let parsed = parse(&serialize(&original), true).unwrap();
        assert_eq!(original, parsed);
        assert_eq!(original.line(node), None);
        assert_eq!(parsed.line(node), Some(1));
    }
}
