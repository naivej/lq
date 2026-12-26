//! A saved document owns the input once. Each scanner event adds offsets
//! into that input and a range in one ordered list of child IDs. A node
//! needs owned fields only for an edit or for the public NodeData API.
use super::{Arena, Document, Fields, NodeData, NodeId, NodeRef, Syntax};
use std::ops::Range;
use std::sync::{Arc, OnceLock};

#[derive(Clone, Copy, Debug)]
struct Span {
    start: u32,
    end: u32,
}

impl Span {
    fn new(source: &str, part: &str) -> Self {
        // The scanner only supplies subslices of source. An empty argument
        // still differs from a directive with no argument at all.
        let start = if part.is_empty() {
            0
        } else {
            part.as_ptr().addr() - source.as_ptr().addr()
        };
        let end = start + part.len();
        debug_assert!(end <= source.len());
        Self {
            start: start as u32,
            end: end as u32,
        }
    }

    fn read(self, source: &str) -> &str {
        &source[self.start as usize..self.end as usize]
    }
}

#[derive(Clone, Debug)]
struct Row {
    kind: Fields<Span>,
    children: Range<u32>,
}

/// Inserted fields follow one another in the edit buffer, in declaration
/// order. A rollback can release a whole batch at its first byte offset.
#[derive(Clone, Debug)]
struct Added {
    start: usize,
    lengths: Fields<usize>,
}

#[derive(Clone, Debug)]
pub(super) struct Source {
    text: Arc<String>,
    rows: Vec<Row>,
    children: Vec<NodeId>,
    added: Vec<Added>,
    buffer: String,
    // Shared callers of Document::node need stable references. Keep even
    // the slots out of memory until a caller asks for an owned node.
    owned: OnceLock<Vec<OnceLock<Box<NodeData>>>>,
}

impl Source {
    pub(super) fn clean(&self) -> bool {
        self.owned.get().is_none()
    }

    pub(super) fn original(&self, id: NodeId) -> NodeRef<'_> {
        if id.index() >= self.rows.len() {
            let row = &self.added[id.index() - self.rows.len()];
            let mut start = row.start;
            let kind = row.lengths.map(|len| {
                let range = start..start + len;
                start += len;
                &self.buffer[range]
            });
            return NodeRef {
                kind,
                children: &[],
            };
        }
        let row = &self.rows[id.index()];
        let range = &row.children;
        NodeRef {
            kind: row.kind.map(|span| span.read(&self.text)),
            children: &self.children[range.start as usize..range.end as usize],
        }
    }

    pub(super) fn append(&mut self, node: Syntax<'_>) {
        let start = self.buffer.len();
        let lengths = node.map(|value| {
            self.buffer.push_str(value);
            value.len()
        });
        self.added.push(Added { start, lengths });
        if let Some(nodes) = self.owned.get_mut() {
            nodes.push(OnceLock::new());
        }
    }

    pub(super) fn truncate(&mut self, checkpoint: usize) {
        let keep = checkpoint - self.rows.len();
        if let Some(first) = self.added.get(keep) {
            self.buffer.truncate(first.start);
            self.added.truncate(keep);
            if let Some(nodes) = self.owned.get_mut() {
                nodes.truncate(checkpoint);
            }
        }
    }

    pub(super) fn view(&self, id: NodeId) -> NodeRef<'_> {
        if let Some(nodes) = self.owned.get()
            && let Some(node) = nodes[id.index()].get()
        {
            return node.view();
        }
        self.original(id)
    }

    pub(super) fn node(&self, id: NodeId) -> &NodeData {
        let nodes = self.owned.get_or_init(|| {
            std::iter::repeat_with(OnceLock::new)
                .take(self.rows.len() + self.added.len())
                .collect()
        });
        nodes[id.index()].get_or_init(|| {
            let node = self.original(id);
            Box::new(NodeData {
                kind: node.kind.into_owned(),
                children: node.children.to_vec(),
            })
        })
    }

    pub(super) fn node_mut(&mut self, id: NodeId) -> &mut NodeData {
        self.node(id);
        self.owned.get_mut().unwrap()[id.index()].get_mut().unwrap()
    }
}

/// Direct children of unfinished blocks occupy a stack. Closing a block
/// moves just its suffix into the final edge list, including when Preview
/// recovers several missing terminators at the same time.
pub(crate) struct SourceBuilder {
    doc: Document,
    source: Source,
    open: Vec<(NodeId, usize)>,
    pending: Vec<NodeId>,
}

impl SourceBuilder {
    pub(crate) fn new(text: Arc<String>) -> Self {
        debug_assert!(u32::try_from(text.len()).is_ok());
        let mut doc = Document::empty();
        doc.lines.push(0);
        let open = vec![(doc.root(), 0)];
        let source = Source {
            text,
            rows: vec![Row {
                kind: Fields::Document,
                children: 0..0,
            }],
            children: Vec::new(),
            buffer: String::new(),
            added: Vec::new(),
            owned: OnceLock::new(),
        };
        Self {
            doc,
            source,
            open,
            pending: Vec::new(),
        }
    }

    pub(crate) fn push(&mut self, depth: usize, line: u32, kind: Syntax<'_>) {
        self.close_to(depth + 1);
        let id = NodeId::from_index(self.source.rows.len());
        self.source.rows.push(Row {
            kind: kind.map(|part| Span::new(&self.source.text, part)),
            children: 0..0,
        });
        self.doc.lines.push(line);
        self.pending.push(id);
        if self.doc.record_block(depth, kind) {
            self.open.push((id, self.pending.len()));
        }
    }

    fn close_to(&mut self, count: usize) {
        while self.open.len() > count {
            let (id, first) = self.open.pop().unwrap();
            let edges = &mut self.source.children;
            let start = edges.len();
            edges.extend_from_slice(&self.pending[first..]);
            self.pending.truncate(first);
            self.source.rows[id.index()].children = start as u32..edges.len() as u32;
        }
    }

    pub(crate) fn finish(mut self) -> Document {
        self.close_to(0);
        self.doc.arena = Arena::Saved(Box::new(self.source));
        self.doc
    }
}
