//! A search result only needs layout and inset ancestors. All occurrences
//! count towards an ordinal, even those in a deleted or hidden paragraph.
use super::{Link, Names, QueryIndex, Tag, selector};
use crate::ast::{NodeId, Syntax};

#[derive(Clone, Copy)]
pub(crate) struct BlockId(NodeId);

#[derive(Default)]
pub(crate) struct SourceAddresses<'a> {
    names: Vec<(Tag, &'a str)>,
    open: Vec<(usize, NodeId)>,
    index: QueryIndex,
}

impl Names for SourceAddresses<'_> {
    fn name(&self, node: NodeId) -> Option<(Tag, &str)> {
        self.names.get(node.index()).copied()
    }
}

impl<'a> SourceAddresses<'a> {
    pub fn record(&mut self, depth: usize, kind: Syntax<'a>) -> Option<BlockId> {
        let (tag, args) = Tag::parse(kind)?;
        self.close(depth);
        let node = NodeId::from_index(self.names.len());
        let parent = self.open.last().map_or(node, |&(_, id)| id);
        let start = node.index() as u32;
        self.names.push((tag, args));
        self.index.links.push(Link {
            parent,
            start,
            end: start,
        });
        self.index.record(tag, args, start);
        self.open.push((depth, node));
        Some(BlockId(node))
    }

    fn close(&mut self, depth: usize) {
        while self.open.last().is_some_and(|&(start, _)| start >= depth) {
            let (_, node) = self.open.pop().unwrap();
            self.index.links[node.index()].end = self.names.len() as u32;
        }
    }

    pub fn finish(&mut self) {
        self.close(0);
    }

    /// The search scanner has already excluded non-output insets. Only
    /// visible owners can be addressed without an explicit hidden scope.
    pub fn visible_selector(&self, block: BlockId) -> String {
        selector(self, block.0, &self.index).to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::address::{build_query_index, node_selector};
    use crate::parser::{parse, visit_document};

    #[test]
    fn visible_owners_keep_their_addresses_when_skipping_other_nodes() {
        let source = include_str!("../../tests/fixtures/Synthetic/find_accepted_prose.lyx");
        let doc = parse(source, false).unwrap();
        let index = build_query_index(&doc, doc.root());
        let mut addresses = SourceAddresses::default();
        let mut blocks = Vec::new();
        let mut i = 0;
        visit_document(source, |depth, _, kind| {
            i += 1;
            let node = NodeId::from_index(i);
            if let Some(block) = addresses.record(depth, kind)
                && index.visibility.is_visible(node)
            {
                blocks.push((node, block));
            }
        })
        .unwrap();
        addresses.finish();
        assert!(!blocks.is_empty());
        for (node, block) in blocks {
            assert_eq!(
                addresses.visible_selector(block),
                node_selector(&doc, node, &index)
            );
        }
    }
}
