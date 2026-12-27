//! A saved document owns the input once. Each scanner event adds offsets
//! into the input. Only blocks need child lists, and ordinary text is
//! just one span. Edits and the public NodeData API can own fields.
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

/// A scanner event that can outlive the input buffer. Replay against
/// a saved copy of exactly the same bytes, as for the document arena.
#[derive(Clone, Copy)]
pub(crate) struct SavedSyntax(Fields<Span>);

impl SavedSyntax {
    pub(crate) fn new(source: &str, kind: Syntax<'_>) -> Self {
        debug_assert!(u32::try_from(source.len()).is_ok());
        Self(kind.map(|part| Span::new(source, part)))
    }

    pub(crate) fn read(self, source: &str) -> Syntax<'_> {
        self.0.map(|part| part.read(source))
    }
}

#[derive(Clone, Copy, Debug)]
enum Row {
    Text(Span),
    Property(u32),
    Block(u32),
}

#[derive(Clone, Debug)]
struct Assignment {
    key: Span,
    value: Option<Span>,
}

#[derive(Clone, Debug)]
struct Block {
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
    properties: Vec<Assignment>,
    blocks: Vec<Block>,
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

    pub(super) fn ids(
        &self,
        text: bool,
        blocks: bool,
    ) -> impl DoubleEndedIterator<Item = NodeId> + '_ {
        self.rows
            .iter()
            .enumerate()
            .skip(1)
            .filter_map(move |(at, row)| {
                let include = match row {
                    Row::Text(_) => text,
                    Row::Property(_) => true,
                    Row::Block(_) => blocks,
                };
                include.then(|| NodeId::from_index(at))
            })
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
        let read = |span: Span| span.read(&self.text);
        match self.rows[id.index()] {
            Row::Text(span) => NodeRef {
                kind: Syntax::Text(read(span)),
                children: &[],
            },
            Row::Property(at) => {
                let property = &self.properties[at as usize];
                NodeRef {
                    kind: Syntax::Property {
                        key: read(property.key),
                        value: property.value.map(read),
                    },
                    children: &[],
                }
            }
            Row::Block(at) => {
                let block = &self.blocks[at as usize];
                NodeRef {
                    kind: block.kind.map(read),
                    children: &self.children
                        [block.children.start as usize..block.children.end as usize],
                }
            }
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
            let Some(Row::Block(at)) = self.rows.get(i) else {
                return Vec::new();
            };
            let range = &self.blocks[*at as usize].children;
            self.children[range.start as usize..range.end as usize].to_vec()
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
    open: Vec<(usize, usize)>,
    pending: Vec<NodeId>,
}

impl SourceBuilder {
    pub(crate) fn new(text: Arc<String>) -> Self {
        debug_assert!(u32::try_from(text.len()).is_ok());
        let mut doc = Document::empty();
        // A scanner event consumes a physical line. Reserve that upper
        // bound once so a large input never has two growing row arrays.
        let capacity = memchr::memchr_iter(b'\n', text.as_bytes()).count() + 2;
        doc.lines = Vec::with_capacity(capacity);
        doc.lines.push(0);
        let mut rows = Vec::with_capacity(capacity);
        rows.push(Row::Block(0));
        let open = vec![(0, 0)];
        let source = Source {
            features: Features::default(),
            text,
            rows,
            properties: Vec::new(),
            blocks: vec![Block {
                kind: Fields::Document,
                children: 0..0,
            }],
            children: Vec::with_capacity(capacity),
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
        let id = NodeId::from_index(self.source.rows.len());
        self.doc.lines.push(line);
        self.pending.push(id);
        let source = &mut self.source;
        let span = |s: &str| Span::new(&source.text, s);
        let row = match kind {
            Syntax::Text(text) => Row::Text(span(text)),
            Syntax::Property { key, value } => {
                if !source.features.change_markers {
                    source.features.change_markers = crate::text_utils::is_change_marker_key(key);
                }
                let at = source.properties.len();
                source.properties.push(Assignment {
                    key: span(key),
                    value: value.map(span),
                });
                Row::Property(at as u32)
            }
            Syntax::Block { .. } => {
                if !source.features.hidden_candidates {
                    source.features.hidden_candidates = kind.inset_args().is_some_and(|name| {
                        name.starts_with("Branch ")
                            || crate::text_utils::is_invisible_inset("inset", Some(name))
                    });
                }
                self.doc.record_block(depth, kind);
                let at = source.blocks.len();
                source.blocks.push(Block {
                    kind: kind.map(span),
                    children: 0..0,
                });
                self.open.push((at, self.pending.len()));
                Row::Block(at as u32)
            }
            Syntax::Document => unreachable!("the source builder supplies its own root"),
        };
        source.rows.push(row);
    }

    fn close_to(&mut self, count: usize) {
        while self.open.len() > count {
            let (block, first) = self.open.pop().unwrap();
            let edges = &mut self.source.children;
            let start = edges.len();
            edges.extend_from_slice(&self.pending[first..]);
            self.pending.truncate(first);
            self.source.blocks[block].children = start as u32..edges.len() as u32;
        }
    }

    pub(crate) fn finish(mut self) -> Document {
        self.close_to(0);
        self.doc.arena = Arena::Saved(Box::new(self.source));
        self.doc
    }
}
