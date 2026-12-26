//! Document index, authors, branches, bibliography (Deno `indexDocument` cluster).

use super::flow::{self, LayoutRole};
use super::insets;
use super::labels::{LabelKind, Labels};
use super::mapping::{self, find_property, inset_kind};
use super::{FloatListEntry, LiveNavEntry, LiveNavigate, LiveOutlineEntry, RenderCtx};
use crate::ast::{Document, NodeId, NodeKind};
use crate::bib::{bibliography_filenames, for_each_citation};
use crate::latex_math::{MathMacroMap, literal_commands, parse_newcommands};
use crate::paths::{TextReadError, read_text_file};
use crate::text_utils::{ChangeContext, inset_param, is_non_output_inset};
use std::collections::HashSet;
use std::path::Path;
use std::rc::Rc;

pub(crate) fn extract_math_macros(ast: &Document) -> Option<MathMacroMap> {
    let preamble = find_named_block(ast, ast.root(), "preamble")?;
    let mut text = String::new();
    collect_text(ast, preamble, &mut text);
    let map = parse_newcommands(&text);
    if map.is_empty() { None } else { Some(map) }
}

/// Numbered layouts set the destination of following labels. Resolve the
/// title only if an Outline row or a label needs it. A continuation can
/// share a counter with the first paragraph and still have its own title.
#[derive(Clone, Default)]
struct Target {
    counter: Option<NodeId>,
    paragraph: Option<NodeId>,
    title: Option<Rc<str>>,
}

impl Target {
    fn title(&mut self, ctx: &RenderCtx<'_>) -> Option<Rc<str>> {
        let Some(node) = self.paragraph else {
            return self.title.clone();
        };
        let title = self.title.get_or_insert_with(|| {
            let name = match &ctx.ast.node(node).kind {
                NodeKind::Block {
                    args: Some(name), ..
                } => name.trim(),
                _ => "",
            };
            flow::heading_plain_text(ctx, node, name).into()
        });
        (!title.is_empty()).then(|| title.clone())
    }

    fn counter_name<'a>(&self, ctx: &'a RenderCtx<'_>) -> Option<&'a str> {
        let NodeKind::Block {
            tag,
            args: Some(name),
            ..
        } = &ctx.ast.node(self.counter?).kind
        else {
            return None;
        };
        if tag != "layout" {
            return None;
        }
        let name = name.trim();
        Some(
            ctx.numbering
                .styles
                .get(name)
                .and_then(|s| s.counter.as_deref())
                .unwrap_or(name),
        )
    }

    fn number<'a>(&self, ctx: &'a RenderCtx<'_>) -> &'a str {
        self.counter
            .and_then(|id| ctx.number_at(id))
            .and_then(|n| n.counter.as_deref())
            .unwrap_or_default()
    }
}

#[derive(Clone, Copy, Default)]
struct Scope<'a> {
    body: bool,
    heading: bool,
    in_float: bool,
    number: Option<&'a str>,
    caption: Option<&'a Rc<str>>,
}

pub(crate) fn index_document(nodes: &[NodeId], ctx: &mut RenderCtx<'_>) {
    walk_index(
        nodes,
        ctx,
        &mut Target::default(),
        Scope {
            body: true,
            ..Scope::default()
        },
        ChangeContext::CURRENT,
    );
    ctx.counters = crate::counters::CounterState::default();
    ctx.float_number_stack.clear();
    ctx.float_stack.clear();
    ctx.longtable_number = None;
}

fn walk_index(
    nodes: &[NodeId],
    ctx: &mut RenderCtx<'_>,
    current: &mut Target,
    scope: Scope<'_>,
    inherited: ChangeContext,
) {
    // This pass walks the master. Child documents have their own pass
    // below and borrow the corresponding ChildSource during each include.
    let doc = ctx.ast;
    let mut environment = crate::counters::Environment::default();
    let mut state = inherited.enter();
    for &id in nodes {
        let node = doc.node(id);
        let (tag, kind) = match &node.kind {
            NodeKind::Property { key, .. } => {
                state.advance(key);
                continue;
            }
            NodeKind::Block { tag, args, .. } => {
                (tag.as_str(), args.as_deref().unwrap_or("").trim())
            }
            _ => continue,
        };
        let children = node.children.as_slice();
        if tag == "layout" {
            let mut child = Scope {
                body: false,
                heading: false,
                ..scope
            };
            let role = flow::role(kind, ctx);
            if matches!(role, LayoutRole::Omit) {
                continue;
            }
            child.heading = matches!(role, LayoutRole::Heading { .. });
            if !state.deleted() {
                let continuation = environment.begin(&ctx.numbering, kind, current);
                if child.heading || ctx.number_at(id).is_some() {
                    current.counter = Some(id);
                    // The active list counter is enumi/enumii, not the
                    // layout's stem. InsetLabel uses its PrettyFormat.
                    current.paragraph = (!ctx.numbering.is_enumeration(kind)).then_some(id);
                    current.title = None;
                } else if continuation
                    && ctx
                        .numbering
                        .styles
                        .get(kind)
                        .is_some_and(|style| style.counter.is_some())
                {
                    current.paragraph = Some(id);
                    current.title = None;
                }
            }
            if scope.body
                && let LayoutRole::Heading { level, .. } = role
            {
                let text = current.title(ctx).unwrap_or_default().to_string();
                let number = current.number(ctx).to_owned();
                ctx.heading_rows.insert(id, ctx.outline.len());
                ctx.outline.push(LiveOutlineEntry {
                    line: ctx.master_line(id),
                    level,
                    id: flow::section_id(&number, &text),
                    number,
                    text,
                });
            }
            walk_index(children, ctx, current, child, state);
            continue;
        }
        if tag != "inset" {
            walk_index(children, ctx, current, scope, state);
            continue;
        }
        if is_non_output_inset(doc, id, ctx.branches())
            || index_generated_inset(ctx, id, kind, state)
        {
            continue;
        }
        let child = Scope {
            body: false,
            heading: false,
            ..scope
        };
        if let Some(variant) = crate::counters::float_kind(kind) {
            let nested = scope.in_float;
            let taken = ctx
                .number_at(id)
                .filter(|_| !state.deleted())
                .and_then(|n| n.counter.clone());
            let caps = insets::float_own_captions(doc, id);
            let listed = !state.deleted()
                && super::floats::open(ctx, id, variant, taken.as_deref(), nested, &caps);
            let caption: Rc<str> = if let Some(ref taken) = taken {
                let prefix = if nested {
                    insets::subfloat_nameref_prefix(variant)
                } else {
                    insets::float_nameref_prefix(variant)
                };
                format!("{prefix} {taken}")
            } else {
                caps.iter()
                    .map(|&c| insets::collect_visible_text(ctx, c))
                    .collect::<Vec<_>>()
                    .join(" ")
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
            }
            .into();
            let path = if nested {
                ctx.float_number_stack
                    .last()
                    .zip(taken.as_deref())
                    .map(|(p, n)| format!("{p}-{n}"))
            } else {
                taken.clone()
            };
            let stack_len = ctx.float_number_stack.len();
            if let Some(path) = path {
                ctx.float_number_stack.push(path);
            }
            let inner = Scope {
                number: taken.as_deref().or(scope.number),
                caption: Some(&caption),
                in_float: true,
                ..child
            };
            walk_index(children, ctx, current, inner, state);
            ctx.float_number_stack.truncate(stack_len);
            if listed {
                super::floats::close(ctx);
            }
            continue;
        }
        if (kind == "Tabular" || kind.starts_with("Tabular "))
            && insets::tabular_is_longtable(doc, id)
        {
            // LyX steps once per longtable, including tracked-deleted ones.
            let taken = ctx.number_at(id).and_then(|number| number.counter.clone());
            let caps = insets::float_own_captions(doc, id);
            let listed = !state.deleted()
                && !caps.is_empty()
                && super::floats::open(ctx, id, "table", taken.as_deref(), false, &caps);
            let caption = taken.as_ref().map(|n| Rc::from(format!("Table {n}")));
            if !state.deleted() && taken.is_some() {
                // A longtable remains current even without a caption.
                *current = Target {
                    counter: Some(id),
                    paragraph: None,
                    title: caption.clone(),
                };
            }
            let inner = Scope {
                number: taken.as_deref().or(scope.number),
                caption: caption.as_ref().or(scope.caption),
                ..child
            };
            walk_index(children, ctx, current, inner, state);
            if listed {
                super::floats::close(ctx);
            }
            continue;
        }
        if kind == "listings"
            || kind.starts_with("listings ")
            || (kind.starts_with("CommandInset include") && insets::include_is_listings(doc, id))
        {
            let taken = ctx.number_at(id).and_then(|n| n.counter.clone());
            let inner = Scope {
                number: taken.as_deref().or(scope.number),
                ..child
            };
            walk_index(children, ctx, current, inner, state);
            continue;
        }
        if let Some(caption) = ctx.extra_captions.get(&id) {
            let title = caption.title.clone();
            let number = caption.number.clone();
            let inner = Scope {
                number: Some(&number),
                caption: Some(&title),
                ..child
            };
            walk_index(children, ctx, current, inner, state);
            continue;
        }
        if kind.starts_with("CommandInset label") {
            if !state.deleted()
                && let Some(name) = find_property(doc, id, "name")
            {
                let kind_hint = if scope.number.is_some() {
                    LabelKind::Float
                } else if scope.heading {
                    LabelKind::Heading
                } else {
                    LabelKind::Other(ctx.master_line(id))
                };
                let title = scope
                    .caption
                    .filter(|s| !s.is_empty())
                    .cloned()
                    .or_else(|| current.title(ctx));
                let number = scope
                    .number
                    .unwrap_or_else(|| current.number(ctx))
                    .to_owned();
                let counter = current.counter.filter(|_| scope.number.is_none());
                ctx.labels
                    .define(id, name, number, kind_hint, title, counter);
            }
            continue;
        }
        if kind.starts_with("FormulaMacro") {
            continue;
        }
        if kind.starts_with("Flex Subequations") {
            if let Some(parent) = ctx.number_at(id).and_then(|n| n.counter.clone()) {
                insets::walk_subequation_labels(children, ctx, &parent, state);
            }
            continue;
        }
        if (kind == "Foot" || kind.starts_with("Flex ")) && ctx.number_at(id).is_some() {
            // Like InsetText::updateBuffer, keep a numbered inset's
            // active counter local to its contents.
            let mut local = Target {
                counter: Some(id),
                ..Target::default()
            };
            walk_index(
                children,
                ctx,
                &mut local,
                Scope {
                    in_float: child.in_float,
                    ..Scope::default()
                },
                state,
            );
            continue;
        }
        if kind.starts_with("Formula") {
            if !state.deleted() {
                let src = insets::formula_source(doc, id);
                if src.starts_with("\\begin{") || src.contains("\\label") {
                    insets::index_formula(id, &crate::latex_math::plan_formula_lines(&src), ctx);
                }
            }
            continue;
        }
        if kind.starts_with("Branch ") {
            let outer = current.clone();
            walk_index(
                children,
                ctx,
                current,
                Scope {
                    body: false,
                    ..scope
                },
                state,
            );
            if current.counter != outer.counter && current.paragraph.is_some() {
                // InsetLabel searches outward for a matching paragraph.
                // The inner heading affects numbering in the parent but
                // its text is local to this branch.
                if current.counter_name(ctx) == outer.counter_name(ctx) {
                    current.paragraph = outer.paragraph;
                    current.title = outer.title;
                } else {
                    current.paragraph = None;
                    current.title = None;
                }
            }
            continue;
        }
        if kind.starts_with("CommandInset citation")
            && let Some(key) = inset_param(doc, id, "key")
        {
            ctx.cited_keys
                .extend(crate::text_utils::split_keys(key).map(str::to_owned));
        }
        if kind.starts_with("CommandInset bibtex") {
            if let Some(v) = inset_param(doc, id, "bibfiles") {
                ctx.bibfiles = v.to_owned();
            }
            if let Some(v) = find_property(doc, id, "btprint") {
                ctx.btprint = v;
            }
            if let Some(v) = find_property(doc, id, "options") {
                ctx.biboptions = v;
            }
        }
        walk_index(
            children,
            ctx,
            current,
            Scope {
                body: false,
                ..scope
            },
            state,
        );
    }
    environment.end(current);
}

// The reading pane also shows citations inside private notes that don't go
// into the printed list. Included documents can add further keys during
// rendering, so keep their master's full database available.
fn chip_keys(doc: &Document) -> Option<HashSet<String>> {
    let mut keys = HashSet::new();
    let commands = mapping::collect_blocks(
        doc,
        doc.root(),
        |doc, id| {
            matches!(&doc.node(id).kind, NodeKind::Block { tag, args: Some(name), .. }
            if tag == "inset" && name.starts_with("CommandInset "))
        },
        None,
    );
    for id in commands {
        match inset_kind(doc, id).as_str() {
            "CommandInset include" | "CommandInset input" => return None,
            "CommandInset citation" => {
                if let Some(list) = find_property(doc, id, "key")
                    .filter(|k| !k.is_empty())
                    .or_else(|| find_property(doc, id, "name"))
                {
                    keys.extend(crate::text_utils::split_keys(&list).map(str::to_owned));
                }
            }
            _ => {}
        }
    }
    Some(keys)
}

pub(crate) fn load_bibliography(ctx: &mut RenderCtx<'_>) {
    let Some(file_path) = ctx.file_path.clone() else {
        return;
    };
    if ctx.bibfiles.is_empty() {
        return;
    }
    let needed = if ctx.btprint == "btPrintCited" {
        chip_keys(ctx.doc())
    } else {
        None
    };
    let dir = file_path.parent().unwrap_or_else(|| Path::new("."));
    let names: Vec<String> = bibliography_filenames(&ctx.bibfiles, |name| {
        dir.join(name).is_file()
            || ctx
                .system_doc_dir
                .as_ref()
                .is_some_and(|root| root.join(name).is_file())
    })
    .map(|name| name.into_owned())
    .collect();
    for name in names {
        let mut tries = vec![dir.join(&name)];
        if let Some(doc) = &ctx.system_doc_dir {
            tries.push(doc.join(&name));
        }
        let mut loaded = false;
        for full in tries {
            match read_text_file(&full) {
                Ok(text) => {
                    for_each_citation(
                        &text,
                        |key| {
                            needed.as_ref().is_none_or(|keys| {
                                keys.contains(key) || ctx.cited_keys.contains(key)
                            })
                        },
                        |c| {
                            ctx.bib.insert(c.key.clone(), c);
                        },
                    );
                    loaded = true;
                    break;
                }
                Err(TextReadError::NotUtf8) => {
                    ctx.warnings.add(format!(
                        "Bibliography file '{name}' exists but is not valid UTF-8."
                    ));
                    loaded = true;
                    break;
                }
                Err(_) => {}
            }
        }
        if !loaded {
            ctx.warnings
                .add(format!("Could not read bibliography file '{name}'."));
        }
    }
}

// Printed lists can precede their entries. Visit included files in document order
// here, before rendering, using the same child context as the reading pane.
fn index_child_lists(
    doc: &Document,
    nodes: &[NodeId],
    ctx: &mut RenderCtx<'_>,
    inherited: ChangeContext,
) {
    let mut state = inherited.enter();
    for &id in nodes {
        let node = doc.node(id);
        match &node.kind {
            NodeKind::Property { key, .. } => state.advance(key),
            NodeKind::Block { tag, args, .. } => {
                let kind = args.as_deref().unwrap_or("").trim();
                if tag == "layout" && matches!(flow::role(kind, ctx), LayoutRole::Omit) {
                    continue;
                }
                if tag == "inset"
                    && (is_non_output_inset(doc, id, ctx.branches())
                        || index_generated_inset(ctx, id, kind, state))
                {
                    continue;
                }
                index_child_lists(doc, &node.children, ctx, state);
            }
            _ => {}
        }
    }
}

fn index_generated_inset(
    ctx: &mut RenderCtx<'_>,
    id: NodeId,
    kind: &str,
    state: ChangeContext,
) -> bool {
    if super::catalog::collect(ctx, id, kind) {
        return true;
    }
    if state.deleted() {
        return kind == "ERT";
    }
    if kind == "ERT" {
        let tex = crate::prose::ert_text(ctx.doc(), id);
        for command in literal_commands(&tex).filter(|cmd| cmd.name == "label") {
            ctx.labels.ert.extend(command.keys().map(str::to_owned));
        }
        return true;
    }
    if ctx.foreign.is_some() {
        if kind == "CommandInset label"
            && let Some(name) = find_property(ctx.doc(), id, "name")
        {
            ctx.labels.page(id, name, ctx.foreign.as_ref());
        } else if kind == "Formula" || kind.starts_with("Formula ") {
            let source = insets::formula_source(ctx.doc(), id);
            let plan = crate::latex_math::plan_formula_lines(&source);
            for name in plan.lines.into_iter().flat_map(|line| line.labels) {
                ctx.labels.page(id, name, ctx.foreign.as_ref());
            }
        }
    }
    if kind == "listings" || kind.starts_with("listings ") {
        if let Some(number) = ctx.number_at(id).and_then(|n| n.counter.clone()) {
            let text = insets::float_own_captions(ctx.doc(), id)
                .iter()
                .map(|&c| insets::collect_visible_text(ctx, c))
                .collect::<Vec<_>>()
                .join(" ");
            note_listing(ctx, id, &number, &text);
        }
    } else if matches!(kind, "CommandInset include" | "CommandInset input") {
        if insets::include_is_listings(ctx.doc(), id) {
            let params = find_property(ctx.doc(), id, "lstparams").unwrap_or_default();
            let label = insets::listing_param(&params, "label");
            let number = ctx.number_at(id).and_then(|n| n.counter.clone());
            if !label.is_empty() {
                if ctx.foreign.is_none()
                    && let Some(number) = &number
                {
                    ctx.labels
                        .define(id, label, number.clone(), LabelKind::Float, None, None);
                } else {
                    ctx.labels.page(id, label, ctx.foreign.as_ref());
                }
            }
            let caption = insets::listing_param(&params, "caption");
            if !caption.is_empty()
                && let Some(number) = number
            {
                note_listing(ctx, id, &number, &caption);
            }
        } else if find_property(ctx.doc(), id, "LatexCommand")
            .is_some_and(|c| matches!(c.as_str(), "input" | "include"))
        {
            let filename = find_property(ctx.doc(), id, "filename").unwrap_or_default();
            if insets::with_child_document(id, &filename, ctx, |source, ctx| {
                index_child_lists(&source.doc, &source.body, ctx, state)
            })
            .is_none()
            {
                ctx.labels.incomplete = true;
            }
        }
    }
    false
}

fn note_listing(ctx: &mut RenderCtx<'_>, block: NodeId, number: &str, caption: &str) {
    ctx.float_list_entries.push(FloatListEntry {
        type_: "listing".into(),
        number: number.into(),
        text: caption.split_whitespace().collect::<Vec<_>>().join(" "),
        id: ctx.inset_anchor("listing", block),
        line: ctx.master_line(block),
        children: None,
    });
}

pub(super) fn build_navigate(
    floats: Vec<FloatListEntry>,
    equations: Vec<LiveNavEntry>,
    labels: Labels,
) -> LiveNavigate {
    fn to_nav(e: FloatListEntry) -> LiveNavEntry {
        LiveNavEntry {
            kind: if e.type_.is_empty() {
                "float".into()
            } else {
                e.type_
            },
            number: e.number,
            text: e.text,
            id: e.id,
            name: None,
            line: e.line,
            children: e.children.map(|ch| ch.into_iter().map(to_nav).collect()),
        }
    }
    let mut figures = Vec::new();
    let mut tables = Vec::new();
    let mut listings = Vec::new();
    let mut algorithms = Vec::new();
    for e in floats {
        match e.type_.as_str() {
            "figure" => figures.push(to_nav(e)),
            "table" => tables.push(to_nav(e)),
            "listing" => listings.push(to_nav(e)),
            "algorithm" => algorithms.push(to_nav(e)),
            _ => {}
        }
    }
    LiveNavigate {
        figures,
        tables,
        equations,
        labels: labels.into_rows(),
        listings,
        algorithms,
    }
}

fn find_named_block(ast: &Document, id: NodeId, tag: &str) -> Option<NodeId> {
    for &c in &ast.node(id).children {
        if let NodeKind::Block { tag: t, .. } = &ast.node(c).kind
            && t == tag
        {
            return Some(c);
        }
        if let Some(found) = find_named_block(ast, c, tag) {
            return Some(found);
        }
    }
    None
}

fn collect_text(ast: &Document, id: NodeId, out: &mut String) {
    match &ast.node(id).kind {
        NodeKind::Text { text } => {
            // The end of a saved preamble line also ends a TeX comment.
            out.push_str(text);
            out.push('\n');
        }
        _ => {
            for &c in &ast.node(id).children {
                collect_text(ast, c, out);
            }
        }
    }
}
