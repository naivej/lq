//! The saved document's headings and table objects.

use super::common::{
    CliError, ParsedArgs, UserConfig, print_json, resolve_document_layout_roots, scoped_nodes,
};
use crate::address::{QueryIndex, build_query_index, node_selector};
use crate::ast::{Document, NodeId, NodeKind};
use crate::counters::{DocumentNumbers, float_kind, heading_levels, is_longtable, number_document};
use crate::query::build_traversal_state_index;
use crate::schema::{
    OutlineLayout, OutlineStyle, extract_document_layout_context, get_layout_render_metadata,
};
use crate::text_utils::{TraversalState, document_branches, find_body, inset_args, inset_param};
use crate::tracked_changes::extract_all_text;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::Path;

#[derive(Clone, Copy, PartialEq, Eq)]
enum List {
    Toc,
    Table,
}

impl List {
    fn key(self) -> &'static str {
        match self {
            Self::Toc => "tableofcontents",
            Self::Table => "table",
        }
    }

    fn name(self, layout: &OutlineLayout) -> &str {
        layout
            .names
            .get(self.key())
            .map(String::as_str)
            .unwrap_or(match self {
                Self::Toc => "Table of Contents",
                Self::Table => "Tables",
            })
    }
}

pub(super) struct Entry {
    pub(super) node: NodeId,
    pub(super) parent: Option<usize>,
    pub(super) nth: usize,
    level: Option<i32>,
    pub(super) value: Value,
    pub(super) container: bool,
}

#[derive(Default)]
struct Catalog {
    headings: Vec<Entry>,
    tables: Vec<Entry>,
}

impl Catalog {
    fn entries(&self, list: List) -> &[Entry] {
        match list {
            List::Toc => &self.headings,
            List::Table => &self.tables,
        }
    }
}

struct Source<'a> {
    doc: &'a Document,
    addresses: QueryIndex,
    traversal: HashMap<NodeId, TraversalState>,
    levels: HashMap<String, i32>,
    layout: OutlineLayout,
    numbers: DocumentNumbers,
    needs_master: bool,
}

pub(super) fn table_entries(
    doc: &Document,
    file: &Path,
    config: &UserConfig,
) -> (QueryIndex, Vec<Entry>) {
    let body = find_body(doc);
    let source = Source::new(doc, file, config, &body);
    let mut catalog = Catalog::default();
    source.walk(&body, None, &mut catalog);
    (source.addresses, catalog.tables)
}

pub(super) fn run_outline(
    doc: &Document,
    file: &Path,
    requested: Option<&str>,
    flags: &ParsedArgs,
    config: &UserConfig,
) -> Result<(), CliError> {
    if flags.bool("lists")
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
    let list = match requested {
        None | Some("tableofcontents") => List::Toc,
        Some("table") => List::Table,
        Some(other) => {
            return Err(CliError::new(
                "INVALID_LIST",
                format!("Unknown Outline list '{other}'. Run 'lq outline FILE --lists'."),
            ));
        }
    };
    let pick = Selection::parse(flags, list)?;
    let body = find_body(doc);
    let source = Source::new(doc, file, config, &body);
    let scope = flags
        .str("scope")
        .map(|selector| scoped_nodes(doc, selector, &source.addresses.visibility))
        .transpose()?;
    let eligible = |node| {
        scope.as_ref().map_or_else(
            || source.addresses.visibility.is_visible(node),
            |nodes: &HashSet<_>| nodes.contains(&node),
        )
    };
    let mut catalog = Catalog::default();
    source.walk(&body, None, &mut catalog);
    if flags.bool("lists") {
        let lists: Vec<_> = [List::Toc, List::Table].into_iter().filter_map(|list| {
            let count = catalog.entries(list).iter().filter(|item| eligible(item.node)).count();
            (count > 0).then(|| json!({"key": list.key(), "name": list.name(&source.layout), "count": count}))
        }).collect();
        print_json(json!({"lists": lists}));
    } else {
        let entries = match list {
            List::Toc => &mut catalog.headings,
            List::Table => &mut catalog.tables,
        };
        let visible: Vec<_> = entries
            .iter()
            .map(|entry| eligible(entry.node) && pick.accepts_level(entry))
            .collect();
        if list == List::Toc {
            set_heading_parents(entries, &source.addresses.visibility);
        }
        let items = pick.project(entries, &visible, list);
        print_json(json!({"list": list.key(), "name": list.name(&source.layout), "items": items}));
    }
    Ok(())
}

#[derive(Default)]
struct Selection<'a> {
    nth: Option<usize>,
    number: Option<&'a str>,
    depth: Option<i32>,
    filter: Option<String>,
}

impl<'a> Selection<'a> {
    fn parse(flags: &'a ParsedArgs, list: List) -> Result<Self, CliError> {
        let nth = flags.str("nth").map(|raw| {
            raw.trim().parse::<usize>().ok().filter(|&n| n > 0).ok_or_else(|| {
                CliError::new(
                    "INVALID_FLAG",
                    format!("--nth must be a positive integer. Run 'lq outline FILE {}' to see positions.", list.key()),
                )
            })
        }).transpose()?;
        let number = flags.str("number");
        if number == Some("") {
            return Err(CliError::new(
                "INVALID_FLAG",
                "--number requires a displayed number. Use --nth for unnumbered entries.",
            ));
        }
        let depth = flags
            .str("depth")
            .map(|raw| {
                if list != List::Toc {
                    return Err(CliError::new(
                        "INVALID_FLAG",
                        "--depth applies only to the tableofcontents list.",
                    ));
                }
                raw.trim().parse::<i32>().map_err(|error| {
                    use std::num::IntErrorKind;
                    let message = match error.kind() {
                        IntErrorKind::PosOverflow | IntErrorKind::NegOverflow => {
                            "--depth is out of range. Use a signed 32-bit integer."
                        }
                        _ => "--depth must be an integer (Part=-1, Chapter=0, Section=1, ...).",
                    };
                    CliError::new("INVALID_FLAG", message)
                })
            })
            .transpose()?;
        Ok(Self {
            nth,
            number,
            depth,
            filter: flags.str("filter").map(str::to_lowercase),
        })
    }

    fn accepts_level(&self, entry: &Entry) -> bool {
        self.depth
            .is_none_or(|max| entry.level.is_some_and(|level| level <= max))
    }

    fn matches(&self, entry: &Entry) -> bool {
        let number = entry.value["number"].as_str().unwrap_or("");
        self.nth.is_none_or(|nth| entry.nth == nth)
            && self.number.is_none_or(|pick| number == pick)
            && self.filter.as_ref().is_none_or(|pattern| {
                let title = entry.value["text"]
                    .as_str()
                    .or_else(|| entry.value["caption"].as_str())
                    .unwrap_or("");
                format!("{number} {title}")
                    .trim()
                    .to_lowercase()
                    .contains(pattern)
            })
    }

    fn project(&self, entries: &mut [Entry], eligible: &[bool], list: List) -> Vec<Value> {
        let mut include = vec![false; entries.len()];
        let mut expand = vec![false; entries.len()];
        for (index, entry) in entries.iter().enumerate() {
            let ancestor_matched = entry.parent.is_some_and(|parent| expand[parent]);
            let matched = eligible[index] && self.matches(entry);
            include[index] |= matched || (eligible[index] && ancestor_matched);
            expand[index] = ancestor_matched || (list == List::Table && entry.container && matched);
            if matched && (list == List::Table || self.filter.is_some()) {
                for ancestor in ancestors(entries, entry.parent) {
                    include[ancestor] |= eligible[ancestor];
                }
            }
        }
        let mut children: Vec<Vec<Value>> = vec![Vec::new(); entries.len()];
        let mut roots = Vec::new();
        for index in (0..entries.len()).rev().filter(|&i| include[i]) {
            let parent = ancestors(entries, entries[index].parent).find(|&parent| include[parent]);
            let entry = &mut entries[index];
            entry.value["nth"] = json!(entry.nth);
            if let Some(level) = entry.level {
                entry.value["level"] = json!(level);
            }
            if entry.container {
                let items = &mut children[index];
                items.reverse();
                entry.value["children"] = json!(std::mem::take(items));
            }
            parent
                .map_or(&mut roots, |parent| &mut children[parent])
                .push(entry.value.take());
        }
        roots.reverse();
        roots
    }
}

fn ancestors(entries: &[Entry], parent: Option<usize>) -> impl Iterator<Item = usize> + '_ {
    std::iter::successors(parent, |&parent| entries[parent].parent)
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
    fn new(doc: &'a Document, file: &Path, config: &UserConfig, body: &[NodeId]) -> Self {
        let class = extract_document_layout_context(doc);
        let roots = resolve_document_layout_roots(config);
        let modules: Vec<_> = class.modules.iter().map(String::as_str).collect();
        let layout = get_layout_render_metadata(
            class.textclass.as_deref().unwrap_or("article"),
            &roots.search_paths,
            &modules,
            Some(&class.local),
        )
        .outline;
        Self {
            doc,
            addresses: build_query_index(doc, doc.root()),
            traversal: build_traversal_state_index(doc, doc.root()),
            levels: heading_levels(&layout),
            numbers: number_document(
                doc,
                body,
                &layout,
                &document_branches(doc),
                Some(file),
                Some(&roots.system.join("..").join("doc")),
            ),
            needs_master: crate::counters::requires_master(doc),
            layout,
        }
    }

    fn walk(&self, nodes: &[NodeId], owner: Option<usize>, catalog: &mut Catalog) {
        for &node in nodes {
            let block = self.doc.node(node);
            let mut child_owner = owner;
            if let NodeKind::Block { tag, args, .. } = &block.kind
                && tag == "layout"
                && let Some(name) = args.as_deref().map(str::trim)
                && let Some(&level) = self.levels.get(name)
            {
                let short = self.short_title(node, self.layout.styles.get(name));
                let labels = block
                    .children
                    .iter()
                    .filter_map(|&child| self.label(node, child))
                    .collect();
                let mut value = json!({
                    "layout": name,
                    "text": self.title(short.unwrap_or(node)),
                    "at": node_selector(self.doc, node, &self.addresses),
                });
                self.add_number(node, &mut value);
                add_labels(&mut value, labels);
                catalog.headings.push(Entry {
                    node,
                    parent: None,
                    nth: catalog.headings.len() + 1,
                    level: Some(level),
                    value,
                    container: true,
                });
            }
            if let Some(inset) = inset_args(self.doc, node) {
                match float_kind(inset) {
                    Some("table") => {
                        child_owner = Some(catalog.tables.len());
                        let kind = if owner.is_some() { "subtable" } else { "float" };
                        catalog.tables.push(self.table_entry(
                            node,
                            kind,
                            owner,
                            catalog.tables.len() + 1,
                        ));
                    }
                    Some(_) => child_owner = None,
                    None if inset == "Tabular" => {
                        let (kind, parent) = if is_longtable(self.doc, node) {
                            ("longtable", None)
                        } else if owner.is_some() {
                            ("grid", owner)
                        } else {
                            ("inline", None)
                        };
                        catalog.tables.push(self.table_entry(
                            node,
                            kind,
                            parent,
                            catalog.tables.len() + 1,
                        ));
                        child_owner = None;
                    }
                    _ => {}
                }
            }
            self.walk(&block.children, child_owner, catalog);
        }
    }

    fn table_entry(&self, node: NodeId, kind: &str, parent: Option<usize>, nth: usize) -> Entry {
        let container = matches!(kind, "float" | "subtable");
        let selector = if container { "float_at" } else { "grid_at" };
        let mut value =
            json!({"kind": kind, (selector): node_selector(self.doc, node, &self.addresses)});
        self.add_number(node, &mut value);
        if container || kind == "longtable" {
            let captions = crate::counters::own_captions(self.doc, node);
            let caption = captions
                .into_iter()
                .filter(|&child| self.same_output(node, child))
                .map(|caption| {
                    let kind = inset_args(self.doc, caption).unwrap_or("Caption");
                    let layout = kind.replace(' ', ":");
                    let short = self.short_title(
                        caption,
                        self.layout
                            .styles
                            .get(&layout)
                            .or_else(|| self.layout.styles.get("Caption")),
                    );
                    self.title(short.unwrap_or(caption))
                })
                .collect::<Vec<_>>()
                .join(" ");
            value["caption"] = json!(caption);
            let mut labels = Vec::new();
            self.table_labels(node, &self.doc.node(node).children, &mut labels);
            add_labels(&mut value, labels);
        }
        Entry {
            node,
            parent,
            nth,
            level: None,
            value,
            container,
        }
    }

    fn add_number(&self, node: NodeId, value: &mut Value) {
        if let Some(number) = self.numbers.get(&node) {
            let reason =
                if self.needs_master && (!number.display.is_empty() || number.reason.is_some()) {
                    Some("master_document_required")
                } else {
                    number.reason
                };
            if let Some(reason) = reason {
                value["number"] = Value::Null;
                value["number_reason"] = json!(reason);
            } else {
                value["number"] = json!(number.display);
            }
        } else {
            value["number"] = json!("");
        }
    }

    fn same_output(&self, owner: NodeId, node: NodeId) -> bool {
        self.addresses.visibility.enclosing(owner).next()
            == self.addresses.visibility.enclosing(node).next()
            && !self
                .traversal
                .get(&node)
                .is_some_and(|state| state.deleted_depth > 0 || state.outer_deleted_depth > 0)
    }

    fn short_title(&self, owner: NodeId, style: Option<&OutlineStyle>) -> Option<NodeId> {
        self.doc
            .node(owner)
            .children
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
                    && if self.layout.loaded {
                        style
                            .and_then(|style| style.arguments.get(argument))
                            .copied()
                            .unwrap_or(false)
                    } else {
                        argument == "1"
                    }
            })
    }

    fn title(&self, owner: NodeId) -> String {
        let mut text = String::new();
        self.write_title(
            owner,
            &self.doc.node(owner).children,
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
            match &self.doc.node(node).kind {
                NodeKind::Text { text: part } if !layout_only => text.push_str(part),
                NodeKind::Block { tag, args, .. } if tag == "inset" && !layout_only => {
                    let kind = args.as_deref().unwrap_or("");
                    if kind != "CommandInset label" && !kind.starts_with("Argument ") {
                        text.push_str(&extract_all_text(self.doc, node, usize::MAX, false));
                    }
                }
                NodeKind::Block { tag, .. } if tag == "layout" => {
                    self.write_title(owner, &self.doc.node(node).children, text, false);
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
                self.table_labels(owner, &self.doc.node(node).children, labels);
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
