use super::{BROKEN_REFS, Entry, LABEL, Source, TOC, add_labels};
use crate::ast::{NodeId, NodeKind};
use crate::counters::{float_kind, include_is_listings, is_longtable};
use crate::excerpt::extract_children_text;
use crate::latex_math::plan_formula_lines;
use crate::text_utils::{
    document_branches, formula_source, formula_source_node_at, formula_source_parts, inset_args,
    inset_param, is_non_output_inset, listing_param, lyx_bool, split_keys,
};
use crate::tracked_changes::{
    document_authors, get_header, is_change_opener, paragraph_break_marker, parse_change_marker,
    scan_region_end,
};
use serde_json::{Value, json};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};

pub(super) const BUILT_INS: &[(&str, &str)] = &[
    (TOC, "Table of Contents"),
    ("table", "Tables"),
    ("figure", "Figures"),
    ("equation", "Equations"),
    (LABEL, "Labels and References"),
    ("change", "Changes"),
    ("citation", "Citations"),
    ("footnote", "Footnotes"),
    ("note", "Notes"),
    (BROKEN_REFS, "Broken References and Citations"),
    ("child", "Child Documents"),
    ("branch", "Branches"),
    ("listing", "Listings"),
    ("marginalnote", "Marginal Notes"),
    ("nomencl", "Nomenclature Entries"),
    ("index", "Index Entries"),
    ("math-macro", "Math Macros"),
    ("external", "External Material"),
];

pub(super) fn is_built_in(key: &str) -> bool {
    BUILT_INS.iter().any(|&(list, _)| list == key)
}

#[derive(Clone, Copy, Default)]
struct FloatOwners<'a> {
    enclosing: Option<(&'a str, usize)>,
    figure: Option<usize>,
}

struct Catalog<'a> {
    requested: Option<&'a str>,
    lists: BTreeMap<String, Vec<Entry>>,
    branches: HashMap<String, bool>,
    authors: HashMap<i32, String>,
}

impl Catalog<'_> {
    fn change_value(&self, kind: &str, marker: Option<&str>, snippet: String) -> Value {
        let change = parse_change_marker(marker);
        json!({
            "kind": kind,
            "author": change.author_id,
            "author_name": self.authors.get(&change.author_id),
            "ts": change.ts,
            "snippet": snippet.trim()
        })
    }

    fn wants(&self, key: &str) -> bool {
        self.requested.is_none_or(|list| list == key)
    }

    fn push(&mut self, key: &str, mut entry: Entry) -> usize {
        let entries = self.lists.entry(key.to_owned()).or_default();
        let index = entries.len();
        entry.nth = index + 1;
        entries.push(entry);
        index
    }
}

impl Entry {
    pub(super) fn leaf(node: NodeId, value: Value) -> Self {
        Self {
            node,
            line_node: Some(node),
            parent: None,
            nth: 0,
            level: None,
            value,
            container: false,
        }
    }
}

impl<'a> Source<'a> {
    pub(super) fn catalog(
        &self,
        body: &[NodeId],
        requested: Option<&str>,
    ) -> BTreeMap<String, Vec<Entry>> {
        let mut catalog = Catalog {
            requested,
            lists: BTreeMap::new(),
            branches: document_branches(self.doc),
            authors: if matches!(requested, None | Some("change")) {
                document_authors(self.doc)
            } else {
                HashMap::new()
            },
        };
        self.walk(body, FloatOwners::default(), None, &mut catalog);
        if self.source_lines {
            for entry in catalog.lists.values_mut().flatten() {
                if let Some(line) = entry.line_node.and_then(|node| self.doc.line(node)) {
                    entry.value["line"] = json!(line);
                }
            }
        }
        catalog.lists
    }

    pub(super) fn known_list(&self, key: &str) -> bool {
        is_built_in(key)
            || key
                .strip_prefix("index:")
                .is_some_and(|shortcut| !shortcut.is_empty())
            || self.layout.floats.contains_key(key)
            || self
                .layout
                .styles
                .values()
                .any(|style| style.add_to_toc.as_deref() == Some(key))
    }

    pub(super) fn list_name<'b>(&'b self, key: &'b str) -> Cow<'b, str> {
        if let Some(name) = self.layout.names.get(key) {
            return Cow::Borrowed(name);
        }
        if let Some((_, name)) = BUILT_INS.iter().find(|&&(list, _)| list == key) {
            return Cow::Borrowed(name);
        }
        if let Some(meta) = self.layout.floats.get(key)
            && let Some(name) = meta.list_name.as_ref().or(meta.gui_name.as_ref())
        {
            return Cow::Borrowed(name);
        }
        if let Some(shortcut) = key.strip_prefix("index:") {
            let name = get_header(self.doc).and_then(|header| {
                self.doc.node(header).children.iter().find_map(|&node| {
                    let NodeKind::Block { tag, args, .. } = &self.doc.node(node).kind else {
                        return None;
                    };
                    (tag == "index"
                        && self.doc.node(node).children.iter().any(|&child| {
                            matches!(&self.doc.node(child).kind, NodeKind::Property { key, value }
                            if key == "shortcut" && value.as_deref() == Some(shortcut))
                        }))
                    .then_some(args.as_deref())
                    .flatten()
                })
            });
            return Cow::Owned(format!("Index Entries ({})", name.unwrap_or(shortcut)));
        }
        Cow::Borrowed(key)
    }

    fn walk(
        &self,
        nodes: &[NodeId],
        owners: FloatOwners<'a>,
        table: Option<NodeId>,
        catalog: &mut Catalog<'_>,
    ) {
        let mut row = 0;
        let mut column = 0;
        for (position, &node) in nodes.iter().enumerate() {
            let block = self.doc.node(node);
            let mut child_owners = owners;
            if let NodeKind::Block {
                tag,
                args: Some(args),
                ..
            } = &block.kind
            {
                if tag == "layout" {
                    self.collect_layout(node, args.trim(), catalog);
                } else if tag == "inset" {
                    child_owners = self.collect_inset(node, args.trim(), owners, catalog);
                }
            }
            if catalog.wants("change")
                && let NodeKind::Property { key, value } = &block.kind
                && is_change_opener(key)
                && let Some(host) = self.addresses.ancestors(node).find(|&id| {
                    matches!(&self.doc.node(id).kind, NodeKind::Block { tag, .. } if tag == "layout" || tag == "inset")
                })
            {
                let end = scan_region_end(self.doc, nodes, position + 1, key, true);
                let region = &nodes[position + 1..end.closer.or(end.next_opener).unwrap_or(nodes.len())];
                let snippet = extract_children_text(self.doc, region.iter().copied(), 200, false);
                let mut change = catalog.change_value(&key["change_".len()..], value.as_deref(), snippet);
                if end.closer.is_none() && end.next_opener.is_none()
                    && paragraph_break_marker(self.doc, host).is_some_and(|(marker, _)| marker == node)
                {
                    change["paragraph_break"] = json!(true);
                }
                change["at"] = json!(self.at(host));
                catalog.push("change", Entry::leaf(node, change));
            }
            if catalog.wants("change")
                && let Some(table) = table
                && let NodeKind::Text { text } = &block.kind
                && let Some((axis, index)) = table_axis_position(text, &mut row, &mut column)
                && let Some(raw) = crate::table::xml_attr(text, "change")
                && let Some((kind @ ("inserted" | "deleted"), marker)) =
                    raw.split_once(char::is_whitespace)
            {
                let mut value = catalog.change_value(
                    kind,
                    Some(marker.trim_start()),
                    format!("Table {axis} {index}"),
                );
                value[axis] = json!(index);
                value["at"] = json!(self.at(table));
                catalog.push("change", Entry::leaf(node, value));
            }
            let table = (inset_args(self.doc, node) == Some("Tabular")).then_some(node);
            self.walk(&block.children, child_owners, table, catalog);
        }
    }

    fn collect_layout(&self, node: NodeId, name: &str, catalog: &mut Catalog<'_>) {
        let style = self.layout.styles.get(name);
        let level = self.levels.get(name).copied();
        if let Some(level) = level
            && catalog.wants(TOC)
        {
            let short = self.short_title(node, style);
            let labels = self
                .doc
                .node(node)
                .children
                .iter()
                .filter_map(|&child| self.label(node, child))
                .collect();
            let mut value = json!({"layout": name, "text": self.title(short.unwrap_or(node)), "at": self.at(node)});
            self.add_number(node, &mut value);
            add_labels(&mut value, labels);
            catalog.push(
                TOC,
                Entry {
                    level: Some(level),
                    container: true,
                    ..Entry::leaf(node, value)
                },
            );
        }
        if let Some(key) = style.and_then(|style| style.add_to_toc.as_deref())
            && catalog.wants(key)
            && (key != TOC || level.is_none())
        {
            let short = self.short_title(node, style);
            let mut value = json!({"layout": name, "text": self.title(short.unwrap_or(node)), "at": self.at(node)});
            self.add_number(node, &mut value);
            catalog.push(key, Entry::leaf(node, value));
        }
    }

    fn collect_inset(
        &self,
        node: NodeId,
        inset: &'a str,
        mut owners: FloatOwners<'a>,
        catalog: &mut Catalog<'_>,
    ) -> FloatOwners<'a> {
        if let Some(kind) = float_kind(inset) {
            let parent = owners
                .enclosing
                .filter(|&(name, _)| name == kind)
                .map(|(_, index)| index);
            let index = if catalog.wants(kind) {
                let entry_kind = match (kind, parent) {
                    (_, None) => "float",
                    ("table", Some(_)) => "subtable",
                    ("figure", Some(_)) => "subfigure",
                    _ => "subfloat",
                };
                Some(catalog.push(kind, self.float_entry(node, entry_kind, parent)))
            } else {
                None
            };
            owners.enclosing = index.map(|index| (kind, index));
            if kind == "figure" {
                owners.figure = index;
            }
        } else if inset == "Tabular" {
            if catalog.wants("table") {
                let owner = owners
                    .enclosing
                    .filter(|&(kind, _)| kind == "table")
                    .map(|(_, index)| index);
                let (kind, parent) = if is_longtable(self.doc, node) {
                    ("longtable", None)
                } else if owner.is_some() {
                    ("grid", owner)
                } else {
                    ("inline", None)
                };
                catalog.push("table", self.float_entry(node, kind, parent));
            }
            if owners.enclosing.is_some_and(|(kind, _)| kind == "table") {
                owners.enclosing = None;
            }
        } else if inset == "Graphics" && catalog.wants("figure") {
            if let Some(filename) = inset_param(self.doc, node, "filename") {
                let value = json!({"kind": "graphics", "filename": filename, "number": "", "graphics_at": self.at(node)});
                catalog.push(
                    "figure",
                    Entry {
                        parent: owners.figure,
                        ..Entry::leaf(node, value)
                    },
                );
            }
        } else if (inset == "Formula" || inset.starts_with("Formula ")) && catalog.wants("equation")
        {
            self.collect_equation(node, catalog);
        }

        if let Some((key, value)) = self.simple_inset(node, inset, catalog) {
            if key == "index" {
                let shortcut = inset
                    .strip_prefix("Index ")
                    .map(str::trim)
                    .filter(|shortcut| !shortcut.is_empty())
                    .unwrap_or("idx");
                let key = format!("index:{shortcut}");
                if catalog.wants(&key) {
                    catalog.push(&key, Entry::leaf(node, value.clone()));
                }
            }
            if catalog.wants(key) {
                catalog.push(key, Entry::leaf(node, value));
            }
        }
        if let Some(style) = self.layout.inset_style(inset)
            && let Some(key) = style.add_to_toc.as_deref()
            && catalog.wants(key)
            && !catalog
                .lists
                .get(key)
                .and_then(|entries| entries.last())
                .is_some_and(|entry| entry.node == node)
        {
            let host = if style.is_toc_caption == Some(true) {
                node
            } else {
                self.short_title(node, Some(style)).unwrap_or(node)
            };
            let mut value = json!({"inset": inset, "text": self.title(host), "at": self.at(node)});
            self.add_number(node, &mut value);
            catalog.push(key, Entry::leaf(node, value));
        }
        owners
    }

    fn collect_equation(&self, node: NodeId, catalog: &mut Catalog<'_>) {
        let (source, spans) = formula_source_parts(self.doc, node, self.source_lines);
        let plan = plan_formula_lines(&source);
        if !plan.display {
            return;
        }
        let at = self.at(node);
        let mut rows: Vec<_> = plan
            .lines
            .iter()
            .enumerate()
            .map(|(index, line)| {
                let mut value = self.equation_number(node, index, line);
                value["tex"] = json!(line.tex);
                value["labels"] = json!(line.labels);
                value["at"] = json!(at);
                value
            })
            .collect();
        if rows.len() == 1 {
            catalog.push("equation", Entry::leaf(node, rows.remove(0)));
            return;
        }
        let mut numbers = rows
            .iter()
            .filter_map(|row| row["number"].as_str().filter(|number| !number.is_empty()));
        let summary = match numbers.next() {
            Some(first) => numbers
                .next_back()
                .map_or_else(|| first.to_owned(), |last| format!("{first}–{last}")),
            None => String::new(),
        };
        let parent = catalog.push(
            "equation",
            Entry {
                container: true,
                ..Entry::leaf(node, json!({"number": "", "text": summary, "at": at}))
            },
        );
        for (index, mut value) in rows.into_iter().enumerate() {
            value["row"] = json!(index + 1);
            let row = &plan.lines[index];
            let line_node = if row.tex.is_empty() {
                None
            } else {
                formula_source_node_at(&spans, row.offset)
            };
            catalog.push(
                "equation",
                Entry {
                    parent: Some(parent),
                    line_node,
                    ..Entry::leaf(node, value)
                },
            );
        }
    }

    fn simple_inset(
        &self,
        node: NodeId,
        inset: &str,
        catalog: &Catalog<'_>,
    ) -> Option<(&'static str, Value)> {
        let listing = inset == "listings"
            || inset.starts_with("listings ")
            || (inset == "CommandInset include" && include_is_listings(self.doc, node));
        let key = if listing {
            "listing"
        } else {
            match inset {
                "CommandInset citation" => "citation",
                "Foot" => "footnote",
                "Note Greyedout" | "Note Note" | "Note Comment" => "note",
                "CommandInset include" | "CommandInset input" => "child",
                "Marginal" => "marginalnote",
                "CommandInset nomencl" | "Nomenclature" => "nomencl",
                "External" => "external",
                _ if inset.starts_with("Branch ") => "branch",
                _ if inset == "Index" || inset.starts_with("Index ") => "index",
                _ if inset == "FormulaMacro" || inset.starts_with("FormulaMacro ") => "math-macro",
                _ => return None,
            }
        };
        if !catalog.wants(key)
            && !(key == "index"
                && catalog
                    .requested
                    .is_some_and(|list| list.starts_with("index:")))
        {
            return None;
        }
        let param = |name| inset_param(self.doc, node, name);
        let mut value = match key {
            "citation" => {
                json!({"keys": split_keys(param("key").unwrap_or("")).collect::<Vec<_>>(), "cmd": param("LatexCommand").unwrap_or("cite")})
            }
            "child" | "external" => json!({"filename": param("filename").unwrap_or("")}),
            "branch" => {
                let name = inset["Branch ".len()..].trim();
                let inverted = param("inverted").is_some_and(lyx_bool);
                let active = !is_non_output_inset(self.doc, node, &catalog.branches);
                json!({"name": name, "text": name, "active": active, "inverted": inverted})
            }
            "listing" => {
                let mut value = json!({"caption": self.caption(node)});
                if let Some(filename) = param("filename") {
                    value["filename"] = json!(filename);
                    let params = param("lstparams").unwrap_or("");
                    value["caption"] = json!(listing_param(params, "caption"));
                    let label = listing_param(params, "label");
                    if !label.is_empty() {
                        value["label"] = json!(label);
                    }
                }
                self.add_number(node, &mut value);
                value
            }
            "nomencl" if inset == "CommandInset nomencl" => {
                let symbol = param("symbol").unwrap_or("");
                let description = param("description").unwrap_or("");
                json!({"symbol": symbol, "description": description, "text": format!("{symbol} {description}").trim()})
            }
            "math-macro" => json!({"tex": formula_source(self.doc, node)}),
            _ => json!({"text": self.title(node).chars().take(200).collect::<String>()}),
        };
        value["at"] = json!(self.at(node));
        Some((key, value))
    }
}

fn table_axis_position(
    text: &str,
    row: &mut usize,
    column: &mut usize,
) -> Option<(&'static str, usize)> {
    let text = text.trim_start();
    if text.starts_with("<row ") || text.starts_with("<row>") {
        *row += 1;
        Some(("row", *row))
    } else if text.starts_with("<column ") || text.starts_with("<column>") {
        *column += 1;
        Some(("column", *column))
    } else {
        None
    }
}
