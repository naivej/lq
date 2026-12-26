//! Class-based numbering shared by the CLI and Preview.

mod includes;
pub(crate) use includes::{ChildSource, IncludeMode, IncludedDocument};

use crate::ast::{Document, NodeId, NodeKind};
use crate::latex_math::plan_formula_lines;
use crate::paths::resolve_document_asset;
use crate::schema::{CounterLayout, OutlineLayout, default_heading_hierarchy};
use crate::text_utils::{
    ChangeContext, TraversalState, formula_source, header_value, inset_args, inset_param,
    is_non_output_inset,
};
use crate::tracked_changes::get_header;
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

#[derive(Clone, Debug, Default)]
pub(crate) struct NodeNumber {
    pub display: String,
    // A longtable can step the counter without displaying it. A subfloat
    // displays a local suffix in its caption and a qualified number in Outline.
    pub counter: Option<String>,
    pub reason: Option<&'static str>,
}

#[derive(Default)]
pub(crate) struct DocumentNumbers {
    nodes: HashMap<NodeId, NodeNumber>,
    formulas: HashMap<NodeId, Vec<Option<String>>>,
    includes: HashMap<NodeId, NumberedInclude>,
}

pub(crate) enum NumberedInclude {
    Numbered {
        numbers: Arc<DocumentNumbers>,
        source: Option<IncludedDocument>,
    },
    Unscanned {
        path: PathBuf,
        kind: &'static str,
        reason: &'static str,
    },
}

impl DocumentNumbers {
    pub(crate) fn get(&self, node: &NodeId) -> Option<&NodeNumber> {
        self.nodes.get(node)
    }

    pub(crate) fn formula(&self, node: NodeId) -> Option<&[Option<String>]> {
        self.formulas.get(&node).map(Vec::as_slice)
    }

    pub(crate) fn include_source(&self, node: NodeId) -> Option<&NumberedInclude> {
        self.includes.get(&node)
    }
}

/// A label in a continued theorem or list still refers to that
/// environment. Leaving the sequence restores the previous target.
#[derive(Default)]
pub(crate) struct Environment<'a, T> {
    saved: Option<(&'a str, T)>,
}

impl<'a, T: Clone> Environment<'a, T> {
    pub fn begin(&mut self, layout: &OutlineLayout, name: &'a str, current: &mut T) -> bool {
        if let Some((previous, _)) = self.saved.as_ref() {
            if *previous == name {
                return true;
            }
            self.end(current);
        }
        if layout.is_environment(name) {
            self.saved = Some((name, current.clone()));
        }
        false
    }

    pub fn end(&mut self, current: &mut T) {
        if let Some((_, previous)) = self.saved.take() {
            *current = previous;
        }
    }
}

/// Counters used while rendering listings, formulas, and disclosed content.
#[derive(Clone, Default)]
pub(crate) struct CounterState {
    chapter: String,
    local_labels: HashMap<String, u32>,
    floats: HashMap<String, u32>,
    subfloats: HashMap<String, u32>,
    equation: u32,
    thanks: u32,
    footnote: u32,
    subequation: Option<(u32, u32)>,
}

fn foot_symbol(n: u32) -> &'static str {
    ["?", "*", "†", "‡", "§", "¶", "‖", "**", "††", "‡‡"]
        .get(n as usize)
        .copied()
        .unwrap_or("?")
}

pub(crate) fn layout_in_title(layout: &OutlineLayout, name: &str) -> bool {
    layout
        .styles
        .get(name)
        .and_then(|style| style.in_title)
        .unwrap_or(matches!(
            name,
            "Title" | "Subtitle" | "Author" | "Date" | "Address"
        ))
}

impl CounterState {
    /// Disclosed notes start with fresh local counters and have no
    /// entries in the output document's numbering pass.
    pub(crate) fn local_label(&mut self, name: &str) -> u32 {
        let count = self.local_labels.entry(name.to_owned()).or_default();
        *count += 1;
        *count
    }

    pub(crate) fn footnote(&mut self, title: bool, deleted: bool) -> String {
        let count = if title {
            &mut self.thanks
        } else {
            &mut self.footnote
        };
        let n = *count + 1;
        if !deleted {
            *count = n;
        }
        if title {
            foot_symbol(n).into()
        } else {
            n.to_string()
        }
    }

    pub(crate) fn enter_chapter(&mut self, number: &str) {
        self.chapter = number.to_string();
        self.floats.clear();
        self.subfloats.clear();
    }

    pub(crate) fn float(&mut self, kind: &str, deleted: bool) -> String {
        let count = self.floats.get(kind).copied().unwrap_or_default() + 1;
        if !deleted {
            self.floats.insert(kind.to_string(), count);
        }
        if self.chapter.is_empty() {
            count.to_string()
        } else {
            format!("{}.{count}", self.chapter)
        }
    }

    pub(crate) fn reset_subfloats(&mut self, kind: &str) {
        self.subfloats.remove(kind);
    }

    pub(crate) fn subfloat(&mut self, kind: &str, deleted: bool) -> String {
        let count = self.subfloats.get(kind).copied().unwrap_or_default() + 1;
        if !deleted {
            self.subfloats.insert(kind.to_string(), count);
        }
        alphabetic(count, false)
    }

    pub(crate) fn enter_subequations(&mut self) {
        self.equation += 1;
        self.subequation = Some((self.equation, 0));
    }

    pub(crate) fn leave_subequations(&mut self) {
        self.subequation = None;
    }

    pub(crate) fn equation(&mut self, deleted: bool) -> String {
        if deleted {
            return "#".into();
        }
        if let Some((group, child)) = self.subequation.as_mut() {
            *child += 1;
            return format!("{group}{}", alphabetic(*child, false));
        }
        self.equation += 1;
        self.equation.to_string()
    }
}

pub(crate) fn heading_levels(layout: &OutlineLayout) -> HashMap<String, i32> {
    if layout.loaded {
        layout
            .styles
            .iter()
            .filter_map(|(name, style)| {
                let level = style.level.filter(|level| *level > -1000)?;
                Some((name.clone(), level))
            })
            .collect()
    } else {
        let mut levels = HashMap::new();
        for heading in default_heading_hierarchy() {
            levels.insert(format!("{}*", heading.layout), heading.toc_level);
            levels.insert(heading.layout, heading.toc_level);
        }
        levels
    }
}

pub(crate) fn float_kind(inset: &str) -> Option<&str> {
    inset
        .strip_prefix("Float ")
        .or_else(|| inset.strip_prefix("Wrap "))
        .map(str::trim)
}

pub(crate) fn include_is_listings(doc: &Document, node: NodeId) -> bool {
    let command = inset_param(doc, node, "LatexCommand")
        .unwrap_or_default()
        .to_ascii_lowercase();
    command.contains("lstinput") || command.contains("inputminted")
}

pub(crate) fn is_longtable(doc: &Document, node: NodeId) -> bool {
    doc.node(node).children.iter().any(|&child| {
        matches!(&doc.node(child).kind, NodeKind::Text { text }
            if text.contains("islongtable=\"true\""))
    })
}

fn is_caption(inset: &str) -> bool {
    inset == "Caption" || inset.starts_with("Caption ")
}

fn nested_caption_owner(doc: &Document, node: NodeId, inset: &str) -> bool {
    float_kind(inset).is_some()
        || matches!(inset, "listings" | "ERT")
        || inset.starts_with("listings ")
        || (inset == "Tabular" && is_longtable(doc, node))
}

pub(crate) fn own_captions(doc: &Document, root: NodeId) -> Vec<NodeId> {
    fn collect(doc: &Document, node: NodeId, out: &mut Vec<NodeId>) {
        if let Some(inset) = inset_args(doc, node) {
            if is_caption(inset) {
                out.push(node);
                return;
            }
            if nested_caption_owner(doc, node, inset) {
                return;
            }
        }
        for &child in &doc.node(node).children {
            collect(doc, child, out);
        }
    }

    let mut out = Vec::new();
    for &child in &doc.node(root).children {
        collect(doc, child, &mut out);
    }
    out
}

pub(crate) fn starts_appendix(doc: &Document, node: NodeId) -> bool {
    doc.node(node).children.iter().any(|&child| {
        matches!(&doc.node(child).kind, NodeKind::Property { key, .. }
            if key == "start_of_appendix")
    })
}

fn has_numbered_caption(doc: &Document, node: NodeId, branches: &HashMap<String, bool>) -> bool {
    fn find(
        doc: &Document,
        nodes: &[NodeId],
        branches: &HashMap<String, bool>,
        inherited: ChangeContext,
    ) -> bool {
        let mut state = inherited.enter();
        for &child in nodes {
            if let NodeKind::Property { key, .. } = &doc.node(child).kind {
                state.advance(key);
            }
            if is_non_output_inset(doc, child, branches) || state.deleted() {
                continue;
            }
            if let Some(inset) = inset_args(doc, child) {
                if is_caption(inset) {
                    if inset != "Caption Unnumbered" {
                        return true;
                    }
                    continue;
                }
                if nested_caption_owner(doc, child, inset) {
                    continue;
                }
            }
            if find(doc, &doc.node(child).children, branches, state) {
                return true;
            }
        }
        false
    }
    find(
        doc,
        &doc.node(node).children,
        branches,
        ChangeContext::CURRENT,
    )
}

pub(crate) fn is_deleted(state: &TraversalState) -> bool {
    state.deleted_depth > 0 || state.outer_deleted_depth > 0
}

pub(crate) fn requires_master(doc: &Document) -> bool {
    declared_master(doc).is_some()
}

pub(crate) fn declared_master(doc: &Document) -> Option<&str> {
    header_value(doc, "master")
        .map(|value| value.trim().trim_matches('"'))
        .filter(|value| !value.trim().is_empty())
}

const SECTION_COUNTERS: &[(&str, &str)] = &[
    ("Part", "part"),
    ("Chapter", "chapter"),
    ("Section", "section"),
    ("Subsection", "subsection"),
    ("Subsubsection", "subsubsection"),
    ("Paragraph", "paragraph"),
    ("Subparagraph", "subparagraph"),
];

fn heading_counter<'a>(layout: &'a OutlineLayout, name: &str) -> Option<&'a str> {
    let counter = if layout.loaded {
        layout.styles.get(name)?.counter.as_deref()
    } else {
        SECTION_COUNTERS
            .iter()
            .find_map(|(layout, counter)| (*layout == name).then_some(*counter))
    };
    counter.filter(|name| !name.is_empty() && *name != "none")
}

fn counter_definitions(
    layout: &OutlineLayout,
    chapters: bool,
    class: &str,
) -> HashMap<String, CounterLayout> {
    let mut rules = HashMap::new();
    for (name, within) in [
        ("part", ""),
        ("chapter", ""),
        ("section", if chapters { "chapter" } else { "" }),
        ("subsection", "section"),
        ("subsubsection", "subsection"),
        ("paragraph", "subsubsection"),
        ("subparagraph", "paragraph"),
        ("table", if chapters { "chapter" } else { "" }),
        ("figure", if chapters { "chapter" } else { "" }),
        ("algorithm", if chapters { "chapter" } else { "" }),
        ("listing", if chapters { "chapter" } else { "" }),
        ("footnote", if chapters { "chapter" } else { "" }),
        ("thanks", ""),
        ("enumi", ""),
        ("enumii", "enumi"),
        ("enumiii", "enumii"),
        ("enumiv", "enumiii"),
        // scrbook.layout adds Within chapter to the global equation
        // counter from stdcounters.inc. Local counters still override it.
        (
            "equation",
            if !layout.loaded && class == "scrbook" {
                "chapter"
            } else {
                ""
            },
        ),
    ] {
        rules.insert(
            name.to_string(),
            CounterLayout {
                within: Some(within.to_string()),
                label: match name {
                    "part" => Some(r"\Roman{part}".into()),
                    "thanks" => Some(r"\fnsymbol{thanks}".into()),
                    "enumi" => Some(r"\arabic{enumi}.".into()),
                    "enumii" => Some(r"(\alph{enumii})".into()),
                    "enumiii" => Some(r"\roman{enumiii}.".into()),
                    "enumiv" => Some(r"\Alph{enumiv}.".into()),
                    _ => None,
                },
                appendix_label: None,
            },
        );
    }
    for (name, rule) in &layout.counters {
        let entry = rules
            .entry(name.clone())
            .or_insert_with(CounterLayout::default);
        if rule.within.is_some() {
            entry.within.clone_from(&rule.within);
        }
        if rule.label.is_some() {
            entry.label.clone_from(&rule.label);
        }
        if rule.appendix_label.is_some() {
            entry.appendix_label.clone_from(&rule.appendix_label);
        }
    }
    for name in &layout.removed_counters {
        rules.remove(name);
    }
    for rule in rules.values_mut() {
        if rule
            .within
            .as_ref()
            .is_some_and(|parent| layout.removed_counters.contains(parent))
        {
            rule.within = None;
        }
    }
    rules
}

struct Pass<'a> {
    doc: &'a Document,
    layout: &'a OutlineLayout,
    levels: &'a HashMap<String, i32>,
    branches: &'a HashMap<String, bool>,
    master_branches: &'a HashMap<String, bool>,
    rules: &'a HashMap<String, CounterLayout>,
    state: &'a mut NumberingState,
    numbers: DocumentNumbers,
    appendix_counter: &'a str,
    max_level: i32,
    source: Option<&'a Path>,
    root: Option<&'a Path>,
    system_docs: Option<&'a Path>,
    sources: &'a mut includes::Sources,
    numbered_captions: HashSet<NodeId>,
}

#[derive(Default)]
struct NumberingState {
    values: HashMap<String, u32>,
    appendix: bool,
    subequations: Option<(String, u32)>,
    open_files: Vec<PathBuf>,
}

#[derive(Default)]
struct ParentFloat {
    number: Option<String>,
    subfloats: u32,
}

#[derive(Clone, Copy, Default)]
struct ParagraphContext {
    enumeration_depth: usize,
    in_title: bool,
    caption_owner: Option<CaptionOwner>,
}

#[derive(Clone, Copy)]
struct CaptionOwner {
    node: NodeId,
    subfloat: bool,
}

pub(crate) fn number_document(
    doc: &Document,
    body: &[NodeId],
    layout: &OutlineLayout,
    branches: &HashMap<String, bool>,
    file: Option<&Path>,
    system_docs: Option<&Path>,
    mode: IncludeMode,
) -> DocumentNumbers {
    let class = header_value(doc, "textclass").unwrap_or("article");
    let levels = heading_levels(layout);
    let chapters = if layout.loaded {
        levels.contains_key("Chapter")
    } else {
        class.contains("book") || class.contains("report") || class == "memoir"
    };
    let appendix_counter = layout
        .style_order
        .iter()
        .filter_map(|name| {
            let level = *levels.get(name)?;
            (level >= 0).then_some((level, heading_counter(layout, name)?))
        })
        .min_by_key(|(level, _)| *level)
        .map(|(_, counter)| counter)
        .unwrap_or(if chapters { "chapter" } else { "section" });
    let rules = counter_definitions(layout, chapters, class);
    let mut state = NumberingState {
        open_files: file
            .and_then(|path| path.canonicalize().ok())
            .into_iter()
            .collect(),
        ..NumberingState::default()
    };
    let mut pass = Pass {
        doc,
        layout,
        levels: &levels,
        branches,
        master_branches: branches,
        rules: &rules,
        state: &mut state,
        numbers: DocumentNumbers::default(),
        appendix_counter,
        max_level: header_value(doc, "secnumdepth")
            .and_then(|value| value.trim().parse().ok())
            .unwrap_or(3),
        source: file,
        root: file,
        system_docs,
        sources: &mut includes::Sources::new(mode),
        numbered_captions: HashSet::new(),
    };
    pass.walk(
        body,
        ChangeContext::CURRENT,
        None,
        ParagraphContext::default(),
    );
    pass.numbers
}

impl Pass<'_> {
    fn walk(
        &mut self,
        nodes: &[NodeId],
        inherited: ChangeContext,
        mut parent: Option<&mut ParentFloat>,
        context: ParagraphContext,
    ) {
        let mut state = inherited.enter();
        let mut previous_layout = None;
        for &node in nodes {
            let data = self.doc.node(node);
            if let NodeKind::Property { key, .. } = &data.kind {
                state.advance(key);
                continue;
            }
            if is_non_output_inset(self.doc, node, self.branches) {
                continue;
            }
            let mut nested = context;
            if let NodeKind::Block { tag, args, .. } = &data.kind {
                if tag == "layout" {
                    if starts_appendix(self.doc, node) && !self.state.appendix && !state.deleted() {
                        let appendix_counter = self.appendix_counter;
                        self.reset_children(appendix_counter);
                        self.state.values.remove(appendix_counter);
                        self.state.appendix = true;
                    }
                    if let Some(name) = args.as_deref().map(str::trim) {
                        nested.in_title |= layout_in_title(self.layout, name);
                        if !state.deleted() {
                            self.number_layout(
                                node,
                                name,
                                previous_layout != Some(name),
                                context.enumeration_depth,
                            );
                            previous_layout = Some(name);
                        }
                    }
                } else if tag == "deeper"
                    && previous_layout.is_some_and(|name| self.layout.is_enumeration(name))
                {
                    nested.enumeration_depth += 1;
                }
            }
            if let Some(inset) = inset_args(self.doc, node) {
                if inset == "ERT" || inset.starts_with("FormulaMacro") {
                    continue;
                }
                if inset == "Formula" || inset.starts_with("Formula ") {
                    let src = formula_source(self.doc, node);
                    // Display math inside a deleted float participates in work-area numbering.
                    self.formula(node, &src, state.locally_deleted());
                    continue;
                }
                if is_caption(inset)
                    && inset != "Caption Unnumbered"
                    && !state.deleted()
                    && let Some(owner) = context.caption_owner
                {
                    self.caption_number(node, owner, parent.as_deref_mut());
                }
                if inset.starts_with("Flex Subequations") && !state.deleted() {
                    let group = self.step("equation");
                    self.record(node, group.clone(), true, true);
                    let previous = self.state.subequations.take();
                    self.state.subequations = group.map(|number| (number, 0));
                    self.walk(&data.children, state, parent.as_deref_mut(), nested);
                    self.state.subequations = previous;
                    continue;
                }
                if inset == "listings" || inset.starts_with("listings ") {
                    nested.caption_owner = Some(CaptionOwner {
                        node,
                        subfloat: false,
                    });
                    let has_caption = !inset_param(self.doc, node, "inline")
                        .is_some_and(|value| value.eq_ignore_ascii_case("true"))
                        && has_numbered_caption(self.doc, node, self.branches);
                    let numbered = has_caption && !state.deleted();
                    let number = if has_caption {
                        self.next_value("listing", numbered)
                    } else {
                        None
                    };
                    self.record(node, number, numbered, numbered);
                } else if inset.starts_with("CommandInset include")
                    && include_is_listings(self.doc, node)
                {
                    let numbered = !state.deleted();
                    let number = self.next_value("listing", numbered);
                    self.record(node, number, numbered, numbered);
                } else if matches!(inset, "CommandInset include" | "CommandInset input")
                    && !state.deleted()
                {
                    self.include(node, state, parent.as_deref_mut());
                } else if inset == "Foot" || inset.starts_with("Flex ") {
                    self.number_local_inset(node, inset, context, state);
                }
                if let Some(kind) = float_kind(inset) {
                    let deleted = state.deleted();
                    let has_caption = has_numbered_caption(self.doc, node, self.branches);
                    nested.caption_owner = Some(CaptionOwner {
                        node,
                        subfloat: parent.is_some(),
                    });
                    if let Some(owner) = parent.as_deref_mut() {
                        if has_caption {
                            let suffix = alphabetic(owner.subfloats + 1, false);
                            if !deleted {
                                owner.subfloats += 1;
                            }
                            let display = if deleted {
                                String::new()
                            } else {
                                format!("{}{suffix}", owner.number.as_deref().unwrap_or_default())
                            };
                            self.numbers.nodes.insert(
                                node,
                                NodeNumber {
                                    display,
                                    counter: Some(suffix),
                                    reason: None,
                                },
                            );
                        }
                        self.walk(&data.children, state, Some(owner), nested);
                    } else {
                        let number = if has_caption {
                            self.next_value(kind, !deleted)
                        } else {
                            None
                        };
                        let shown = has_caption && !deleted;
                        self.record(node, number.clone(), shown, shown);
                        self.walk(
                            &data.children,
                            state,
                            Some(&mut ParentFloat {
                                number,
                                subfloats: 0,
                            }),
                            nested,
                        );
                    }
                    continue;
                } else if inset == "Tabular" && is_longtable(self.doc, node) {
                    nested.caption_owner = Some(CaptionOwner {
                        node,
                        subfloat: false,
                    });
                    let number = self.step("table");
                    let shown =
                        !state.deleted() && has_numbered_caption(self.doc, node, self.branches);
                    self.record(node, number, shown, shown);
                }
            }
            if !data.children.is_empty() {
                self.walk(&data.children, state, parent.as_deref_mut(), nested);
            }
        }
    }

    fn include(
        &mut self,
        node: NodeId,
        inherited: ChangeContext,
        parent: Option<&mut ParentFloat>,
    ) {
        let Some(filename) = inset_param(self.doc, node, "filename") else {
            return;
        };
        let command = inset_param(self.doc, node, "LatexCommand")
            .unwrap_or_default()
            .to_ascii_lowercase();
        let lyx_child = filename.to_ascii_lowercase().ends_with(".lyx");
        if command.contains("verbatim") || !lyx_child && self.sources.mode != IncludeMode::Audit {
            return;
        }
        let path = resolve_document_asset(
            filename,
            [
                self.source.and_then(Path::parent),
                self.root.and_then(Path::parent),
                self.system_docs,
            ]
            .into_iter()
            .flatten(),
        );
        if !lyx_child {
            self.unscanned_include(node, path, "tex", "unsupported_source");
            return;
        }
        let Ok(canonical) = path.canonicalize() else {
            let reason = if path.exists() {
                "unreadable"
            } else {
                "missing"
            };
            self.unscanned_include(node, path, "child", reason);
            return;
        };
        if self.state.open_files.contains(&canonical) {
            self.unscanned_include(node, path, "child", "recursive_include");
            return;
        }
        let (source, retain) = match self.sources.load(&path, canonical, self.master_branches) {
            Ok(child) => child,
            Err(reason) => {
                self.unscanned_include(node, path, "child", reason);
                return;
            }
        };
        self.state.open_files.push(source.canonical.clone());
        let numbers = {
            let mut child = Pass {
                doc: &source.doc,
                layout: self.layout,
                levels: self.levels,
                branches: &source.branches,
                master_branches: self.master_branches,
                rules: self.rules,
                state: &mut *self.state,
                numbers: DocumentNumbers::default(),
                appendix_counter: self.appendix_counter,
                max_level: self.max_level,
                source: Some(&path),
                root: self.root,
                system_docs: self.system_docs,
                sources: self.sources,
                numbered_captions: HashSet::new(),
            };
            child.walk(&source.body, inherited, parent, ParagraphContext::default());
            child.numbers
        };
        self.state.open_files.pop();
        let source = retain.then_some(IncludedDocument { path, source });
        self.numbers.includes.insert(
            node,
            NumberedInclude::Numbered {
                numbers: Arc::new(numbers),
                source,
            },
        );
    }

    fn unscanned_include(
        &mut self,
        node: NodeId,
        path: PathBuf,
        kind: &'static str,
        reason: &'static str,
    ) {
        if self.sources.mode == IncludeMode::Audit {
            self.numbers
                .includes
                .insert(node, NumberedInclude::Unscanned { path, kind, reason });
        }
    }

    fn caption_number(
        &mut self,
        node: NodeId,
        owner: CaptionOwner,
        parent: Option<&mut ParentFloat>,
    ) {
        let Some(number) = self.numbers.get(&owner.node).cloned() else {
            return;
        };
        let first = self.numbered_captions.insert(owner.node);
        if first || is_longtable(self.doc, owner.node) {
            self.numbers.nodes.insert(node, number);
        } else if owner.subfloat
            && let Some(parent) = parent
        {
            parent.subfloats += 1;
            let suffix = alphabetic(parent.subfloats, false);
            let display = format!("{}{suffix}", parent.number.as_deref().unwrap_or_default());
            self.numbers.nodes.insert(
                node,
                NodeNumber {
                    display,
                    counter: Some(suffix),
                    reason: None,
                },
            );
        } else {
            let inset = inset_args(self.doc, owner.node).unwrap_or("");
            let kind = float_kind(inset).unwrap_or("listing");
            let next = self.step(kind);
            self.record(node, next, true, true);
        }
    }

    fn formula(&mut self, node: NodeId, src: &str, deleted: bool) {
        // Only display environments can advance an equation counter.
        if !src.starts_with("\\begin{") {
            return;
        }
        let plan = plan_formula_lines(src);
        let numbers = plan
            .lines
            .iter()
            .map(|line| {
                if !line.consumes_number {
                    None
                } else if deleted {
                    Some("#".into())
                } else if let Some((group, child)) = self.state.subequations.as_mut() {
                    *child += 1;
                    Some(format!("{group}{}", alphabetic(*child, false)))
                } else {
                    self.step("equation")
                }
            })
            .collect();
        self.numbers.formulas.insert(node, numbers);
    }

    fn number_layout(&mut self, node: NodeId, name: &str, first_in_sequence: bool, depth: usize) {
        let style = self.layout.styles.get(name);
        if self.layout.is_enumeration(name) {
            let stem = style
                .and_then(|style| style.counter.as_deref())
                .filter(|counter| !counter.is_empty())
                .unwrap_or("enum");
            let Some(suffix) = ["i", "ii", "iii", "iv"].get(depth) else {
                self.record(node, None, true, true);
                return;
            };
            let counter = format!("{stem}{suffix}");
            if first_in_sequence {
                if style.and_then(|style| style.step_parent_counter) == Some(true)
                    && let Some(parent) = self.parent_counter(&counter).map(str::to_owned)
                {
                    self.step(&parent);
                }
                if style.and_then(|style| style.resume_counter) != Some(true) {
                    self.state.values.remove(&counter);
                }
            }
            let value = self.step(&counter);
            self.record(node, value, true, true);
            return;
        }
        if self
            .levels
            .get(name)
            .is_some_and(|&level| level > self.max_level)
        {
            return;
        }
        if !first_in_sequence
            && style.and_then(|style| style.latex_type.as_deref()) == Some("environment")
        {
            return;
        }
        if let Some(counter) = heading_counter(self.layout, name).or_else(|| {
            style
                .and_then(|style| style.counter.as_deref())
                .filter(|name| !name.is_empty() && *name != "none")
        }) {
            let value = self.step(counter);
            self.record(node, value, true, true);
        }
    }

    fn number_local_inset(
        &mut self,
        node: NodeId,
        inset: &str,
        context: ParagraphContext,
        state: ChangeContext,
    ) {
        let foot = inset == "Foot";
        let layout = if foot && context.in_title {
            "Foot:InTitle"
        } else {
            inset
        };
        let style = self.layout.inset_style(layout);
        let counter = style
            .and_then(|style| style.inset_counter.as_deref())
            .or_else(|| {
                foot.then_some(if context.in_title {
                    "thanks"
                } else {
                    "footnote"
                })
            });
        if let Some(counter) = counter {
            let active = !state.deleted();
            let value = self.next_value(counter, active);
            if active
                && style.and_then(|style| style.step_parent_counter) == Some(true)
                && let Some(parent) = self.parent_counter(counter).map(str::to_owned)
            {
                self.step(&parent);
            }
            self.record(node, value, active, active);
        }
    }

    fn record(&mut self, node: NodeId, value: Option<String>, display: bool, expected: bool) {
        let reason = (expected && value.is_none()).then_some("unsupported_counter");
        self.numbers.nodes.insert(
            node,
            NodeNumber {
                display: if display {
                    value.clone().unwrap_or_default()
                } else {
                    String::new()
                },
                counter: value,
                reason,
            },
        );
    }

    fn reset_children(&mut self, stepped: &str) {
        let rules = &self.rules;
        self.state.values.retain(|name, _| {
            let mut cursor = name.as_str();
            for _ in 0..rules.len() {
                let Some(parent) = rules
                    .get(cursor)
                    .and_then(|rule| rule.within.as_deref())
                    .filter(|name| !name.is_empty() && *name != "none")
                else {
                    return true;
                };
                if parent == stepped {
                    return false;
                }
                cursor = parent;
            }
            true
        });
    }

    fn parent_counter(&self, name: &str) -> Option<&str> {
        self.rules
            .get(name)?
            .within
            .as_deref()
            .filter(|name| !name.is_empty() && *name != "none")
    }

    fn step(&mut self, name: &str) -> Option<String> {
        self.next_value(name, true)
    }

    fn next_value(&mut self, name: &str, advance: bool) -> Option<String> {
        if !self.rules.contains_key(name) {
            return None;
        }
        if advance {
            self.reset_children(name);
        }
        let previous = self.state.values.get(name).copied();
        self.state
            .values
            .insert(name.to_string(), previous.unwrap_or_default() + 1);
        let formatted = self.format_counter(name, &mut Vec::new());
        if !advance {
            if let Some(value) = previous {
                self.state.values.insert(name.to_string(), value);
            } else {
                self.state.values.remove(name);
            }
        }
        formatted
    }

    fn format_counter(&self, name: &str, stack: &mut Vec<String>) -> Option<String> {
        let rule = self.rules.get(name)?;
        if stack.iter().any(|current| current == name) {
            return None;
        }
        stack.push(name.to_string());
        let value = self.state.values.get(name).copied().unwrap_or_default();
        let template = if self.state.appendix {
            rule.appendix_label.as_deref().or(rule.label.as_deref())
        } else {
            rule.label.as_deref()
        };
        let formatted = if self.state.appendix
            && name == self.appendix_counter
            && matches!(name, "chapter" | "section")
            && rule.appendix_label.is_none()
        {
            Some(alphabetic(value, true))
        } else if let Some(template) = template.filter(|s| !s.is_empty()) {
            self.apply_format(template, stack)
        } else if let Some(parent) = self.parent_counter(name) {
            self.format_counter(parent, stack)
                .map(|prefix| format!("{prefix}.{value}"))
        } else {
            Some(value.to_string())
        };
        stack.pop();
        formatted
    }

    fn apply_format(&self, template: &str, stack: &mut Vec<String>) -> Option<String> {
        static FORMAT: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(
                r"\\(?:(arabic|Alph|alph|Roman|roman|fnsymbol|the)\{([^}]+)\}|the([a-zA-Z@]+))",
            )
            .unwrap()
        });
        let mut output = String::new();
        let mut end = 0;
        for matched in FORMAT.captures_iter(template) {
            let token = matched.get(0)?;
            let literal = &template[end..token.start()];
            if literal.contains('\\') {
                return None;
            }
            output.push_str(literal);
            let counter = matched.get(2).or_else(|| matched.get(3))?.as_str();
            let value = self.state.values.get(counter).copied().unwrap_or_default();
            let part = match matched.get(1).map(|kind| kind.as_str()).unwrap_or("the") {
                "arabic" => value.to_string(),
                "Alph" => alphabetic(value, true),
                "alph" => alphabetic(value, false),
                "Roman" => roman(value),
                "roman" => roman(value).to_ascii_lowercase(),
                "fnsymbol" => foot_symbol(value).into(),
                _ => self.format_counter(counter, stack)?,
            };
            output.push_str(&part);
            end = token.end();
        }
        let rest = &template[end..];
        if rest.contains('\\') {
            return None;
        }
        output.push_str(rest);
        Some(output)
    }
}

fn has_document_body(doc: &Document) -> bool {
    let is_tag = |node, expected| matches!(&doc.node(node).kind, NodeKind::Block { tag, .. } if tag == expected);
    get_header(doc).is_some()
        && doc.node(doc.root()).children.iter().any(|&node| {
            is_tag(node, "document")
                && doc
                    .node(node)
                    .children
                    .iter()
                    .any(|&child| is_tag(child, "body"))
        })
}

pub(crate) fn alphabetic(mut value: u32, uppercase: bool) -> String {
    let mut letters = Vec::new();
    let start = if uppercase { b'A' } else { b'a' };
    while value > 0 {
        value -= 1;
        letters.push(char::from(start + (value % 26) as u8));
        value /= 26;
    }
    letters.into_iter().rev().collect()
}

fn roman(mut value: u32) -> String {
    if value > 3999 {
        return value.to_string();
    }
    let mut output = String::new();
    for (digit, letters) in [
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ] {
        while value >= digit {
            value -= digit;
            output.push_str(letters);
        }
    }
    output
}
