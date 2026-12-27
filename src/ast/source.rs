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

// One small edit should allocate only the page containing its target.
// Slots must be stable even for shared callers of Document::node.
const PAGE: usize = 256;
type Slot = OnceLock<Box<NodeData>>;

// Paragraphs usually change only their list of children. Reserve space
// for fully owned nodes independently, on demand for the NodeData API.
#[derive(Clone, Debug, Default)]
struct Page {
    nodes: OnceLock<Box<[Slot]>>,
    lists: Vec<Option<Vec<NodeId>>>,
}

impl Page {
    fn clear_from(&mut self, start: usize) {
        if let Some(nodes) = self.nodes.get_mut() {
            for slot in &mut nodes[start..] {
                slot.take();
            }
        }
        self.lists.truncate(start);
    }

    fn children(&self, at: usize) -> Option<&[NodeId]> {
        self.lists.get(at)?.as_deref()
    }

    fn children_mut(
        &mut self,
        at: usize,
        initial: impl FnOnce() -> Vec<NodeId>,
    ) -> &mut Vec<NodeId> {
        if let Some(node) = self.nodes.get_mut().and_then(|nodes| nodes[at].get_mut()) {
            return &mut node.children;
        }
        if at >= self.lists.len() {
            self.lists.resize_with(at + 1, || None);
        }
        self.lists[at].get_or_insert_with(initial)
    }
}

/// Facts about the parsed source only. A writable view can introduce
/// markers or private content that were absent in the input.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Features {
    pub change_markers: bool,
    pub hidden_candidates: bool,
}

#[derive(Clone, Debug)]
pub(super) struct Source {
    pub(super) features: Features,
    text: Arc<String>,
    rows: Vec<Row>,
    children: Vec<NodeId>,
    added: Vec<Added>,
    buffer: String,
    pages: OnceLock<Vec<Page>>,
}

impl Source {
    #[cfg(test)]
    pub(super) fn touched_pages(&self) -> usize {
        self.pages.get().map_or(0, |pages| {
            pages
                .iter()
                .filter(|page| page.nodes.get().is_some() || !page.lists.is_empty())
                .count()
        })
    }

    #[cfg(test)]
    pub(super) fn materialized_nodes(&self) -> usize {
        self.pages
            .get()
            .iter()
            .flat_map(|pages| pages.iter())
            .filter_map(|p| p.nodes.get())
            .flatten()
            .filter(|slot| slot.get().is_some())
            .count()
    }

    pub(super) fn clean(&self) -> bool {
        self.pages.get().is_none()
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
        if let Some(pages) = self.pages.get_mut()
            && self.rows.len() + self.added.len() > pages.len() * PAGE
        {
            pages.push(Page::default());
        }
    }

    pub(super) fn truncate(&mut self, checkpoint: usize) {
        let keep = checkpoint - self.rows.len();
        if let Some(first) = self.added.get(keep) {
            self.buffer.truncate(first.start);
            self.added.truncate(keep);
            if let Some(pages) = self.pages.get_mut() {
                pages.truncate(checkpoint.div_ceil(PAGE));
                // The first node in the next complete batch can reuse a
                // slot in the partially occupied last page.
                if let Some(last) = pages.get_mut(checkpoint / PAGE) {
                    last.clear_from(checkpoint % PAGE);
                }
            }
        }
    }

    pub(super) fn view(&self, id: NodeId) -> NodeRef<'_> {
        let i = id.index();
        if let Some(pages) = self.pages.get() {
            let page = &pages[i / PAGE];
            if let Some(node) = page.nodes.get().and_then(|nodes| nodes[i % PAGE].get()) {
                return node.view();
            }
            if let Some(children) = page.children(i % PAGE) {
                return NodeRef {
                    kind: self.original(id).kind,
                    children,
                };
            }
        }
        self.original(id)
    }

    fn pages(&self) -> &[Page] {
        self.pages.get_or_init(|| {
            let count = (self.rows.len() + self.added.len()).div_ceil(PAGE);
            std::iter::repeat_with(Page::default).take(count).collect()
        })
    }

    pub(super) fn node(&self, id: NodeId) -> &NodeData {
        let i = id.index();
        let page = &self.pages()[i / PAGE];
        let nodes = page
            .nodes
            .get_or_init(|| std::iter::repeat_with(Slot::new).take(PAGE).collect());
        nodes[i % PAGE].get_or_init(|| {
            let original = self.original(id);
            Box::new(NodeData {
                kind: original.kind.into_owned(),
                children: page
                    .children(i % PAGE)
                    .unwrap_or(original.children)
                    .to_vec(),
            })
        })
    }

    pub(super) fn node_mut(&mut self, id: NodeId) -> &mut NodeData {
        self.node(id);
        let i = id.index();
        let page = &mut self.pages.get_mut().unwrap()[i / PAGE];
        if let Some(list) = page.lists.get_mut(i % PAGE) {
            list.take();
        }
        page.nodes.get_mut().unwrap()[i % PAGE].get_mut().unwrap()
    }

    pub(super) fn children_mut(&mut self, id: NodeId) -> &mut Vec<NodeId> {
        self.pages();
        let i = id.index();
        let page = &mut self.pages.get_mut().unwrap()[i / PAGE];
        page.children_mut(i % PAGE, || {
            self.rows.get(i).map_or_else(Vec::new, |row| {
                let range = &row.children;
                self.children[range.start as usize..range.end as usize].to_vec()
            })
        })
    }

    pub(super) fn set_children(&mut self, id: NodeId, children: Vec<NodeId>) {
        self.pages();
        let i = id.index();
        let page = &mut self.pages.get_mut().unwrap()[i / PAGE];
        *page.children_mut(i % PAGE, Vec::new) = children;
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
            features: Features::default(),
            text,
            rows: vec![Row {
                kind: Fields::Document,
                children: 0..0,
            }],
            children: Vec::new(),
            buffer: String::new(),
            added: Vec::new(),
            pages: OnceLock::new(),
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
        let features = &mut self.source.features;
        match kind {
            Syntax::Property { key, .. } if !features.change_markers => {
                features.change_markers = crate::text_utils::is_change_marker_key(key);
            }
            Syntax::Block { .. } if !features.hidden_candidates => {
                features.hidden_candidates = kind.inset_args().is_some_and(|name| {
                    name.starts_with("Branch ")
                        || crate::text_utils::is_invisible_inset("inset", Some(name))
                });
            }
            _ => {}
        }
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
