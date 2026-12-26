//! Accepted text with searchable spans and their source nodes.

use crate::ast::{Document, NodeId, NodeKind, Syntax};
use crate::excerpt::inset_excerpt;
use crate::text_utils::branches::HiddenInsets;
use crate::text_utils::{
    ChangeContext, TextRegion, TraversalState, document_branches, inset_args, is_non_output_inset,
    special_char_spans, traversal_region,
};
use std::collections::HashMap;
use std::ops::Range;

#[derive(Debug, PartialEq, Eq)]
pub struct SourceSlice {
    pub node: NodeId,
    /// Unicode scalar positions in the projection's text.
    pub chars: Range<usize>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct SearchableRun {
    pub bytes: Range<usize>,
    pub chars: Range<usize>,
    pub sources: Vec<SourceSlice>,
}

#[derive(Debug, Default)]
pub struct ProseProjection {
    pub text: String,
    pub runs: Vec<SearchableRun>,
    pub(crate) markers: Vec<SourceSlice>,
    characters: usize,
    continue_run: bool,
}

impl ProseProjection {
    fn append_text(&mut self, node: NodeId, text: &str) {
        if text.is_empty() {
            return;
        }
        let start_byte = self.text.len();
        let start_char = self.characters;
        self.append(text);
        let bytes = start_byte..self.text.len();
        let chars = start_char..self.characters;
        let source = SourceSlice {
            node,
            chars: chars.clone(),
        };
        if self.continue_run
            && let Some(run) = self.runs.last_mut()
        {
            run.bytes.end = bytes.end;
            run.chars.end = chars.end;
            if let Some(last) = run.sources.last_mut()
                && last.node == node
            {
                last.chars.end = source.chars.end;
            } else {
                run.sources.push(source);
            }
        } else {
            self.runs.push(SearchableRun {
                bytes,
                chars,
                sources: vec![source],
            });
        }
        self.continue_run = true;
    }

    fn append(&mut self, text: &str) {
        self.characters += text.chars().count();
        self.text.push_str(text);
    }

    fn append_marker(&mut self, node: NodeId, text: &str) {
        let start = self.characters + text[..text.len() - text.trim_start().len()].chars().count();
        self.append(text);
        self.markers.push(SourceSlice {
            node,
            chars: start..start + text.trim().chars().count(),
        });
    }
}

/// Emit the direct prose of one node. A non-text inset separates runs
/// even when it is deleted and has no visible marker in the excerpt.
pub(crate) fn search_text<'a>(
    kind: Syntax<'a>,
    accepted: bool,
    mut append: impl FnMut(&'a str),
) -> Option<&'a str> {
    match kind {
        Syntax::Text(text) if accepted => {
            let mut cursor = 0;
            for (start, end, name) in special_char_spans(text) {
                append(&text[cursor..start]);
                append(quick_find_special_char(name));
                cursor = end;
            }
            append(&text[cursor..]);
        }
        Syntax::Property {
            key: "SpecialChar",
            value,
        } if accepted => {
            append(quick_find_special_char(value.unwrap_or("")));
        }
        Syntax::Property {
            key: "backslash", ..
        } if accepted => append("\\"),
        Syntax::Block {
            tag: "inset", args, ..
        } => {
            let kind = args.unwrap_or("").trim();
            let Some(character) = quick_find_inset_char(kind) else {
                return Some(kind);
            };
            if accepted {
                append(character);
            }
        }
        _ => {}
    }
    None
}

enum Visibility<'a> {
    Tree(HashMap<String, bool>),
    Scanned(&'a HiddenInsets),
}

pub struct Prose<'a> {
    doc: &'a Document,
    visibility: Visibility<'a>,
}

impl<'a> Prose<'a> {
    pub fn new(doc: &'a Document) -> Self {
        Self {
            doc,
            visibility: Visibility::Tree(document_branches(doc)),
        }
    }

    pub(crate) fn scanned(doc: &'a Document, hidden: &'a HiddenInsets) -> Self {
        Self {
            doc,
            visibility: Visibility::Scanned(hidden),
        }
    }

    /// Project one layout or ERT inset. Nested layouts are separate search targets.
    pub fn project(&self, node: NodeId, inherited: &TraversalState) -> ProseProjection {
        if traversal_region(inherited) == TextRegion::Deleted {
            return ProseProjection::default();
        }
        self.accepted(node)
    }

    /// A visible owner's children start in the accepted region. Inserted
    /// and unchanged prose have identical search and excerpt semantics.
    pub(crate) fn accepted(&self, node: NodeId) -> ProseProjection {
        if inset_args(self.doc, node) == Some("ERT") {
            return project_ert(self.doc, node);
        }
        let mut projection = ProseProjection::default();
        let mut state = ChangeContext::CURRENT;
        for &child in &self.doc.node(node).children {
            let kind = self.doc.node(child).kind.syntax();
            let accepted = !state.deleted();
            if let Some(args) = search_text(kind, accepted, |s| projection.append_text(child, s)) {
                projection.continue_run = false;
                if accepted {
                    let hidden = match &self.visibility {
                        Visibility::Tree(branches) => {
                            is_non_output_inset(self.doc, child, branches)
                        }
                        Visibility::Scanned(index) => index.hidden(
                            self.doc.line(child).unwrap_or_default(),
                            "inset",
                            Some(args),
                        ),
                    };
                    projection.append_marker(
                        child,
                        &inset_excerpt(self.doc, child, args, usize::MAX, |_, owner, budget| {
                            if hidden {
                                String::new()
                            } else {
                                self.inset_prose(owner, budget)
                            }
                        }),
                    );
                }
            }
            if let Syntax::Property { key, .. } = kind {
                state.advance(key);
            }
        }
        projection
    }

    fn inset_prose(&self, inset: NodeId, limit: usize) -> String {
        let mut text = String::new();
        let mut state = ChangeContext::CURRENT;
        for &child in &self.doc.node(inset).children {
            if text.len() >= limit {
                break;
            }
            let layout = match &self.doc.node(child).kind {
                NodeKind::Property { key, .. } => {
                    state.advance(key);
                    continue;
                }
                NodeKind::Block { tag, .. } if tag == "layout" || tag == "deeper" => {
                    tag == "layout"
                }
                _ => continue,
            };
            if state.deleted() {
                continue;
            }
            let prose = if layout {
                self.accepted(child).text
            } else {
                self.inset_prose(child, limit - text.len())
            };
            if !prose.is_empty() {
                if !text.is_empty() {
                    text.push('\n');
                }
                text.push_str(&prose);
            }
        }
        text
    }
}

fn quick_find_inset_char(kind: &str) -> Option<&'static str> {
    if let Some(code) = kind.strip_prefix("Quotes ") {
        Some(if code.ends_with('s') { "'" } else { "\"" })
    } else if kind == "space" || kind.starts_with("space ") {
        Some(" ")
    } else {
        None
    }
}

fn quick_find_special_char(name: &str) -> &str {
    match name {
        "hyphenation" | "softhyphen" | "allowbreak" | "ligaturebreak" | "noboundary"
        | "noboundry" => "",
        "endofsentence" => ".",
        "ldots" | "dots" => "…",
        "menuseparator" | "menu-separator" => "->",
        "slash" | "breakableslash" => "/",
        "nobreakdash" => "‑",
        "endash" => "–",
        "emdash" => "—",
        "LaTeX2e" => "LaTeX2ε",
        _ => name,
    }
}

fn project_ert(doc: &Document, node: NodeId) -> ProseProjection {
    let mut projection = ProseProjection::default();
    visit_ert(doc, node, |id, text| projection.append_text(id, text));
    projection
}

/// Command offsets are bytes. Preserve each contributing LyX line once,
/// independent of its length or the number of Unicode scalars in it.
pub(crate) fn ert_source_parts(
    doc: &Document,
    node: NodeId,
) -> (String, Vec<(Range<usize>, NodeId)>) {
    let mut tex = String::new();
    let mut spans = Vec::new();
    visit_ert(doc, node, |id, text| {
        if !text.is_empty() {
            let start = tex.len();
            tex.push_str(text);
            spans.push((start..tex.len(), id));
        }
    });
    (tex, spans)
}

/// Read and Preview need the TeX without search runs or per-line offsets.
pub(crate) fn ert_text(doc: &Document, node: NodeId) -> String {
    let mut tex = String::new();
    visit_ert(doc, node, |_, text| tex.push_str(text));
    tex
}

fn visit_ert(doc: &Document, node: NodeId, mut append: impl FnMut(NodeId, &str)) {
    let mut lines = ErtLines::default();
    for &child in &doc.node(node).children {
        if let NodeKind::Text { text } = &doc.node(child).kind
            && let Some(part) = lines.next(text)
        {
            append(child, part);
        }
    }
}

/// ERT is opaque to the LyX scanner. Decode the embedded lines here for
/// all its consumers, including counts that don't need a source map.
#[derive(Default)]
pub(crate) struct ErtLines {
    started: bool,
    inside_layout: bool,
}

impl ErtLines {
    pub(crate) fn next<'a>(&mut self, text: &'a str) -> Option<&'a str> {
        if text.starts_with("\\begin_layout ") {
            self.inside_layout = true;
            return std::mem::replace(&mut self.started, true).then_some("\n");
        }
        if text == "\\end_layout" {
            self.inside_layout = false;
        }
        self.inside_layout
            .then_some(if text == "\\backslash" { "\\" } else { text })
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct SentenceExcerpt {
    pub text: String,
    pub start: usize,
    pub end: usize,
}

/// Return a bounded sentence excerpt with the target's offsets in the excerpt.
pub fn extract_sentence_excerpt(
    prose: &ProseProjection,
    target: Range<usize>,
    max_chars: usize,
) -> Option<SentenceExcerpt> {
    Sentences::new(&prose.text).excerpt(target, max_chars)
}

/// Index one projected paragraph once for all the references it contains.
/// The search runs and their source slices can be released immediately.
pub(crate) struct MarkerExcerpts {
    sentences: Sentences,
    markers: Vec<SourceSlice>,
}

impl MarkerExcerpts {
    pub(crate) fn new(mut prose: ProseProjection) -> Self {
        prose.markers.sort_unstable_by_key(|m| m.node.index());
        Self {
            sentences: Sentences::new(&prose.text),
            markers: prose.markers,
        }
    }

    pub(crate) fn excerpt(&self, node: NodeId, max_chars: usize) -> Option<SentenceExcerpt> {
        let index = self
            .markers
            .binary_search_by_key(&node.index(), |m| m.node.index())
            .ok()?;
        self.sentences
            .excerpt(self.markers[index].chars.clone(), max_chars)
    }
}

struct Sentences {
    chars: Vec<char>,
    ends: Vec<usize>,
}

impl Sentences {
    fn new(text: &str) -> Self {
        let chars: Vec<_> = text.chars().collect();
        let ends = chars
            .iter()
            .enumerate()
            .filter_map(|(i, &ch)| {
                (matches!(ch, '.' | '?' | '!' | '\n' | '。' | '？' | '！')
                    && chars.get(i + 1).is_none_or(|next| next.is_whitespace()))
                .then_some(i + 1)
            })
            .collect();
        Self { chars, ends }
    }

    fn excerpt(&self, target: Range<usize>, max_chars: usize) -> Option<SentenceExcerpt> {
        let Self { chars, ends } = self;
        if target.start > target.end || target.end > chars.len() || target.len() > max_chars {
            return None;
        }
        let first = ends.partition_point(|&end| end <= target.start);
        let mut start = ends[..first].last().copied().unwrap_or(0);
        // A nonempty target ending at punctuation belongs to that sentence.
        let last = ends.partition_point(|&end| end < target.end).max(first);
        let mut end = ends.get(last).copied().unwrap_or(chars.len());
        while start < target.start && chars[start].is_whitespace() {
            start += 1;
        }
        while end > target.end && chars[end - 1].is_whitespace() {
            end -= 1;
        }
        if end - start > max_chars {
            let left_context = (max_chars - target.len()) / 2;
            start = target
                .start
                .saturating_sub(left_context)
                .clamp(start, end - max_chars);
            end = start + max_chars;
        }
        Some(SentenceExcerpt {
            text: chars[start..end].iter().collect(),
            start: target.start - start,
            end: target.end - start,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{build_traversal_state_index, parse, query};

    #[test]
    fn accepted_run_maps_each_slice_to_its_source_node() {
        let doc = parse(
            include_str!("../tests/fixtures/Synthetic/find_accepted_prose.lyx"),
            false,
        )
        .unwrap();
        let nodes = query(&doc, "layout[Standard]:contains('Tracked accepted phrase')").unwrap();
        assert_eq!(nodes.len(), 1);
        let states = build_traversal_state_index(&doc, doc.root());
        let projection = Prose::new(&doc).project(nodes[0], &states[&nodes[0]]);
        let run = &projection.runs[0];
        assert_eq!(run.chars, 0..24);
        assert_eq!(run.sources[0].chars, 0..7);
        assert_eq!(run.sources[1].chars, 7..23);
        assert!(matches!(&doc.node(run.sources[1].node).kind,
            NodeKind::Text { text } if text == " accepted phrase"));
    }

    #[test]
    fn excerpt_retains_unicode_offsets_when_bounded() {
        let text = "Earlier sentence. Café 🙂 has the label. Later sentence.";
        let prose = ProseProjection {
            text: text.into(),
            ..ProseProjection::default()
        };
        let start = text[..text.find("label").unwrap()].chars().count();
        let span = start..start + 5;
        let excerpt = extract_sentence_excerpt(&prose, span.clone(), 40).unwrap();
        assert_eq!(excerpt.text, "Café 🙂 has the label.");
        let through_period = span.start..span.end + 1;
        let excerpt = extract_sentence_excerpt(&prose, through_period, 60).unwrap();
        assert_eq!(excerpt.text, "Café 🙂 has the label.");
        let excerpt = extract_sentence_excerpt(&prose, span, 8).unwrap();
        assert_eq!(excerpt.text.chars().count(), 8);
        assert_eq!(
            excerpt
                .text
                .chars()
                .skip(excerpt.start)
                .take(excerpt.end - excerpt.start)
                .collect::<String>(),
            "label"
        );
    }
}
