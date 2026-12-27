use super::{BROKEN_REFS, Entry, LABEL, Selection, Source, TOC, add_labels};
use crate::ast::{NodeId, Syntax};
use crate::counters::{float_kind, include_is_listings, is_longtable};
use crate::excerpt::extract_children_text;
use crate::latex_math::plan_formula_lines;
use crate::text_utils::{
    document_branches, formula_source, formula_source_parts, inset_args, inset_param,
    is_non_output_inset, listing_param, lyx_bool, split_keys, tex_source_node_at,
};
use crate::tracked_changes::{
    document_authors, get_header, is_change_opener, paragraph_break_marker, parse_change_marker,
    scan_region_end,
};
use serde::ser::SerializeSeq;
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

/// A built-in inset and its layout's AddToToc can refer to the same
/// list. Remember its last owner even when no row needs to be built.
#[derive(Default)]
pub(super) struct Tally {
    pub count: usize,
    last: Option<NodeId>,
}

/// Independent rows and whole equation groups can be skipped together.
/// Floats, grids and graphics may be parents or children of other groups.
enum Group {
    Independent(usize),
    Linked,
}

/// All lists except the table of contents finish a group when its
/// outermost source node closes. Keep only that group's parent links.
/// A chapter can own later siblings, so headings use the document pass.
pub(super) struct ListItems<'a, 'doc> {
    pub source: &'a Source<'doc>,
    pub body: &'a [NodeId],
    pub key: &'a str,
    pub pick: &'a Selection<'a>,
    pub eligible: &'a dyn Fn(NodeId) -> bool,
}

impl ListItems<'_, '_> {
    fn write_group<S: SerializeSeq>(
        &self,
        entries: &mut [Entry],
        out: &mut S,
    ) -> Result<(), S::Error> {
        self.source.add_lines(entries);
        if let [entry] = entries {
            if (self.eligible)(entry.node) && self.pick.matches(entry) {
                out.serialize_element(&entry.finish(Vec::new()))?;
            }
        } else {
            let visible: Vec<_> = entries
                .iter()
                .map(|entry| (self.eligible)(entry.node))
                .collect();
            for value in self.pick.project(entries, &visible, true) {
                out.serialize_element(&value)?;
            }
        }
        Ok(())
    }
}

impl serde::Serialize for ListItems<'_, '_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut out = serializer.serialize_seq(None)?;
        let mut result = Ok(());
        self.source.collect(
            self.body,
            Output::List {
                key: self.key,
                nth: self.pick.nth,
                saved: Tally::default(),
                entries: &mut Vec::new(),
                emit: Some(&mut |entries| {
                    result = self.write_group(entries, &mut out);
                    result.is_ok()
                }),
            },
        );
        result?;
        out.end()
    }
}

type EmitGroup<'a> = dyn FnMut(&mut [Entry]) -> bool + 'a;

enum Output<'a> {
    Discover {
        skipped: &'a HashMap<NodeId, usize>,
        eligible: &'a dyn Fn(&str, NodeId) -> bool,
        totals: &'a mut BTreeMap<String, Tally>,
    },
    List {
        key: &'a str,
        nth: Option<usize>,
        saved: Tally,
        entries: &'a mut Vec<Entry>,
        emit: Option<&'a mut EmitGroup<'a>>,
    },
}

struct Catalog<'a> {
    output: Output<'a>,
    branches: HashMap<String, bool>,
    authors: HashMap<i32, String>,
}

impl Catalog<'_> {
    fn emits_roots(&self) -> bool {
        matches!(&self.output, Output::List { entries, emit: Some(_), .. } if entries.is_empty())
    }

    fn finish_group(&mut self) -> bool {
        let Output::List {
            entries,
            emit: Some(emit),
            ..
        } = &mut self.output
        else {
            return true;
        };
        let ok = entries.is_empty() || emit(entries);
        entries.clear();
        ok
    }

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
        match &self.output {
            Output::Discover { .. } => true,
            Output::List { key: requested, .. } => *requested == key,
        }
    }

    fn recorded(&self, key: &str, node: NodeId) -> bool {
        match &self.output {
            Output::Discover { totals, .. } => {
                totals.get(key).and_then(|item| item.last) == Some(node)
            }
            Output::List { saved, .. } => saved.last == Some(node),
        }
    }

    /// Return the first saved ordinal if the caller needs to build this
    /// group. Scope and filters never affect the saved-file positions.
    fn register(&mut self, key: &str, node: NodeId, group: Group) -> Option<usize> {
        let size = match group {
            Group::Independent(size) => size,
            Group::Linked => 1,
        };
        match &mut self.output {
            Output::Discover {
                totals, eligible, ..
            } => {
                let tally = totals.entry(key.to_owned()).or_default();
                tally.last = Some(node);
                if eligible(key, node) {
                    tally.count += size;
                }
                None
            }
            Output::List {
                key: requested,
                saved,
                nth,
                ..
            } => {
                if *requested != key {
                    return None;
                }
                saved.last = Some(node);
                let first = saved.count + 1;
                saved.count += size;
                if matches!(group, Group::Independent(_))
                    && nth.is_some_and(|n| !(first..=saved.count).contains(&n))
                {
                    return None;
                }
                Some(first)
            }
        }
    }

    fn add(&mut self, key: &str, node: NodeId, build: impl FnOnce(&Self) -> Entry) {
        if let Some(nth) = self.register(key, node, Group::Independent(1)) {
            self.push(nth, build(self));
        }
    }

    fn linked(&mut self, key: &str, node: NodeId, build: impl FnOnce() -> Entry) -> Option<usize> {
        let nth = self.register(key, node, Group::Linked)?;
        Some(self.push(nth, build()))
    }

    fn push(&mut self, nth: usize, mut entry: Entry) -> usize {
        let Output::List { entries, .. } = &mut self.output else {
            unreachable!("discovery only counts entries")
        };
        let index = entries.len();
        entry.nth = nth;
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
    pub(super) fn discover(
        &self,
        body: &[NodeId],
        eligible: &impl Fn(&str, NodeId) -> bool,
        skipped: &HashMap<NodeId, usize>,
    ) -> BTreeMap<String, Tally> {
        let mut totals = BTreeMap::new();
        self.collect(
            body,
            Output::Discover {
                skipped,
                eligible,
                totals: &mut totals,
            },
        );
        totals
    }

    pub(super) fn entries(&self, body: &[NodeId], key: &str, nth: Option<usize>) -> Vec<Entry> {
        let mut entries = Vec::new();
        self.collect(
            body,
            Output::List {
                key,
                nth,
                saved: Tally::default(),
                entries: &mut entries,
                emit: None,
            },
        );
        self.add_lines(&mut entries);
        entries
    }

    fn add_lines(&self, entries: &mut [Entry]) {
        if self.source_lines {
            for entry in entries {
                if let Some(line) = entry.line_node.and_then(|node| self.doc.line(node)) {
                    entry.value["line"] = json!(line);
                }
            }
        }
    }

    fn collect(&self, body: &[NodeId], output: Output<'_>) {
        let mut catalog = Catalog {
            branches: if matches!(output, Output::List { key: "branch", .. }) {
                document_branches(self.doc)
            } else {
                HashMap::new()
            },
            authors: if matches!(output, Output::List { key: "change", .. }) {
                document_authors(self.doc)
            } else {
                HashMap::new()
            },
            output,
        };
        self.walk(body, FloatOwners::default(), None, &mut catalog);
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
                self.doc.children(header).iter().find_map(|&node| {
                    let Syntax::Block { tag, args, .. } = self.doc.kind(node) else {
                        return None;
                    };
                    (tag == "index"
                        && self.doc.children(node).iter().any(|&child| {
                            matches!(self.doc.kind(child), Syntax::Property { key, value }
                            if key == "shortcut" && value == Some(shortcut))
                        }))
                    .then_some(args)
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
    ) -> bool {
        let roots = catalog.emits_roots();
        let mut row = 0;
        let mut column = 0;
        let mut change_end = 0;
        let mut break_at = None;
        for (position, &node) in nodes.iter().enumerate() {
            let block = self.doc.view(node);
            let mut child_owners = owners;
            if let Syntax::Block {
                tag,
                args: Some(args),
                ..
            } = block.kind
            {
                if tag == "layout" {
                    self.collect_layout(node, args.trim(), catalog);
                } else if tag == "inset" {
                    child_owners = self.collect_inset(node, args.trim(), owners, catalog);
                }
            }
            if catalog.wants("change")
                && let Syntax::Property { key, value } = block.kind
                && is_change_opener(key)
                && let Some(host) = self.addresses.ancestors(node).find(|&id| {
                    matches!(self.doc.kind(id), Syntax::Block { tag, .. } if tag == "layout" || tag == "inset")
                })
            {
                catalog.add("change", node, |catalog| {
                    // Until the closer or a different author/kind, every
                    // marker ends at the same boundary, even across dates.
                    if position >= change_end {
                        let end = scan_region_end(self.doc, nodes, position + 1, key, true);
                        change_end = end.closer.or(end.next_opener).unwrap_or(nodes.len());
                        if change_end == nodes.len() {
                            break_at = paragraph_break_marker(self.doc, host).map(|(id, _)| id);
                        }
                    }
                    let region = nodes[position + 1..change_end].iter().copied();
                    let snippet = extract_children_text(self.doc, region, 200, false);
                    let mut change = catalog.change_value(
                        &key["change_".len()..], value, snippet,
                    );
                    if break_at == Some(node) {
                        change["paragraph_break"] = json!(true);
                    }
                    change["at"] = json!(self.at(host));
                    Entry::leaf(node, change)
                });
            }
            if catalog.wants("change")
                && let Some(table) = table
                && let Syntax::Text(text) = block.kind
                && let Some((axis, index)) = table_axis_position(text, &mut row, &mut column)
                && let Some(raw) = crate::table::xml_attr(text, "change")
                && let Some((kind @ ("inserted" | "deleted"), marker)) =
                    raw.split_once(char::is_whitespace)
            {
                catalog.add("change", node, |catalog| {
                    let mut value = catalog.change_value(
                        kind,
                        Some(marker.trim_start()),
                        format!("Table {axis} {index}"),
                    );
                    value[axis] = json!(index);
                    value["at"] = json!(self.at(table));
                    Entry::leaf(node, value)
                });
            }
            let table = (inset_args(self.doc, node) == Some("Tabular")).then_some(node);
            if !self.walk(block.children, child_owners, table, catalog)
                || roots && !catalog.finish_group()
            {
                return false;
            }
        }
        true
    }

    fn collect_layout(&self, node: NodeId, name: &str, catalog: &mut Catalog<'_>) {
        if let Output::Discover { skipped, .. } = &catalog.output
            && let Some(&n) = skipped.get(&node)
            && n > 0
        {
            catalog.register("change", node, Group::Independent(n));
        }
        let style = self.layout.styles.get(name);
        let level = self.levels.get(name).copied();
        let entry = |level: Option<i32>| {
            let owner = self.short_title(node, style).unwrap_or(node);
            let mut value = json!({"layout": name, "text": self.title(owner), "at": self.at(node)});
            self.add_number(node, &mut value);
            if level.is_some() {
                let labels = self
                    .doc
                    .children(node)
                    .iter()
                    .filter_map(|&child| self.label(node, child))
                    .collect();
                add_labels(&mut value, labels);
            }
            Entry {
                level,
                container: level.is_some(),
                ..Entry::leaf(node, value)
            }
        };
        if level.is_some() {
            catalog.add(TOC, node, |_| entry(level));
        }
        if let Some(key) = style.and_then(|style| style.add_to_toc.as_deref())
            && (key != TOC || level.is_none())
        {
            catalog.add(key, node, |_| entry(None));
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
            let index = catalog.linked(kind, node, || {
                let entry_kind = match (kind, parent) {
                    (_, None) => "float",
                    ("table", Some(_)) => "subtable",
                    ("figure", Some(_)) => "subfigure",
                    _ => "subfloat",
                };
                self.float_entry(node, entry_kind, parent)
            });
            owners.enclosing = index.map(|index| (kind, index));
            if kind == "figure" {
                owners.figure = index;
            }
        } else if inset == "Tabular" {
            catalog.linked("table", node, || {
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
                self.float_entry(node, kind, parent)
            });
            if owners.enclosing.is_some_and(|(kind, _)| kind == "table") {
                owners.enclosing = None;
            }
        } else if inset == "Graphics" && catalog.wants("figure") {
            if let Some(filename) = inset_param(self.doc, node, "filename") {
                catalog.linked("figure", node, || {
                    let value = json!({
                        "kind": "graphics", "filename": filename,
                        "number": "", "graphics_at": self.at(node),
                    });
                    Entry {
                        parent: owners.figure,
                        ..Entry::leaf(node, value)
                    }
                });
            }
        } else if (inset == "Formula" || inset.starts_with("Formula ")) && catalog.wants("equation")
        {
            self.collect_equation(node, catalog);
        }

        if let Some(key) = self.simple_key(node, inset) {
            let record = |catalog: &Catalog<'_>| {
                Entry::leaf(node, self.simple_value(node, inset, key, catalog))
            };
            catalog.add(key, node, record);
            if key == "index" {
                let shortcut = inset
                    .strip_prefix("Index ")
                    .map(str::trim)
                    .filter(|shortcut| !shortcut.is_empty())
                    .unwrap_or("idx");
                catalog.add(&format!("index:{shortcut}"), node, record);
            }
        }
        if let Some(style) = self.layout.inset_style(inset)
            && let Some(key) = style.add_to_toc.as_deref()
            && !catalog.recorded(key, node)
        {
            catalog.add(key, node, |_| {
                let host = if style.is_toc_caption == Some(true) {
                    node
                } else {
                    self.short_title(node, Some(style)).unwrap_or(node)
                };
                let mut value =
                    json!({"inset": inset, "text": self.title(host), "at": self.at(node)});
                self.add_number(node, &mut value);
                Entry::leaf(node, value)
            });
        }
        owners
    }

    fn collect_equation(&self, node: NodeId, catalog: &mut Catalog<'_>) {
        let (source, spans) = formula_source_parts(self.doc, node, self.source_lines);
        let plan = plan_formula_lines(&source);
        if !plan.display {
            return;
        }
        let size = plan.lines().len();
        let count = size + usize::from(size != 1);
        let Some(first) = catalog.register("equation", node, Group::Independent(count)) else {
            return;
        };
        let at = self.at(node);
        let row_value = |index: usize| {
            let line = &plan.lines()[index];
            let mut value = self.equation_number(node, index, line);
            value["tex"] = json!(line.tex);
            value["labels"] = json!(line.labels);
            value["at"] = json!(at);
            value
        };
        if size == 1 {
            catalog.push(first, Entry::leaf(node, row_value(0)));
            return;
        }
        let mut numbers = plan.lines().iter().enumerate().filter_map(|(i, line)| {
            self.equation_display(node, i, line)
                .ok()
                .filter(|s| !s.is_empty())
        });
        let summary = match (numbers.next(), numbers.next_back()) {
            (Some(start), Some(end)) => format!("{start}–{end}"),
            (Some(start), None) => start.to_owned(),
            _ => String::new(),
        };
        let parent = catalog.push(
            first,
            Entry {
                container: true,
                ..Entry::leaf(node, json!({"number": "", "text": summary, "at": at}))
            },
        );
        for (index, row) in plan.lines().iter().enumerate() {
            let position = first + 1 + index;
            if let Output::List { nth: Some(n), .. } = catalog.output
                && n != first
                && n != position
            {
                continue;
            }
            let mut value = row_value(index);
            value["row"] = json!(index + 1);
            let line_node = if row.tex.is_empty() {
                None
            } else {
                tex_source_node_at(&spans, row.offset)
            };
            catalog.push(
                position,
                Entry {
                    parent: Some(parent),
                    line_node,
                    ..Entry::leaf(node, value)
                },
            );
        }
    }

    fn simple_key(&self, node: NodeId, inset: &str) -> Option<&'static str> {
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
        Some(key)
    }
    fn simple_value(&self, node: NodeId, inset: &str, key: &str, catalog: &Catalog<'_>) -> Value {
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
        value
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
