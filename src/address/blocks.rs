//! A search result only needs layout and inset ancestors. All occurrences
//! count towards an ordinal, even those in a deleted or hidden paragraph.
use super::{Link, Names, QueryIndex, Tag, selector};
use crate::ast::{NodeId, Syntax};
use crate::text_utils::branches::HiddenInsets;

#[derive(Clone, Copy)]
pub(crate) struct BlockId(NodeId);

/// For an input window without hits, only block boundaries and their
/// addressable arguments can affect the ordinals of other search results.
#[derive(Default)]
pub(crate) struct Openings {
    names: String,
    events: Vec<Opening>,
}

struct Opening {
    line: u32,
    end: u32,
    depth: u16,
    tag: Option<Tag>,
}

impl Openings {
    pub(crate) fn record(&mut self, depth: usize, line: u32, kind: Syntax<'_>) {
        if !matches!(kind, Syntax::Block { .. }) {
            return;
        }
        let tag = Tag::parse(kind).map(|(tag, args)| {
            self.names.push_str(super::selector_arg(tag, args));
            tag
        });
        // One window bounds the sum of argument lengths. The scanner
        // checks the nesting limit before reporting a block.
        self.events.push(Opening {
            line,
            end: self.names.len() as u32,
            depth: depth as u16,
            tag,
        });
    }

    pub(crate) fn replay<'a>(
        &'a self,
        addresses: &mut SourceAddresses<'a>,
        hidden: &HiddenInsets,
        mut hit: impl FnMut(u32, BlockId),
    ) {
        let mut start = 0;
        for event in &self.events {
            let args = &self.names[start..event.end as usize];
            if let Some(block) = addresses.open(
                event.depth.into(),
                event.line,
                event.tag.map(|tag| (tag, args)),
                hidden,
            ) {
                hit(event.line, block);
            }
            start = event.end as usize;
        }
    }
}

#[derive(Default)]
pub(crate) struct SourceAddresses<'a> {
    names: Vec<(Tag, &'a str)>,
    open: Vec<(usize, NodeId, Option<NodeId>)>,
    index: QueryIndex,
}

impl Names for SourceAddresses<'_> {
    fn name(&self, node: NodeId) -> Option<(Tag, &str)> {
        self.names.get(node.index()).copied()
    }
}

impl<'a> SourceAddresses<'a> {
    pub fn record(
        &mut self,
        depth: usize,
        line: u32,
        kind: Syntax<'a>,
        hidden: &HiddenInsets,
    ) -> Option<BlockId> {
        // A deeper block can be a sibling of a paragraph. End the
        // paragraph even though the block itself has no address.
        if !matches!(kind, Syntax::Block { .. }) {
            return None;
        }
        self.open(depth, line, Tag::parse(kind), hidden)
    }

    fn open(
        &mut self,
        depth: usize,
        line: u32,
        name: Option<(Tag, &'a str)>,
        hidden: &HiddenInsets,
    ) -> Option<BlockId> {
        self.close(depth);
        let (tag, args) = name?;
        let node = NodeId::from_index(self.names.len());
        let (parent, boundary) = self
            .open
            .last()
            .map_or((node, None), |&(_, id, owner)| (id, owner));
        let private = tag == Tag::Inset && hidden.hidden(line, tag.name(), Some(args));
        let boundary = self.index.visibility.record(node, boundary, private);
        let start = node.index() as u32;
        self.names.push((tag, args));
        self.index.links.push(Link {
            parent,
            start,
            end: start,
        });
        self.index.record(tag, args, start);
        self.open.push((depth, node, boundary));
        Some(BlockId(node))
    }

    fn close(&mut self, depth: usize) {
        while self.open.last().is_some_and(|&(start, ..)| start >= depth) {
            let (_, node, _) = self.open.pop().unwrap();
            self.index.links[node.index()].end = self.names.len() as u32;
        }
    }

    pub fn finish(&mut self) {
        self.close(0);
    }

    /// The range counts every nested inset and layout, even hidden or
    /// deleted ones. Without either, only direct text can match this layout.
    pub fn is_leaf_layout(&self, block: BlockId) -> bool {
        let i = block.0.index();
        self.names[i].0 == Tag::Layout && self.index.links[i].end as usize == i + 1
    }

    pub fn selector(&self, block: BlockId) -> String {
        selector(self, block.0, &self.index)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::address::{build_query_index, node_selector};
    use crate::parser::{parse, visit_document};
    use proptest::prelude::*;

    #[test]
    fn visible_owners_keep_their_addresses_when_skipping_other_nodes() {
        let source = include_str!("../../tests/fixtures/Synthetic/find_accepted_prose.lyx");
        let doc = parse(source, false).unwrap();
        let index = build_query_index(&doc, doc.root());
        let hidden = HiddenInsets::scan(source).unwrap();
        let mut addresses = SourceAddresses::default();
        let mut blocks = Vec::new();
        let mut i = 0;
        visit_document(source, |depth, line, kind| {
            i += 1;
            let node = NodeId::from_index(i);
            if let Some(block) = addresses.record(depth, line, kind, &hidden)
                && index.visibility.is_visible(node)
            {
                blocks.push((node, block));
            }
        })
        .unwrap();
        addresses.finish();
        assert!(!blocks.is_empty());
        for (node, block) in blocks {
            assert_eq!(addresses.selector(block), node_selector(&doc, node, &index));
        }
    }

    proptest! {
        #[test]
        fn nested_scoped_addresses_include_every_enclosing_private_owner(
            kinds in prop::collection::vec(0..8usize, 1..12),
            inverted in any::<bool>(),
            selected in any::<bool>(),
            indent in 0..5usize,
            blanks in 0..3usize,
        ) {
            let mut text = String::from("\\begin_layout Plain Layout\nleaf\n\\end_layout\n");
            for &i in &kinds {
                let kind = [
                    "Note Note",
                    "Note Comment",
                    "Flex Emph",
                    "Foot",
                    "Branch Key",
                    "Branch Missing",
                    "Caption Standard",
                    "Box Boxed",
                ][i];
                text = format!(
                    "\\begin_layout Plain Layout\ninner\n\\begin_inset {kind}\ninverted {inverted}\n{text}\\end_inset\n\\end_layout\n"
                );
            }
            let nested = format!(
                "{}{}{}{}",
                "\n".repeat(blanks),
                "\\begin_deeper\n".repeat(indent),
                text,
                "\\end_deeper\n".repeat(indent)
            );
            let source = format!(
                "#LyX\n\\begin_document\n\\begin_header\n\\branch Key\n\\selected {selected}\n\\end_branch\n\\end_header\n\\begin_body\n{text}{nested}\\end_body\n\\end_document"
            );
            let doc = parse(&source, false).unwrap();
            let full = build_query_index(&doc, doc.root());
            let hidden = HiddenInsets::scan(&source).unwrap();
            let mut short = SourceAddresses::default();
            let mut blocks = Vec::new();
            let mut next = 0;
            visit_document(&source, |depth, line, kind| {
                next += 1;
                if let Some(id) = short.record(depth, line, kind, &hidden) {
                    blocks.push((NodeId::from_index(next), id));
                }
            })
            .unwrap();
            short.finish();
            for (node, block) in blocks {
                prop_assert_eq!(short.selector(block), node_selector(&doc, node, &full));
            }
        }
    }
}
