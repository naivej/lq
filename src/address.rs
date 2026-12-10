//! Full-document selectors for nodes reported by the CLI and Preview.

use crate::ast::{Document, NodeId, NodeKind};
use crate::text_utils::{NonOutputIndex, args_match_selector, inset_args};
use std::collections::HashMap;
use std::ops::Range;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Tag {
    Layout,
    Inset,
}

impl Tag {
    fn of(doc: &Document, node: NodeId) -> Option<(Self, &str)> {
        let NodeKind::Block { tag, args, .. } = &doc.node(node).kind else {
            return None;
        };
        let tag = match tag.as_str() {
            "layout" => Self::Layout,
            "inset" => Self::Inset,
            _ => return None,
        };
        Some((tag, args.as_deref().unwrap_or("").trim()))
    }

    fn name(self) -> &'static str {
        match self {
            Self::Layout => "layout",
            Self::Inset => "inset",
        }
    }
}

pub(crate) struct QueryIndex {
    pub(crate) visibility: NonOutputIndex,
    parents: HashMap<NodeId, NodeId>,
    spans: HashMap<NodeId, Range<usize>>,
    candidates: HashMap<Tag, HashMap<String, Vec<NodeId>>>,
}

pub(crate) fn build_query_index(doc: &Document, root: NodeId) -> QueryIndex {
    fn walk(doc: &Document, node: NodeId, next: &mut usize, index: &mut QueryIndex) {
        let start = *next;
        *next += 1;
        if let Some((tag, args)) = Tag::of(doc, node) {
            let candidates = index.candidates.entry(tag).or_default();
            let first = args.split(' ').next().unwrap_or("");
            let keys = ["", first, args];
            for (i, key) in keys.into_iter().enumerate() {
                if keys[..i].contains(&key) {
                    continue;
                }
                candidates.entry(key.to_owned()).or_default().push(node);
            }
        }
        for &child in &doc.node(node).children {
            index.parents.insert(child, node);
            walk(doc, child, next, index);
        }
        index.spans.insert(node, start..*next);
    }
    let mut index = QueryIndex {
        visibility: NonOutputIndex::new(doc, root),
        parents: HashMap::new(),
        spans: HashMap::new(),
        candidates: HashMap::new(),
    };
    walk(doc, root, &mut 0, &mut index);
    index
}

fn selector_arg(tag: Tag, args: &str) -> &str {
    let first = args.split(' ').next().unwrap_or("");
    if tag == Tag::Inset && first == "Formula" {
        return first;
    }
    // A tag or its first argument can still address names with selector delimiters.
    let usable = |s: &str| !s.contains(['[', ']', '"', '\'', '=']);
    if usable(args) {
        args
    } else if usable(first) {
        first
    } else {
        ""
    }
}

impl QueryIndex {
    pub(crate) fn ancestors(&self, node: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        std::iter::successors(self.parents.get(&node).copied(), |id| {
            self.parents.get(id).copied()
        })
    }

    fn add_layout_path(&self, doc: &Document, node: NodeId, path: &mut Vec<NodeId>) {
        if let Some(owner) = self
            .ancestors(node)
            .find(|&id| inset_args(doc, id).is_some())
        {
            let kind = inset_args(doc, owner).unwrap_or("");
            if kind == "Text" {
                if let Some(table) = self
                    .ancestors(owner)
                    .find(|&id| args_match_selector(inset_args(doc, id), "Tabular"))
                {
                    path.push(table);
                }
            } else if args_match_selector(Some(kind), "Caption") {
                if let Some(float) = self.ancestors(owner).find(|&id| {
                    let args = inset_args(doc, id);
                    args_match_selector(args, "Float") || args_match_selector(args, "Tabular")
                }) {
                    path.push(float);
                }
            } else if args_match_selector(Some(kind), "Flex")
                && let Some(host) = self
                    .ancestors(owner)
                    .find(|&id| matches!(Tag::of(doc, id), Some((Tag::Layout, _))))
            {
                self.add_layout_path(doc, host, path);
            }
            path.push(owner);
        }
        path.push(node);
    }

    fn part(&self, doc: &Document, node: NodeId, parent: Option<NodeId>) -> String {
        let (tag, args) = Tag::of(doc, node).expect("addressable layout or inset");
        let arg = selector_arg(tag, args);
        let label = if arg.is_empty() {
            tag.name().to_owned()
        } else {
            format!("{}[{arg}]", tag.name())
        };
        let ordered = &self.candidates[&tag][arg];
        let choices = match parent {
            Some(id) => {
                let span = &self.spans[&id];
                let start = ordered.partition_point(|id| self.spans[id].start <= span.start);
                let end = ordered.partition_point(|id| self.spans[id].start < span.end);
                &ordered[start..end]
            }
            None => ordered,
        };
        let start = self.spans[&node].start;
        let rank = choices.partition_point(|id| self.spans[id].start < start) + 1;
        if parent.is_none() || choices.len() > 1 {
            format!("{label}:nth-match({rank})")
        } else {
            label
        }
    }
}

pub(crate) fn node_selector(doc: &Document, node: NodeId, index: &QueryIndex) -> String {
    let mut path: Vec<_> = index.visibility.enclosing(node).collect();
    if matches!(Tag::of(doc, node), Some((Tag::Layout, _))) {
        index.add_layout_path(doc, node, &mut path);
    } else {
        if inset_args(doc, node) == Some("Graphics")
            && let Some(owner) = index.ancestors(node).find(|&id| {
                let args = inset_args(doc, id);
                args_match_selector(args, "Float") || args_match_selector(args, "Wrap")
            })
        {
            path.push(owner);
        }
        path.push(node);
    }
    path.sort_unstable_by_key(|id| index.spans[id].start);
    path.dedup();
    let mut parent = None;
    let mut parts = Vec::with_capacity(path.len());
    for id in path {
        parts.push(index.part(doc, id, parent));
        parent = Some(id);
    }
    parts.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{parse, query};

    #[test]
    fn generated_selectors_resolve_each_original_owner() {
        let source = include_str!("../tests/fixtures/Synthetic/find_accepted_prose.lyx");
        let doc = parse(source, false).unwrap();
        let index = build_query_index(&doc, doc.root());
        for &node in index
            .spans
            .keys()
            .filter(|&&id| Tag::of(&doc, id).is_some())
        {
            let at = node_selector(&doc, node, &index);
            assert_eq!(query(&doc, &at).unwrap(), [node], "{at}");
        }
    }

    #[test]
    fn nested_hidden_table_cells_keep_unique_addresses() {
        let doc = parse(
            r#"#LyX 2.5 created this file.
\begin_document
\begin_header
\branch draft
\selected 0
\end_branch
\end_header
\begin_body
\begin_layout Standard
same
\begin_inset Note Note
\begin_layout Plain Layout
\begin_inset Branch draft
\begin_layout Plain Layout
\begin_inset Tabular
\begin_inset Text
\begin_layout Plain Layout
same
\end_layout
\begin_layout Plain Layout
same
\end_layout
\end_inset
\end_inset
\end_layout
\end_inset
\end_layout
\end_inset
\end_layout
\begin_layout Standard
same
\end_layout
\end_body
\end_document
"#,
            false,
        )
        .unwrap();
        let index = build_query_index(&doc, doc.root());
        let visible = query(&doc, "layout[Standard]").unwrap();
        for (i, &node) in visible.iter().enumerate() {
            assert_eq!(
                node_selector(&doc, node, &index),
                format!("layout[Standard]:nth-match({})", i + 1)
            );
        }
        let cells = query(
            &doc,
            "inset[Note Note] inset[Branch draft] inset[Tabular] inset[Text] layout",
        )
        .unwrap();
        assert_eq!(cells.len(), 2);
        for (i, node) in cells.into_iter().enumerate() {
            let address = node_selector(&doc, node, &index);
            assert_eq!(
                address,
                format!(
                    "inset[Note Note]:nth-match(1) inset[Branch draft] inset[Tabular] inset[Text] layout[Plain Layout]:nth-match({})",
                    i + 1
                )
            );
            assert_eq!(query(&doc, &address).unwrap(), [node]);
        }
    }
}
