//! Human-readable text for reads, change lists and mutation summaries.
//! Keep a single UTF-8 prefix across text runs, markers and inset labels.

use crate::ast::{Document, NodeId, Syntax};
use crate::text_utils::{
    formula_source, has_status_param, inset_args, inset_kind, inset_param, is_paragraph_block,
    separate_paragraph,
};
use std::borrow::Cow;

/// Return the visible bytes and the marker state after a physical line.
/// An opener can replace another author's marker without an intervening close.
pub(crate) fn leaf(kind: Syntax<'_>, open: bool) -> (&str, bool) {
    if let Syntax::Property { key, .. } = kind {
        match key {
            "change_inserted" => {
                return (
                    if open {
                        "}\\change_inserted{"
                    } else {
                        "\\change_inserted{"
                    },
                    true,
                );
            }
            "change_deleted" => {
                return (
                    if open {
                        "}\\change_deleted{"
                    } else {
                        "\\change_deleted{"
                    },
                    true,
                );
            }
            "change_unchanged" => return (if open { "}" } else { "" }, false),
            _ => {}
        }
    }
    (kind.prose_text().unwrap_or_default(), open)
}

pub fn extract_all_text(doc: &Document, node: NodeId, max_len: usize, in_marker: bool) -> String {
    let mut out = Excerpt::new(max_len, false);
    out.node(doc, node, in_marker);
    out.text
}

pub(crate) fn extract_children_text(
    doc: &Document,
    children: impl IntoIterator<Item = NodeId>,
    max_len: usize,
    in_marker: bool,
) -> String {
    let mut out = Excerpt::new(max_len, false);
    out.children(doc, children, in_marker);
    out.text
}

pub(crate) fn brief_text(doc: &Document, node: NodeId, max_len: usize) -> String {
    let mut out = Excerpt::new(max_len, true);
    out.node(doc, node, false);
    out.summary()
}

pub(crate) fn brief_children_text(doc: &Document, children: &[NodeId], max_len: usize) -> String {
    let mut out = Excerpt::new(max_len, true);
    out.children(doc, children.iter().copied(), false);
    out.summary()
}

pub(crate) fn inset_excerpt(
    doc: &Document,
    node: NodeId,
    args: &str,
    max_len: usize,
    extract_prose: impl Fn(&Document, NodeId, usize) -> String,
) -> String {
    let mut out = Excerpt::new(max_len, false);
    out.inset(doc, node, args, extract_prose);
    out.text
}

// Whitespace past the limit might be stripped at the next paragraph break
// or at the end of a summary. Only omitted visible text makes clipping final.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Omitted {
    Nothing,
    Whitespace,
    Content,
}

struct Excerpt {
    text: String,
    limit: usize,
    trim_start: bool,
    omitted: Omitted,
}

impl Excerpt {
    fn new(limit: usize, trim_start: bool) -> Self {
        Self {
            text: String::new(),
            limit,
            trim_start,
            omitted: Omitted::Nothing,
        }
    }

    fn push(&mut self, mut s: &str) {
        if self.trim_start && self.text.is_empty() {
            s = s.trim_start();
        }
        if self.omitted == Omitted::Nothing {
            let end = s.floor_char_boundary(self.limit - self.text.len());
            self.text.push_str(&s[..end]);
            s = &s[end..];
        }
        if !s.is_empty() && self.omitted != Omitted::Content {
            self.omitted = if s.trim_start().is_empty() {
                Omitted::Whitespace
            } else {
                Omitted::Content
            };
        }
    }

    fn summary(mut self) -> String {
        if self.omitted == Omitted::Content {
            self.text.push_str("...");
        } else {
            self.text.truncate(self.text.trim_end().len());
        }
        self.text
    }

    fn node(&mut self, doc: &Document, node: NodeId, in_marker: bool) -> bool {
        match doc.kind(node) {
            Syntax::Block { .. } => {
                match inset_args(doc, node) {
                    Some(args) => self.inset(doc, node, args, inset_prose),
                    None => self.children(doc, doc.children(node).iter().copied(), in_marker),
                }
                in_marker
            }
            kind => {
                let (text, marker) = leaf(kind, in_marker);
                self.push(text);
                marker
            }
        }
    }

    fn children(
        &mut self,
        doc: &Document,
        children: impl IntoIterator<Item = NodeId>,
        in_marker: bool,
    ) {
        let mut after_paragraph = false;
        let mut marker_open = in_marker;
        for child in children {
            if self.omitted == Omitted::Content {
                return;
            }
            let paragraph = is_paragraph_block(doc, child);
            if paragraph && after_paragraph && self.limit != usize::MAX {
                // A nonempty next paragraph replaces all preceding trailing
                // whitespace with one newline. Let it use the reclaimed bytes.
                let end = self.text.trim_end().len();
                let mut next = Self::new(self.limit - end, false);
                next.node(doc, child, marker_open);
                if next.omitted == Omitted::Content || !next.text.trim().is_empty() {
                    self.text.truncate(end);
                    self.omitted = Omitted::Nothing;
                    self.push("\n");
                }
                self.push(&next.text);
                self.omitted = self.omitted.max(next.omitted);
            } else {
                let start = self.text.len();
                marker_open = self.node(doc, child, marker_open);
                separate_paragraph(&mut self.text, start, paragraph, &mut after_paragraph);
            }
        }
        if !in_marker && marker_open {
            self.push("}");
        }
    }

    fn inset(
        &mut self,
        doc: &Document,
        node: NodeId,
        args: &str,
        extract_prose: impl Fn(&Document, NodeId, usize) -> String,
    ) {
        let kind = inset_kind(args);
        self.push(" inset[");
        self.push(kind);
        self.push("]");
        if self.omitted == Omitted::Content {
            return;
        }
        if !has_status_param(doc, node) {
            let param = |key| inset_param(doc, node, key).unwrap_or("");
            let remaining = (self.limit - self.text.len()).max(1);
            let value: Cow<'_, str> = match kind {
                "Formula" => formula_source(doc, node).into(),
                "CommandInset ref" => param("reference").into(),
                "CommandInset label" => param("name").into(),
                "CommandInset citation" | "CommandInset bibitem" => param("key").into(),
                "CommandInset include" | "Graphics" => param("filename").into(),
                "CommandInset bibtex" => param("bibfiles").into(),
                "CommandInset nomencl" => param("symbol").into(),
                "CommandInset href" => {
                    let (name, target) = (param("name"), param("target"));
                    if !target.is_empty() && !name.is_empty() && name != target {
                        format!("{name} -> {target}").into()
                    } else {
                        target.into()
                    }
                }
                "Tabular" => tabular_excerpt(doc, node, remaining, extract_prose).into(),
                _ => extract_prose(doc, node, remaining).into(),
            };
            let value = value.trim();
            if !value.is_empty() {
                self.push(" (");
                self.push(value);
                self.push(")");
            }
        }
        self.push(" ");
    }
}

fn inset_prose(doc: &Document, node: NodeId, max_len: usize) -> String {
    let layouts = doc
        .children(node)
        .iter()
        .copied()
        .filter(|&child| is_paragraph_block(doc, child));
    // The parent must see the first scalar that does not fit, so that its
    // own cut cannot land in the child's ellipsis instead of that scalar.
    let mut out = Excerpt::new(max_len.saturating_add(char::MAX.len_utf8()), true);
    out.children(doc, layouts, false);
    out.summary()
}

fn tabular_excerpt(
    doc: &Document,
    tabular: NodeId,
    max_len: usize,
    extract_prose: impl Fn(&Document, NodeId, usize) -> String,
) -> String {
    let mut grid = String::new();
    let mut first_cell = true;
    let mut new_row = false;
    for &child in doc.children(tabular) {
        if grid.len() >= max_len {
            break;
        }
        match doc.kind(child) {
            Syntax::Text(text) if text.trim_start().starts_with("<row") => new_row = true,
            _ if inset_args(doc, child) == Some("Text") => {
                if !first_cell {
                    grid.push_str(if new_row { "; " } else { " | " });
                }
                grid.push_str(extract_prose(doc, child, max_len.saturating_sub(grid.len())).trim());
                new_row = false;
                first_cell = false;
            }
            _ => {}
        }
    }
    grid
}
