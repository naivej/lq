//! Expand LyX Index and Nomenclature commands. The document pass records
//! occurrences (including repeated inputs). Only a print command needs the
//! sorted order, and multiple commands can use the same destinations.

use super::{RenderCtx, mapping};
use crate::ast::{Document, NodeId, NodeKind};
use crate::html_escape::push_escaped;
use crate::text_utils::is_non_output_inset;
use std::cell::OnceCell;
use std::collections::HashMap;
use std::fmt::Write;

#[derive(Default)]
pub(super) struct Catalog {
    terms: Vec<Term>,
    symbols: Vec<Symbol>,
    groups: OnceCell<Vec<Group>>,
    symbol_order: OnceCell<Vec<usize>>,
}

#[derive(Default)]
struct Symbol {
    text: String,
    description: String,
    sort_as: String,
    id: String,
}

#[derive(Default)]
struct Term {
    label: String,
    reference: Option<CrossReference>,
    sort_as: String,
    id: String,
}

#[derive(Eq, Hash, PartialEq)]
struct CrossReference {
    also: bool,
    target: String,
}

struct Group {
    first: usize,
    others: Vec<usize>,
}

pub(super) fn collect(ctx: &mut RenderCtx<'_>, block: NodeId, kind: &str) -> bool {
    if kind == "Nomenclature" || kind.starts_with("Nomenclature ") {
        let mut entry = Symbol::default();
        entry.read(ctx.doc(), block, ctx.branches());
        entry.text = normalized(&entry.text);
        if !entry.text.is_empty() || !entry.description.is_empty() {
            entry.id = ctx.inset_anchor("nomencl", block);
            ctx.catalog.symbols.push(entry);
        }
        return true;
    }
    if kind == "Index" || kind.starts_with("Index ") {
        let mut entry = Term::default();
        let mut text = String::new();
        entry.read(ctx.doc(), block, &mut text, ctx.branches());
        entry.push_part(&text);
        if !entry.label.is_empty() || entry.reference.is_some() {
            entry.id = ctx.inset_anchor("idx", block);
            ctx.catalog.terms.push(entry);
        }
        return true;
    }
    false
}

fn normalized(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Symbol {
    fn read(&mut self, doc: &Document, node: NodeId, branches: &HashMap<String, bool>) {
        for &child in &doc.node(node).children {
            match &doc.node(child).kind {
                NodeKind::Text { text } if mapping::is_paragraph(doc, node) => {
                    self.text.push_str(text)
                }
                NodeKind::Block { tag, args, .. } if tag == "inset" => {
                    let kind = args.as_deref().unwrap_or("").trim();
                    if let Some(slot) = kind.strip_prefix("Argument ") {
                        match slot.trim() {
                            "1" => self.sort_as = mapping::nomencl_text(doc, child),
                            "post:1" => self.description = mapping::nomencl_text(doc, child),
                            _ => {}
                        }
                    } else if kind != "ERT"
                        && kind != "Index"
                        && !kind.starts_with("Index ")
                        && !kind.starts_with("IndexMacro")
                        && !is_non_output_inset(doc, child, branches)
                    {
                        self.read(doc, child, branches);
                    }
                }
                NodeKind::Block { .. } => self.read(doc, child, branches),
                _ => {}
            }
        }
    }

    fn key(&self) -> &str {
        if self.sort_as.is_empty() {
            &self.text
        } else {
            &self.sort_as
        }
    }
}

impl Term {
    fn push_part(&mut self, text: &str) {
        let part = normalized(text);
        if part.is_empty() {
            return;
        }
        if !self.label.is_empty() {
            self.label.push_str(", ");
        }
        self.label.push_str(&part);
    }

    fn read(
        &mut self,
        doc: &Document,
        node: NodeId,
        text: &mut String,
        branches: &HashMap<String, bool>,
    ) {
        for &child in &doc.node(node).children {
            match &doc.node(child).kind {
                NodeKind::Property { key, value } if key == "SpecialChar" => {
                    text.push_str(mapping::special_char(value.as_deref().unwrap_or("")));
                }
                NodeKind::Text { text: value } if mapping::is_paragraph(doc, node) => {
                    text.push_str(&mapping::expand_special_in_text(value));
                }
                NodeKind::Block { tag, args, .. } if tag == "inset" => {
                    let kind = args.as_deref().unwrap_or("").trim();
                    if let Some(macro_kind) = kind.strip_prefix("IndexMacro ") {
                        let value = mapping::nomencl_text(doc, child);
                        match macro_kind.trim() {
                            "subentry" => {
                                self.push_part(text);
                                text.clear();
                                self.push_part(&value);
                            }
                            "see" | "seealso" if !value.is_empty() => {
                                self.reference = Some(CrossReference {
                                    also: macro_kind.trim() == "seealso",
                                    target: value,
                                });
                            }
                            "sortkey" => self.sort_as = value,
                            _ => {}
                        }
                    } else if !mapping::is_omitted_inset_kind(kind)
                        && !is_non_output_inset(doc, child, branches)
                    {
                        self.read(doc, child, text, branches);
                    }
                }
                NodeKind::Block { .. } => self.read(doc, child, text, branches),
                _ => {}
            }
        }
    }

    fn key(&self) -> &str {
        if self.sort_as.is_empty() {
            &self.label
        } else {
            &self.sort_as
        }
    }
}

impl Catalog {
    fn group_terms(&self) -> Vec<Group> {
        let mut order: Vec<_> = (0..self.terms.len()).collect();
        order.sort_by_cached_key(|&i| self.terms[i].key().to_lowercase());
        // Stable order comes from the sorted occurrences. The lookup table
        // only locates a group. Its keys borrow the label and reference so
        // arbitrary prose can never collide with a synthetic separator.
        let mut groups: Vec<Group> = Vec::new();
        let mut positions = HashMap::new();
        for i in order {
            let term = &self.terms[i];
            let key = (term.label.as_str(), term.reference.as_ref());
            if let Some(&pos) = positions.get(&key) {
                let group: &mut Group = &mut groups[pos];
                group.others.push(i);
            } else {
                positions.insert(key, groups.len());
                groups.push(Group {
                    first: i,
                    others: Vec::new(),
                });
            }
        }
        groups
    }

    pub(super) fn index(&self, title: &str) -> String {
        let mut out = String::from(r#"<details class="generated-list index"><summary>"#);
        push_escaped(&mut out, if title.is_empty() { "Index" } else { title });
        out.push_str(r#"</summary><ul class="index">"#);
        for group in self.groups.get_or_init(|| self.group_terms()) {
            let term = &self.terms[group.first];
            out.push_str("<li>");
            push_escaped(&mut out, &term.label);
            if let Some(reference) = &term.reference {
                out.push_str(if reference.also {
                    ", see also "
                } else {
                    ", see "
                });
                push_escaped(&mut out, &reference.target);
            } else {
                out.push_str(" — ");
                for (i, &index) in std::iter::once(&group.first)
                    .chain(&group.others)
                    .enumerate()
                {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    write!(
                        out,
                        r##"<a href="#{}">{}</a>"##,
                        self.terms[index].id,
                        i + 1
                    )
                    .unwrap();
                }
            }
            out.push_str("</li>");
        }
        out.push_str("</ul></details>");
        out
    }

    pub(super) fn nomenclature(&self) -> String {
        let order = self.symbol_order.get_or_init(|| {
            let mut order: Vec<_> = (0..self.symbols.len()).collect();
            order.sort_by_key(|&i| self.symbols[i].key());
            order
        });
        let mut out = String::from(
            r#"<details class="generated-list nomencl"><summary>Nomenclature</summary><dl>"#,
        );
        for &i in order {
            let entry = &self.symbols[i];
            write!(out, r##"<dt><a class="nomencl" href="#{}">"##, entry.id).unwrap();
            push_escaped(&mut out, &entry.text);
            out.push_str("</a></dt><dd>");
            push_escaped(&mut out, &entry.description);
            out.push_str("</dd>");
        }
        out.push_str("</dl></details>");
        out
    }
}
