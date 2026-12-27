//! CST types (Deno `ast.ts`). Arena of nodes; identity is [`NodeId`].

mod source;
pub(crate) use source::{SavedSyntax, SourceBuilder};

/// Stable index within a document, including any nodes appended by edits.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct NodeId(u32);

impl NodeId {
    pub(crate) fn from_index(index: usize) -> Self {
        Self(index as u32)
    }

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

/// The scanner and readers share a single description of a borrowed node.
pub(crate) type Syntax<'a> = Fields<&'a str>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Fields<T> {
    Document,
    Block {
        tag: T,
        args: Option<T>,
        is_begin_variant: bool,
    },
    Property {
        key: T,
        value: Option<T>,
    },
    Text(T),
}

impl<T> Fields<T> {
    fn map<U>(self, mut convert: impl FnMut(T) -> U) -> Fields<U> {
        match self {
            Self::Document => Fields::Document,
            Self::Block {
                tag,
                args,
                is_begin_variant,
            } => Fields::Block {
                tag: convert(tag),
                args: args.map(convert),
                is_begin_variant,
            },
            Self::Property { key, value } => Fields::Property {
                key: convert(key),
                value: value.map(convert),
            },
            Self::Text(text) => Fields::Text(convert(text)),
        }
    }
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

/// Group by the two borrowed parts of a label. Layouts often share both
/// parts, but the argument of a branch or formula may be unique to one node.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum NodeLabel<'a> {
    Bare(&'a str),
    Qualified(&'a str, &'a str),
}

impl std::fmt::Display for NodeLabel<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Bare(name) => f.write_str(name),
            Self::Qualified(tag, args) => write!(f, "{tag}[{args}]"),
        }
    }
}

impl serde::Serialize for NodeLabel<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'a> Syntax<'a> {
    /// A literal backslash occupies one character, stored on a directive line.
    pub(crate) fn prose_text(self) -> Option<&'a str> {
        match self {
            Self::Text(text) => Some(text),
            Self::Property {
                key: "backslash",
                value: None,
            } => Some("\\"),
            _ => None,
        }
    }

    pub(crate) fn label(self) -> NodeLabel<'a> {
        match self {
            Self::Block { tag, args, .. } => NodeLabel::Qualified(tag, args.unwrap_or("").trim()),
            Self::Property { key, .. } => NodeLabel::Qualified("property", key),
            Self::Text(_) => NodeLabel::Bare("text"),
            Self::Document => NodeLabel::Bare("document"),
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

/// Read one node without requiring an editable copy of its fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NodeRef<'a> {
    pub kind: Syntax<'a>,
    pub children: &'a [NodeId],
}

impl NodeData {
    fn view(&self) -> NodeRef<'_> {
        NodeRef {
            kind: self.kind.syntax(),
            children: &self.children,
        }
    }
}

#[derive(Clone, Debug)]
enum Arena {
    Editable(Vec<NodeData>),
    Saved(Box<source::Source>),
}

#[derive(Clone, Debug)]
pub struct Document {
    arena: Arena,
    lines: Vec<u32>,
    root: NodeId,
    originals: OriginalNodes,
    pub(crate) source_depth: usize,
    pub(crate) includes_children: bool,
}

/// A CLI edit needs one pre-edit view until its undo file is written.
/// IDs are stable and append-only. Save a node at its first write, even
/// when multiple snapshot paths overlap or an edit detaches its subtree.
#[derive(Clone, Debug, Default)]
struct OriginalNodes {
    saved_input: bool,
    slots: Vec<u32>,
    saved: Vec<NodeData>,
}

impl PartialEq for Document {
    fn eq(&self, other: &Self) -> bool {
        // Compare the CST structure independently of the source locations.
        self.root == other.root
            && self.node_count() == other.node_count()
            && (0..self.node_count()).all(|index| {
                let id = NodeId::from_index(index);
                self.view(id) == other.view(id)
            })
    }
}

impl Eq for Document {}

impl Document {
    pub fn new() -> Self {
        let mut doc = Self::empty();
        doc.root = doc.alloc(NodeKind::Document);
        doc
    }

    fn empty() -> Self {
        Self {
            arena: Arena::Editable(Vec::new()),
            lines: Vec::new(),
            root: NodeId(0),
            originals: OriginalNodes::default(),
            source_depth: 0,
            includes_children: false,
        }
    }

    pub(crate) fn record_block(&mut self, depth: usize, kind: Syntax<'_>) -> bool {
        let Syntax::Block { tag, args, .. } = kind else {
            return false;
        };
        self.source_depth = self.source_depth.max(depth + 1);
        self.includes_children |= tag == "inset"
            && matches!(
                args.map(str::trim),
                Some("CommandInset include" | "CommandInset input")
            );
        true
    }

    pub(crate) fn source_features(&self) -> Option<source::Features> {
        match &self.arena {
            Arena::Saved(source) if source.clean() => Some(source.features),
            _ => None,
        }
    }

    /// Preorder IDs, excluding the synthetic root. Only the unedited
    /// source arena guarantees that every ID occurs exactly once.
    pub(crate) fn input_nodes(
        &self,
        text: bool,
        blocks: bool,
    ) -> Option<impl DoubleEndedIterator<Item = NodeId> + '_> {
        match &self.arena {
            Arena::Saved(source) if source.clean() => Some(source.ids(text, blocks)),
            _ => None,
        }
    }

    pub fn root(&self) -> NodeId {
        self.root
    }

    pub fn node(&self, id: NodeId) -> &NodeData {
        match &self.arena {
            Arena::Editable(nodes) => &nodes[id.index()],
            Arena::Saved(source) => source.node(id),
        }
    }

    pub(crate) fn view(&self, id: NodeId) -> NodeRef<'_> {
        match &self.arena {
            Arena::Editable(nodes) => nodes[id.index()].view(),
            Arena::Saved(source) => source.view(id),
        }
    }

    pub(crate) fn kind(&self, id: NodeId) -> Syntax<'_> {
        self.view(id).kind
    }

    pub(crate) fn children(&self, id: NodeId) -> &[NodeId] {
        self.view(id).children
    }

    /// Compare reachable content independently of saved lines and arena IDs.
    pub(crate) fn same_subtree(&self, a: NodeId, b: NodeId) -> bool {
        if a == b {
            return true;
        }
        let (a, b) = (self.view(a), self.view(b));
        a.kind == b.kind && self.same_children(a.children, b.children)
    }

    pub(crate) fn same_children(&self, a: &[NodeId], b: &[NodeId]) -> bool {
        a.len() == b.len() && a.iter().zip(b).all(|(&a, &b)| self.same_subtree(a, b))
    }

    pub fn node_mut(&mut self, id: NodeId) -> &mut NodeData {
        let node = match &mut self.arena {
            Arena::Editable(nodes) => &mut nodes[id.index()],
            Arena::Saved(source) => source.node_mut(id),
        };
        let originals = &mut self.originals;
        if let Some(slot) = originals.slots.get_mut(id.index())
            && *slot == u32::MAX
        {
            *slot = originals.saved.len() as u32;
            originals.saved.push(node.clone());
        }
        node
    }

    pub(crate) fn begin_edit(&mut self) {
        debug_assert!(self.originals.slots.is_empty());
        // A pristine source is already the undo snapshot for every parsed
        // node. Only nodes owned before this edit need a first-write copy.
        if matches!(&self.arena, Arena::Saved(source) if source.clean()) {
            self.originals.saved_input = true;
        } else {
            self.originals.slots = vec![u32::MAX; self.node_count()];
        }
    }

    /// A pristine source assigns IDs in preorder. Only the original
    /// child lists retain that order after insertion or removal.
    pub(crate) fn checkpoint_in_preorder(&self) -> bool {
        self.originals.saved_input
    }

    pub(crate) fn has_checkpoint(&self) -> bool {
        self.originals.saved_input || !self.originals.slots.is_empty()
    }

    pub(crate) fn before_edit(&self, id: NodeId) -> NodeRef<'_> {
        if self.originals.saved_input
            && let Arena::Saved(source) = &self.arena
        {
            return source.original(id);
        }
        self.originals
            .slots
            .get(id.index())
            .and_then(|&slot| self.originals.saved.get(slot as usize))
            .map_or_else(|| self.view(id), NodeData::view)
    }

    pub(crate) fn finish_edit(&mut self) {
        self.originals = OriginalNodes::default();
    }

    pub fn alloc(&mut self, kind: NodeKind) -> NodeId {
        self.alloc_at(kind, 0)
    }

    /// Append borrowed fields directly to a saved document's edit buffer.
    pub(crate) fn alloc_syntax(&mut self, kind: Syntax<'_>) -> NodeId {
        let id = NodeId::from_index(self.node_count());
        let Arena::Saved(source) = &mut self.arena else {
            return self.alloc(kind.into_owned());
        };
        source.append(kind);
        self.lines.push(0);
        id
    }

    pub(crate) fn alloc_at(&mut self, kind: NodeKind, line: u32) -> NodeId {
        let id = NodeId::from_index(self.node_count());
        match &mut self.arena {
            Arena::Editable(nodes) => nodes.push(NodeData {
                kind,
                children: Vec::new(),
            }),
            Arena::Saved(source) => source.append(kind.syntax()),
        }
        self.lines.push(line);
        id
    }

    /// One-based line in the parsed input. Synthetic nodes have no source line.
    pub fn line(&self, id: NodeId) -> Option<u32> {
        self.lines.get(id.index()).copied().filter(|&line| line > 0)
    }

    pub(crate) fn node_count(&self) -> usize {
        self.lines.len()
    }

    /// A streaming reader can reuse the parser's arena after it has
    /// consumed all references to the previous subtree.
    pub(crate) fn clear_parsed_nodes(&mut self) {
        debug_assert!(self.originals.slots.is_empty());
        self.source_depth = 0;
        self.includes_children = false;
        self.node_mut(self.root).children.clear();
        self.discard_appended_nodes(1);
    }

    /// Roll back detached nodes appended since the given arena length.
    pub(crate) fn discard_appended_nodes(&mut self, checkpoint: usize) {
        match &mut self.arena {
            Arena::Editable(nodes) => nodes.truncate(checkpoint),
            Arena::Saved(source) => source.truncate(checkpoint),
        }
        self.lines.truncate(checkpoint);
    }

    pub(crate) fn children_mut(&mut self, id: NodeId) -> &mut Vec<NodeId> {
        // A second edit of a previously modified tree requires a first-write
        // snapshot. The first edit can read its originals from the source.
        if !self.originals.slots.is_empty() {
            return &mut self.node_mut(id).children;
        }
        match &mut self.arena {
            Arena::Editable(nodes) => &mut nodes[id.index()].children,
            Arena::Saved(source) => source.children_mut(id),
        }
    }

    pub fn push_child(&mut self, parent: NodeId, child: NodeId) {
        self.children_mut(parent).push(child);
    }

    pub fn set_children(&mut self, id: NodeId, children: Vec<NodeId>) {
        if self.children(id) == children {
            return;
        }
        if self.originals.slots.is_empty()
            && let Arena::Saved(source) = &mut self.arena
        {
            source.set_children(id, children);
        } else {
            self.node_mut(id).children = children;
        }
    }

    pub fn set_kind(&mut self, id: NodeId, kind: NodeKind) {
        self.node_mut(id).kind = kind;
    }

    /// Deep copy of `id` and its descendants into new arena slots (Deno `structuredClone`).
    pub fn clone_subtree(&mut self, id: NodeId) -> NodeId {
        let node = self.view(id);
        let kind = node.kind.into_owned();
        let children = node.children.to_vec();
        let new_id = self.alloc(kind);
        for child in children {
            let cloned = self.clone_subtree(child);
            self.push_child(new_id, cloned);
        }
        new_id
    }
}

pub(crate) fn alloc_text(doc: &mut Document, text: &str) -> NodeId {
    doc.alloc_syntax(Syntax::Text(text))
}

pub(crate) fn alloc_prop(doc: &mut Document, key: &str, value: Option<&str>) -> NodeId {
    doc.alloc_syntax(Syntax::Property { key, value })
}

pub(crate) fn alloc_block(doc: &mut Document, tag: &str, args: Option<&str>) -> NodeId {
    doc.alloc_syntax(Syntax::Block {
        tag,
        args,
        is_begin_variant: true,
    })
}

impl Default for Document {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests;
