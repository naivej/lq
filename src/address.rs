//! Full-document selectors for nodes reported by the CLI and Preview.

mod blocks;

use crate::ast::{Document, NodeId, Syntax};
use crate::text_utils::{NonOutputIndex, args_match_selector, document_branches, hidden_inset};
pub(crate) use blocks::{BlockId, Openings, SourceAddresses};
use std::collections::HashMap;
use std::fmt::{self, Write};
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Tag {
    Layout,
    Inset,
}

impl Tag {
    fn parse(kind: Syntax<'_>) -> Option<(Self, &str)> {
        let Syntax::Block { tag, args, .. } = kind else {
            return None;
        };
        let tag = match tag {
            "layout" => Self::Layout,
            "inset" => Self::Inset,
            _ => return None,
        };
        Some((tag, args.unwrap_or("").trim()))
    }

    fn name(self) -> &'static str {
        match self {
            Self::Layout => "layout",
            Self::Inset => "inset",
        }
    }
}

trait Names {
    fn name(&self, node: NodeId) -> Option<(Tag, &str)>;

    fn inset(&self, node: NodeId) -> Option<&str> {
        self.name(node)
            .and_then(|(tag, args)| (tag == Tag::Inset).then_some(args))
    }
}

impl Names for Document {
    fn name(&self, node: NodeId) -> Option<(Tag, &str)> {
        Tag::parse(self.kind(node))
    }
}

#[derive(Clone, Copy)]
struct Link {
    parent: NodeId,
    start: u32,
    end: u32,
}

#[derive(Default)]
pub(crate) struct QueryIndex {
    pub(crate) visibility: NonOutputIndex,
    links: Vec<Link>,
    // Preorder positions, independent of the document's allocation order.
    candidates: HashMap<Tag, HashMap<String, Occurrences>>,
}

struct Occurrences {
    label: Arc<str>,
    positions: Vec<u32>,
}

/// Selectors with the same label can share all but their final ordinal.
/// Keep that rank separate until a caller actually needs selector text.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Selector {
    pub label: Arc<str>,
    // Zero means a unique nested selector that needs no nth-match.
    pub rank: u32,
    // Bytes after the last ranked component, normally zero.
    pub tail: u32,
}

impl Selector {
    pub(crate) fn literal(label: &str) -> Self {
        Self {
            label: label.into(),
            rank: 0,
            tail: 0,
        }
    }
}

impl fmt::Display for Selector {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (label, tail) = self.label.split_at(self.label.len() - self.tail as usize);
        f.write_str(label)?;
        if self.rank != 0 {
            write!(f, ":nth-match({})", self.rank)?;
        }
        f.write_str(tail)
    }
}

pub(crate) fn build_query_index(doc: &Document, root: NodeId) -> QueryIndex {
    fn walk(
        doc: &Document,
        node: NodeId,
        parent: NodeId,
        boundary: Option<NodeId>,
        branches: &HashMap<String, bool>,
        index: &mut QueryIndex,
        next: &mut u32,
    ) {
        let start = *next;
        *next += 1;
        let data = doc.view(node);
        let mut hidden = false;
        if let Some((tag, args)) = Tag::parse(data.kind) {
            index.record(tag, args, start);
            hidden = tag == Tag::Inset && hidden_inset(doc, node, args, branches);
        }
        let boundary = index.visibility.record(node, boundary, hidden);
        for &child in data.children {
            walk(doc, child, node, boundary, branches, index, next);
        }
        index.links[node.index()] = Link {
            parent,
            start,
            end: *next,
        };
    }
    let mut index = QueryIndex {
        visibility: NonOutputIndex::default(),
        links: vec![
            Link {
                parent: root,
                start: 0,
                end: 0
            };
            doc.node_count()
        ],
        candidates: HashMap::new(),
    };
    walk(
        doc,
        root,
        root,
        None,
        &document_branches(doc),
        &mut index,
        &mut 0,
    );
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
    fn record(&mut self, tag: Tag, args: &str, start: u32) {
        let candidates = self.candidates.entry(tag).or_default();
        // Addresses use bare tags, first arguments or the complete argument.
        // Formula bodies can be large and are never part of an address.
        let first = args.split(' ').next().unwrap_or("");
        let keys = ["", first, selector_arg(tag, args)];
        for (i, key) in keys.into_iter().enumerate() {
            if !keys[..i].contains(&key) {
                if let Some(hits) = candidates.get_mut(key) {
                    hits.positions.push(start);
                } else {
                    let label = if key.is_empty() {
                        tag.name().into()
                    } else {
                        format!("{}[{key}]", tag.name()).into()
                    };
                    candidates.insert(
                        key.to_owned(),
                        Occurrences {
                            label,
                            positions: vec![start],
                        },
                    );
                }
            }
        }
    }

    /// Includes hidden and deleted occurrences. The reading pane can
    /// expand these too, so callers may need resources for them.
    pub(crate) fn has_inset(&self, name: &str) -> bool {
        self.candidates
            .get(&Tag::Inset)
            .is_some_and(|keys| keys.contains_key(name))
    }

    pub(crate) fn ancestors(&self, node: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        std::iter::successors(Some(node), |&id| {
            let link = self.links.get(id.index())?;
            (link.start < link.end && link.parent != id).then_some(link.parent)
        })
        .skip(1)
    }

    /// Entries for one subtree, excluding the owner itself. The catalog
    /// must follow document preorder, even when node IDs do not.
    pub(crate) fn descendants<T>(
        &self,
        owner: NodeId,
        ordered: &[T],
        node: impl Fn(&T) -> NodeId,
    ) -> std::ops::Range<usize> {
        let span = self.links[owner.index()];
        let offset = |entry: &T| self.links[node(entry).index()].start;
        let first = ordered.partition_point(|e| offset(e) <= span.start);
        let count = ordered[first..].partition_point(|e| offset(e) < span.end);
        first..first + count
    }

    fn add_layout_ancestors(&self, doc: &impl Names, node: NodeId, path: &mut Vec<NodeId>) {
        if let Some(owner) = self.ancestors(node).find(|&id| doc.inset(id).is_some()) {
            let kind = doc.inset(owner).unwrap_or("");
            let containers: &[&str] = match kind.split(' ').next() {
                Some("Text") => &["Tabular"],
                Some("Caption") => &["Float", "Tabular", "Wrap", "listings"],
                Some("Argument") => &["Nomenclature"],
                Some("Flex") => {
                    if let Some(host) = self
                        .ancestors(owner)
                        .find(|&id| matches!(doc.name(id), Some((Tag::Layout, _))))
                    {
                        self.add_layout_ancestors(doc, host, path);
                        path.push(host);
                    }
                    &[]
                }
                _ => &[],
            };
            if !containers.is_empty()
                && let Some(container) = self.ancestors(owner).find(|&id| {
                    let args = doc.inset(id);
                    containers
                        .iter()
                        .any(|kind| args_match_selector(args, kind))
                })
            {
                path.push(container);
            }
            path.push(owner);
        }
    }

    fn part(&self, doc: &impl Names, node: NodeId, parent: Option<NodeId>) -> Selector {
        let (tag, args) = doc.name(node).expect("addressable layout or inset");
        let arg = selector_arg(tag, args);
        let hits = &self.candidates[&tag][arg];
        let ordered = &hits.positions;
        let choices = match parent {
            Some(id) => {
                let span = self.links[id.index()];
                let start = ordered.partition_point(|&pos| pos <= span.start);
                let end = ordered.partition_point(|&pos| pos < span.end);
                &ordered[start..end]
            }
            None => ordered,
        };
        let start = self.links[node.index()].start;
        let rank = if parent.is_none() || choices.len() > 1 {
            choices.partition_point(|&pos| pos < start) as u32 + 1
        } else {
            0
        };
        Selector {
            label: hits.label.clone(),
            rank,
            tail: 0,
        }
    }
}

pub(crate) fn node_selector(doc: &Document, node: NodeId, index: &QueryIndex) -> String {
    selector(doc, node, index)
}

fn selector(doc: &impl Names, node: NodeId, index: &QueryIndex) -> String {
    let mut out = String::new();
    let mut path = Vec::new();
    let (parents, leaf) = parts(doc, node, index, &mut path);
    for part in parents {
        write!(out, "{part} ").unwrap();
    }
    write!(out, "{leaf}").unwrap();
    out
}

// Use the same ancestor path and local ranks for public CLI addresses
// and for Preview's shared labels.
fn parts<'a>(
    doc: &'a impl Names,
    node: NodeId,
    index: &'a QueryIndex,
    path: &'a mut Vec<NodeId>,
) -> (impl ExactSizeIterator<Item = Selector> + 'a, Selector) {
    path.clear();
    path.extend(index.visibility.enclosing(node).filter(|&id| id != node));
    if matches!(doc.name(node), Some((Tag::Layout, _))) {
        index.add_layout_ancestors(doc, node, path);
    } else if doc.inset(node) == Some("Graphics")
        && let Some(owner) = index.ancestors(node).find(|&id| {
            let args = doc.inset(id);
            args_match_selector(args, "Float") || args_match_selector(args, "Wrap")
        })
    {
        path.push(owner);
    }
    path.sort_unstable_by_key(|id| index.links[id.index()].start);
    path.dedup();
    let leaf = index.part(doc, node, path.last().copied());
    let mut parent = None;
    let parents = path.iter().map(move |&id| {
        let part = index.part(doc, id, parent);
        parent = Some(id);
        part
    });
    (parents, leaf)
}

/// Repeated cells and notes often vary only in the rank of an enclosing
/// inset. Keep the last nested label, including any unranked suffix. A
/// change of document is safe because sharing compares the complete text.
#[derive(Default)]
pub(crate) struct Addresses {
    path: Vec<NodeId>,
    parts: Vec<Selector>,
    text: String,
    last: Option<Arc<str>>,
}

impl Addresses {
    pub(crate) fn address(&mut self, doc: &Document, node: NodeId, index: &QueryIndex) -> Selector {
        let (parents, leaf) = parts(doc, node, index, &mut self.path);
        if parents.len() == 0 {
            return leaf;
        }
        self.parts.clear();
        self.parts.extend(parents);
        self.parts.push(leaf);
        // The outermost component always has a global rank.
        let variable = self.parts.iter().rposition(|part| part.rank != 0).unwrap();
        self.text.clear();
        let mut split = 0;
        for (i, part) in self.parts.iter().enumerate() {
            if i > 0 {
                self.text.push(' ');
            }
            if i == variable {
                self.text.push_str(&part.label);
                split = self.text.len();
            } else {
                write!(self.text, "{part}").unwrap();
            }
        }
        let Ok(tail) = u32::try_from(self.text.len() - split) else {
            return Selector::literal(&selector(doc, node, index));
        };
        if self.last.as_deref() != Some(&self.text) {
            self.last = Some(self.text.as_str().into());
        }
        Selector {
            label: self.last.as_ref().unwrap().clone(),
            rank: self.parts[variable].rank,
            tail,
        }
    }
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
        let mut pending = vec![doc.root()];
        while let Some(node) = pending.pop() {
            pending.extend_from_slice(doc.children(node));
            if doc.name(node).is_none() {
                continue;
            }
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
