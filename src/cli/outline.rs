//! The saved document's Outline lists.

mod audit;
mod discovery;
mod lists;
mod selection;

use selection::{Selection, selection_text};

use super::common::{
    CliError, ParsedArgs, UserConfig, print_json, resolve_document_layout_roots, scoped_nodes,
};
use crate::address::{QueryIndex, build_query_index, node_selector};
use crate::ast::{Document, NodeId, Syntax};
use crate::counters::{DocumentNumbers, IncludeMode, float_kind, heading_levels, number_document};
use crate::traversal::TraversalIndex;

use crate::excerpt::inset_excerpt;
use crate::schema::{
    OutlineLayout, OutlineStyle, extract_document_layout_context, get_outline_layout,
};
use crate::text_utils::{
    NonOutputIndex, document_branches, find_body, inset_args, inset_param, push_display,
};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

const TOC: &str = "tableofcontents";
const LABEL: &str = "label";
const BROKEN_REFS: &str = "brokenrefs";

pub(super) struct Entry {
    pub(super) node: NodeId,
    line_node: Option<NodeId>,
    pub(super) parent: Option<usize>,
    pub(super) nth: usize,
    level: Option<i32>,
    pub(super) value: Value,
    pub(super) container: bool,
}

impl Entry {
    fn finish(&mut self, children: Vec<Value>) -> Value {
        self.value["nth"] = json!(self.nth);
        if let Some(level) = self.level {
            self.value["level"] = json!(level);
        }
        if self.container {
            self.value["children"] = Value::Array(children);
        }
        self.value.take()
    }
}

struct Source<'a> {
    doc: &'a Document,
    addresses: QueryIndex,
    output_visibility: Option<NonOutputIndex>,
    traversal: TraversalIndex,
    levels: HashMap<String, i32>,
    layout: Arc<OutlineLayout>,
    numbers: Arc<DocumentNumbers>,
    needs_master: bool,
    source_lines: bool,
}

pub(super) fn table_entries(
    doc: &Document,
    file: &Path,
    config: &UserConfig,
) -> (QueryIndex, TraversalIndex, Vec<Entry>) {
    let body = find_body(doc);
    let source = Source::new(doc, file, config, &body, IncludeMode::Numbers);
    let entries = source.entries(&body, "table", None);
    let mut tables = Vec::new();
    let mut positions = vec![None; entries.len()];
    for (index, mut entry) in entries.into_iter().enumerate() {
        if entry.value["grid_at"].is_string() || entry.value["float_at"].is_string() {
            entry.parent = entry.parent.and_then(|parent| positions[parent]);
            positions[index] = Some(tables.len());
            tables.push(entry);
        }
    }
    (source.addresses, source.traversal, tables)
}

pub(super) fn run_outline(
    file_path: &str,
    requested: Option<&str>,
    flags: &ParsedArgs,
    config: &UserConfig,
) -> Result<(), CliError> {
    let file = Path::new(file_path);
    let text = super::common::read_lyx_source(file_path)?;
    let discover = flags.bool("lists");
    let selector = flags.str("scope");
    let list = requested.unwrap_or(TOC);
    let selection = Selection::parse(flags, list);
    if !discover
        && selector.is_none()
        && list == "change"
        && let Ok(pick) = &selection
        && let Some(nth) = pick.nth
        && let Some(candidate) = discovery::pick_change(&text, nth)
            .map_err(|e| CliError::new("PARSE_ERROR", e.message))?
    {
        let doc = &candidate.doc;
        let body = find_body(doc);
        let source = Source::new(doc, file, config, &body, IncludeMode::Numbers);
        let mut entries = source.entries(&body, list, Some(1));
        // Any earlier structural changes shift the ordinal. Let the
        // complete catalog resolve those positions and their snippets.
        if entries.first().map(|entry| entry.node) == candidate.marker {
            entries.truncate(1);
            if let Some(entry) = entries.first_mut() {
                entry.nth = nth;
            }
            source.print_list(list, pick, entries, |node| {
                source.visibility().is_visible(node)
            });
            return Ok(());
        }
    }
    let (document, skipped) = if discover && selector.is_none() {
        let parsed = discovery::parse(&text);
        drop(text);
        parsed
    } else {
        crate::parser::parse_saved(text.into(), false)
            .map(|parsed| (parsed.document, HashMap::new()))
    }
    .map_err(|e| CliError::new("PARSE_ERROR", e.message))?;
    let doc = &document;
    if discover
        && (requested.is_some()
            || ["nth", "number", "depth", "filter"]
                .iter()
                .any(|key| flags.str(key).is_some()))
    {
        return Err(CliError::new(
            "FLAG_CONFLICT",
            "--lists accepts only --scope. Run 'lq outline --help'.",
        ));
    }
    let pick = selection?;
    let body = find_body(doc);
    let audit = matches!(list, LABEL | BROKEN_REFS);
    let mode = match list {
        LABEL => IncludeMode::Audit,
        BROKEN_REFS => IncludeMode::References,
        _ if discover => IncludeMode::References,
        _ => IncludeMode::Numbers,
    };
    let source = Source::new(doc, file, config, &body, mode);
    let scope = selector
        .map(|selector| scoped_nodes(doc, selector, &source.addresses.visibility))
        .transpose()?;
    let eligible = |key: &str, node| {
        if let Some(nodes) = &scope {
            nodes.contains(node)
        } else if key == "branch" {
            source
                .addresses
                .visibility
                .enclosing(node)
                .all(|hidden| hidden == node)
        } else {
            source.addresses.visibility.is_visible(node)
        }
    };
    if audit {
        let report = if list == BROKEN_REFS {
            audit::Report::Broken
        } else {
            audit::Report::Labels
        };
        let inventory = audit::Audit::new(&source, &body, file, report);
        let in_scope = |node| eligible(list, node);
        if list == BROKEN_REFS {
            print_json(inventory.broken_refs(selector, &pick, &in_scope));
        } else {
            inventory.print_labels(selector, &pick, &in_scope);
        }
        return Ok(());
    }
    if discover {
        let catalog = source.discover(&body, &eligible, &skipped);
        let inventory = audit::Audit::new(&source, &body, file, audit::Report::Counts);
        let keys = lists::BUILT_INS.iter().map(|&(key, _)| key).chain(
            catalog
                .keys()
                .map(String::as_str)
                .filter(|key| !lists::is_built_in(key)),
        );
        let lists: Vec<_> = keys
            .filter_map(|key| {
                let count = if matches!(key, LABEL | BROKEN_REFS) {
                    inventory.count(key, &|node| eligible(key, node))
                } else {
                    catalog.get(key).map_or(0, |t| t.count)
                };
                (count > 0)
                    .then(|| json!({"key": key, "name": source.list_name(key), "count": count}))
            })
            .collect();
        let mut result = json!({});
        result["lists"] = Value::Array(lists);
        print_json(result);
    } else if list != TOC && source.known_list(list) {
        print_json(OutlineList {
            list,
            name: source.list_name(list),
            items: lists::ListItems {
                source: &source,
                body: &body,
                key: list,
                pick: &pick,
                eligible: &|node| eligible(list, node),
            },
            coverage: None,
        });
    } else {
        // A text filter on the contents list retains ancestor headings.
        let single = pick.nth.filter(|_| list != TOC || pick.filter.is_none());
        let entries = source.entries(&body, list, single);
        if entries.is_empty() && !source.known_list(list) {
            return Err(CliError::new(
                "INVALID_LIST",
                format!("Unknown Outline list '{list}'. Run 'lq outline FILE --lists'."),
            ));
        }
        source.print_list(list, &pick, entries, |node| eligible(list, node));
    }
    Ok(())
}

#[derive(serde::Serialize)]
struct OutlineList<'a, Items> {
    list: &'a str,
    name: std::borrow::Cow<'a, str>,
    items: Items,
    #[serde(skip_serializing_if = "Option::is_none")]
    coverage: Option<Value>,
}

/// Insert a streamed child sequence in the same alphabetical position
/// as a normal serde_json object field. The other fields stay small.
struct WithItems<T> {
    fields: Value,
    name: &'static str,
    items: T,
}

impl<T: serde::Serialize> serde::Serialize for WithItems<T> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let fields = self.fields.as_object().expect("outline row");
        let mut map = serializer.serialize_map(Some(fields.len() + 1))?;
        let mut rest = fields.iter().peekable();
        while let Some((name, value)) = rest.next_if(|(name, _)| name.as_str() < self.name) {
            map.serialize_entry(name, value)?;
        }
        map.serialize_entry(self.name, &self.items)?;
        for (name, value) in rest {
            map.serialize_entry(name, value)?;
        }
        map.end()
    }
}

fn set_heading_parents(entries: &mut [Entry], visibility: &crate::text_utils::NonOutputIndex) {
    let mut stacks = HashMap::<Option<NodeId>, Vec<(usize, i32)>>::new();
    for (index, entry) in entries.iter_mut().enumerate() {
        let stack = stacks
            .entry(visibility.enclosing(entry.node).next())
            .or_default();
        let Some(level) = entry.level else { continue };
        while stack
            .last()
            .is_some_and(|&(_, parent_level)| parent_level >= level)
        {
            stack.pop();
        }
        entry.parent = stack.last().map(|&(parent, _)| parent);
        stack.push((index, level));
    }
}

impl<'a> Source<'a> {
    fn print_list(
        &self,
        list: &str,
        pick: &Selection<'_>,
        mut entries: Vec<Entry>,
        eligible: impl Fn(NodeId) -> bool,
    ) {
        let visible: Vec<_> = entries
            .iter()
            .map(|entry| eligible(entry.node) && pick.accepts_level(entry))
            .collect();
        if list == TOC {
            set_heading_parents(&mut entries, &self.addresses.visibility);
        }
        let items = pick.project(&mut entries, &visible, list != TOC);
        print_json(OutlineList {
            list,
            name: self.list_name(list),
            items,
            coverage: None,
        });
    }

    fn new(
        doc: &'a Document,
        file: &Path,
        config: &UserConfig,
        body: &[NodeId],
        mode: IncludeMode,
    ) -> Self {
        let class = extract_document_layout_context(doc);
        let roots = resolve_document_layout_roots(config);
        let modules: Vec<_> = class.modules.iter().map(String::as_str).collect();
        let layout = get_outline_layout(
            class.textclass.as_deref().unwrap_or("article"),
            &roots.search_paths,
            &modules,
            &class.local,
        );
        let numbers = number_document(
            doc,
            body,
            &layout,
            &document_branches(doc),
            Some(file),
            Some(&roots.system.join("..").join("doc")),
            mode,
        );
        Self::with_numbers(
            doc,
            Arc::new(layout),
            Arc::new(numbers),
            crate::counters::requires_master(doc),
            None,
            config.source_lines.unwrap_or_default(),
        )
    }

    fn with_numbers(
        doc: &'a Document,
        layout: Arc<OutlineLayout>,
        numbers: Arc<DocumentNumbers>,
        needs_master: bool,
        branches: Option<&HashMap<String, bool>>,
        source_lines: bool,
    ) -> Self {
        Self {
            doc,
            addresses: build_query_index(doc, doc.root()),
            output_visibility: branches
                .map(|branches| NonOutputIndex::with_branches(doc, doc.root(), branches)),
            traversal: TraversalIndex::regions(doc),
            levels: heading_levels(&layout),
            layout,
            numbers,
            needs_master,
            source_lines,
        }
    }

    fn line(&self, node: NodeId) -> Option<u32> {
        self.source_lines
            .then_some(self.doc)
            .and_then(|doc| doc.line(node))
    }

    fn float_entry(&self, node: NodeId, kind: &str, parent: Option<usize>) -> Entry {
        let container = matches!(kind, "float" | "subtable" | "subfigure" | "subfloat");
        let selector = if container { "float_at" } else { "grid_at" };
        let mut value =
            json!({"kind": kind, (selector): node_selector(self.doc, node, &self.addresses)});
        self.add_number(node, &mut value);
        if container || kind == "longtable" {
            value["caption"] = json!(self.caption(node));
            let mut labels = Vec::new();
            self.table_labels(node, self.doc.children(node), &mut labels);
            add_labels(&mut value, labels);
        }
        Entry {
            node,
            line_node: Some(node),
            parent,
            nth: 0,
            level: None,
            value,
            container,
        }
    }

    fn caption(&self, node: NodeId) -> String {
        crate::counters::own_captions(self.doc, node)
            .into_iter()
            .filter(|&child| self.same_output(node, child))
            .map(|caption| self.caption_title(caption))
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn caption_title(&self, caption: NodeId) -> String {
        let kind = inset_args(self.doc, caption).unwrap_or("Caption");
        let style = self
            .layout
            .inset_style(kind)
            .or_else(|| self.layout.styles.get("Caption"));
        self.title(self.short_title(caption, style).unwrap_or(caption))
    }

    fn equation_display<'b>(
        &'b self,
        node: NodeId,
        row: usize,
        line: &'b crate::latex_math::FormulaLine<'_>,
    ) -> Result<&'b str, &'static str> {
        if let Some(tag) = &line.tag {
            return Ok(&tag.text);
        }
        if let Some(number) = self
            .numbers
            .formula(node)
            .and_then(|rows| rows.get(row))
            .and_then(Option::as_deref)
        {
            if self.needs_master && line.consumes_number {
                return Err("master_document_required");
            }
            return Ok(number);
        }
        if line.consumes_number && self.active(node) {
            return Err("unsupported_counter");
        }
        Ok("")
    }

    fn equation_number(
        &self,
        node: NodeId,
        row: usize,
        line: &crate::latex_math::FormulaLine<'_>,
    ) -> Value {
        match self.equation_display(node, row, line) {
            Ok(number) => json!({"number": number}),
            Err(reason) => json!({"number": null, "number_reason": reason}),
        }
    }

    fn add_number(&self, node: NodeId, value: &mut Value) {
        self.write_number(node, value, false);
    }

    fn write_number(&self, node: NodeId, value: &mut Value, show_counter: bool) {
        if let Some(number) = self.numbers.get(&node) {
            let display = if show_counter && number.display().is_empty() {
                number.counter.as_deref().unwrap_or("")
            } else {
                number.display()
            };
            let reason = if self.needs_master && (!display.is_empty() || number.reason.is_some()) {
                Some("master_document_required")
            } else {
                number.reason
            };
            if let Some(reason) = reason {
                value["number"] = Value::Null;
                value["number_reason"] = json!(reason);
            } else {
                value["number"] = json!(display);
            }
        } else {
            value["number"] = json!("");
        }
    }

    fn same_output(&self, owner: NodeId, node: NodeId) -> bool {
        self.visibility().enclosing(owner).next() == self.visibility().enclosing(node).next()
            && !self.deleted(node)
    }

    fn deleted(&self, node: NodeId) -> bool {
        self.traversal
            .get(&node)
            .is_some_and(crate::counters::is_deleted)
    }

    fn active(&self, node: NodeId) -> bool {
        self.visibility().is_visible(node) && !self.deleted(node)
    }

    fn visibility(&self) -> &NonOutputIndex {
        self.output_visibility
            .as_ref()
            .unwrap_or(&self.addresses.visibility)
    }

    fn at(&self, node: NodeId) -> String {
        node_selector(self.doc, node, &self.addresses)
    }

    fn short_title(&self, owner: NodeId, style: Option<&OutlineStyle>) -> Option<NodeId> {
        self.doc
            .children(owner)
            .iter()
            .rev()
            .copied()
            .find(|&node| {
                let Some(argument) =
                    inset_args(self.doc, node).and_then(|name| name.strip_prefix("Argument "))
                else {
                    return false;
                };
                self.same_output(owner, node)
                    && style
                        .and_then(|style| style.arguments.get(argument))
                        .map(|arg| arg.is_toc_caption)
                        .unwrap_or(!self.layout.loaded && argument == "1")
            })
    }

    fn title(&self, owner: NodeId) -> String {
        let mut text = String::new();
        self.write_title(
            owner,
            self.doc.children(owner),
            &mut text,
            inset_args(self.doc, owner).is_some(),
        );
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    fn write_title(&self, owner: NodeId, nodes: &[NodeId], text: &mut String, layout_only: bool) {
        for &node in nodes {
            if !self.same_output(owner, node) {
                continue;
            }
            match self.doc.kind(node) {
                kind @ (Syntax::Property { .. } | Syntax::Text(_)) if !layout_only => {
                    push_display(text, kind)
                }
                Syntax::Block { tag, args, .. } if tag == "inset" && !layout_only => {
                    let kind = args.unwrap_or("");
                    if kind.starts_with("Branch ") {
                        self.write_title(owner, self.doc.children(node), text, true);
                    } else if kind != "CommandInset label" && !kind.starts_with("Argument ") {
                        // A script or a table cell can hold its own changes.
                        // Apply the same output filter inside the marker.
                        text.push_str(&inset_excerpt(
                            self.doc,
                            node,
                            kind,
                            usize::MAX,
                            |_, id, _| self.title(id),
                        ));
                    }
                }
                Syntax::Block { tag: "layout", .. } => {
                    self.write_title(owner, self.doc.children(node), text, false);
                    text.push(' ');
                }
                _ => {}
            }
        }
    }

    fn label(&self, owner: NodeId, node: NodeId) -> Option<&str> {
        if inset_args(self.doc, node) == Some("CommandInset label") && self.same_output(owner, node)
        {
            inset_param(self.doc, node, "name").filter(|value| !value.is_empty())
        } else {
            None
        }
    }

    fn table_labels<'source>(
        &'source self,
        owner: NodeId,
        nodes: &[NodeId],
        labels: &mut Vec<&'source str>,
    ) {
        for &node in nodes {
            if !self.same_output(owner, node) {
                continue;
            }
            if let Some(label) = self.label(owner, node) {
                labels.push(label);
            } else if inset_args(self.doc, node).is_none_or(|inset| {
                float_kind(inset).is_none() && !matches!(inset, "Tabular" | "Foot" | "ERT")
            }) {
                self.table_labels(owner, self.doc.children(node), labels);
            }
        }
    }
}

fn add_labels(value: &mut Value, labels: Vec<&str>) {
    match labels.as_slice() {
        [] => {}
        [label] => value["label"] = json!(label),
        _ => value["labels"] = json!(labels),
    }
}
