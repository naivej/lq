//! Document index, authors, branches, bibliography (Deno `indexDocument` cluster).

use super::flow::{self, LayoutRole};
use super::insets;
use super::mapping::{self, find_property, inset_kind, xml_id};
use super::{FloatListEntry, LabelKind, LiveNavEntry, LiveNavigate, LiveOutlineEntry, RenderCtx};
use crate::ast::{Document, NodeId, NodeKind};
use crate::bib::{bibliography_filenames, for_each_citation};
use crate::latex_math::{MathMacroMap, literal_commands, parse_newcommands};
use crate::paths::{TextReadError, read_text_file};
use crate::text_utils::{
    TraversalState, advance_traversal_state, create_traversal_state, enter_traversal_state,
    inset_param, is_non_output_inset,
};
use std::collections::HashSet;
use std::path::Path;

/// Page references also reach labels without a displayed number, including
/// forward references into child documents. A raw TeX label is only a hint.
#[derive(Default)]
pub(super) struct PageTargets {
    pub extra: HashSet<String>,
    pub ert: HashSet<String>,
    pub incomplete: bool,
}

pub(crate) fn extract_math_macros(ast: &Document) -> Option<MathMacroMap> {
    let preamble = find_named_block(ast, ast.root(), "preamble")?;
    let mut text = String::new();
    collect_text(ast, preamble, &mut text);
    let map = parse_newcommands(&text);
    if map.is_empty() { None } else { Some(map) }
}

pub(crate) fn index_document(nodes: &[NodeId], ctx: &mut RenderCtx<'_>) {
    let mut current_heading = String::new();
    let mut current_heading_title = String::new();
    let mut current_float_caption = String::new();
    walk_index(
        nodes,
        ctx,
        None,
        true,
        false,
        &create_traversal_state(),
        false,
        &mut current_heading,
        &mut current_heading_title,
        &mut current_float_caption,
    );
    ctx.counters = crate::counters::CounterState::default();
    ctx.float_number_stack.clear();
    ctx.float_stack.clear();
    ctx.in_float = false;
    ctx.longtable_number = None;
}

#[allow(clippy::too_many_arguments)] // Deno indexDocument extras (headings + float + inherited)
fn walk_index(
    nodes: &[NodeId],
    ctx: &mut RenderCtx<'_>,
    float_no: Option<String>,
    at_body: bool,
    in_heading_layout: bool,
    inherited: &TraversalState,
    in_float: bool,
    current_heading: &mut String,
    current_heading_title: &mut String,
    current_float_caption: &mut String,
) {
    let mut state = enter_traversal_state(inherited);
    for &id in nodes {
        let kind_tag = match &ctx.doc().node(id).kind {
            NodeKind::Property { key, value } => {
                if key == "change_deleted" || key == "change_inserted" || key == "change_unchanged"
                {
                    advance_traversal_state(&mut state, key, value.as_deref());
                }
                continue;
            }
            NodeKind::Block { tag, args, .. } => (tag.clone(), args.clone()),
            _ => continue,
        };
        let (tag, args) = kind_tag;
        let children = ctx.doc().node(id).children.clone();
        if tag == "deeper" {
            walk_index(
                &children,
                ctx,
                float_no.clone(),
                at_body,
                in_heading_layout,
                &state,
                in_float,
                current_heading,
                current_heading_title,
                current_float_caption,
            );
            continue;
        }
        if tag == "layout" {
            let layout = args.as_deref().unwrap_or("").trim().to_string();
            match flow::role(&layout, ctx) {
                LayoutRole::Omit => {}
                LayoutRole::Heading { level, .. } => {
                    let current = ctx
                        .number_at(id)
                        .map_or_else(String::new, |number| number.display.clone());
                    *current_heading = current;
                    *current_heading_title = flow::heading_plain_text(ctx.doc(), id);
                    if at_body {
                        let text = current_heading_title.clone();
                        let sid = flow::section_id(current_heading, &text);
                        ctx.outline.push(LiveOutlineEntry {
                            line: ctx.master_line(id),
                            level,
                            number: current_heading.clone(),
                            text,
                            id: sid,
                        });
                    }
                    walk_index(
                        &children,
                        ctx,
                        float_no.clone(),
                        false,
                        true,
                        &state,
                        in_float,
                        current_heading,
                        current_heading_title,
                        current_float_caption,
                    );
                }
                _ => {
                    walk_index(
                        &children,
                        ctx,
                        float_no.clone(),
                        false,
                        false,
                        &state,
                        in_float,
                        current_heading,
                        current_heading_title,
                        current_float_caption,
                    );
                }
            }
            continue;
        }
        if tag != "inset" {
            walk_index(
                &children,
                ctx,
                float_no.clone(),
                at_body,
                in_heading_layout,
                &state,
                in_float,
                current_heading,
                current_heading_title,
                current_float_caption,
            );
            continue;
        }
        let kind = inset_kind(ctx.doc(), id);
        if is_non_output_inset(ctx.doc(), id, ctx.branches()) {
            continue;
        }
        if index_generated_inset(ctx, id, &kind, &state) {
            continue;
        }
        if let Some(variant) = crate::counters::float_kind(&kind) {
            let deleted = state.deleted_depth > 0 || state.outer_deleted_depth > 0;
            let nested = in_float;
            let taken = if deleted {
                None
            } else {
                ctx.number_at(id).and_then(|number| number.counter.clone())
            };
            let listed = !deleted
                && insets::note_float_list_entry(ctx, id, variant, taken.as_deref(), nested);
            let prev_cap = current_float_caption.clone();
            let caps = insets::float_own_captions(ctx.doc(), id);
            *current_float_caption = if let Some(ref taken) = taken {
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
            };
            let parent_num = ctx.float_number_stack.last().cloned();
            let id_num = if nested {
                match (parent_num, taken.as_deref()) {
                    (Some(p), Some(n)) => Some(format!("{p}-{n}")),
                    _ => None,
                }
            } else {
                taken.clone()
            };
            if let Some(ref id_num) = id_num {
                ctx.float_number_stack.push(id_num.clone());
            }
            walk_index(
                &children,
                ctx,
                taken.clone().or_else(|| float_no.clone()),
                false,
                false,
                &enter_traversal_state(&state),
                true,
                current_heading,
                current_heading_title,
                current_float_caption,
            );
            if id_num.is_some() {
                ctx.float_number_stack.pop();
            }
            if listed {
                insets::pop_float_list_entry(ctx);
            }
            *current_float_caption = prev_cap;
            continue;
        }
        if (kind == "Tabular" || kind.starts_with("Tabular "))
            && insets::tabular_is_longtable(ctx.doc(), id)
        {
            let deleted = state.deleted_depth > 0 || state.outer_deleted_depth > 0;
            // LyX steps once per longtable, including tracked-deleted ones.
            let taken = ctx.number_at(id).and_then(|number| number.counter.clone());
            let caps = insets::float_own_captions(ctx.doc(), id);
            let listed = !deleted
                && !caps.is_empty()
                && insets::note_float_list_entry(ctx, id, "table", taken.as_deref(), false);
            let prev_cap = current_float_caption.clone();
            if let Some(ref taken) = taken {
                *current_float_caption =
                    format!("{} {taken}", insets::float_nameref_prefix("table"));
            }
            walk_index(
                &children,
                ctx,
                taken.or_else(|| float_no.clone()),
                false,
                false,
                &enter_traversal_state(&state),
                in_float,
                current_heading,
                current_heading_title,
                current_float_caption,
            );
            if listed {
                insets::pop_float_list_entry(ctx);
            }
            *current_float_caption = prev_cap;
            continue;
        }
        if kind == "listings" || kind.starts_with("listings ") {
            let taken = ctx.number_at(id).and_then(|number| number.counter.clone());

            walk_index(
                &children,
                ctx,
                taken.or_else(|| float_no.clone()),
                false,
                false,
                &enter_traversal_state(&state),
                in_float,
                current_heading,
                current_heading_title,
                current_float_caption,
            );
            continue;
        }
        if kind.starts_with("CommandInset include") && insets::include_is_listings(ctx.doc(), id) {
            let taken = ctx.number_at(id).and_then(|number| number.counter.clone());
            walk_index(
                &children,
                ctx,
                taken.or_else(|| float_no.clone()),
                false,
                false,
                &enter_traversal_state(&state),
                in_float,
                current_heading,
                current_heading_title,
                current_float_caption,
            );
            continue;
        }
        if kind.starts_with("CommandInset label") {
            let deleted = state.deleted_depth > 0 || state.outer_deleted_depth > 0;
            if !deleted && let Some(name) = find_property(ctx.doc(), id, "name") {
                let value = float_no.clone().unwrap_or_else(|| current_heading.clone());
                ctx.labels.insert(name.clone(), value);
                let kind_hint = if float_no.is_some() {
                    LabelKind::Float
                } else if in_heading_layout {
                    LabelKind::Heading
                } else {
                    LabelKind::Other(ctx.master_line(id))
                };
                ctx.label_kinds.insert(name.clone(), kind_hint);
                let title = if !current_float_caption.is_empty() {
                    current_float_caption.trim().to_string()
                } else {
                    current_heading_title.trim().to_string()
                };
                if !title.is_empty() {
                    ctx.label_titles.insert(name, title);
                }
            }
            continue;
        }
        if kind == "FormulaMacro" || kind.starts_with("FormulaMacro") {
            continue;
        }
        if kind.starts_with("Flex Subequations") {
            if let Some(parent) = ctx.number_at(id).and_then(|number| number.counter.clone()) {
                insets::walk_subequation_labels(&children, ctx, &parent, &state);
            }
            continue;
        }
        if kind == "Formula" || kind.starts_with("Formula") {
            let src = insets::formula_source(ctx.doc(), id);
            if !src.starts_with("\\begin{") && !src.contains("\\label") {
                continue;
            }
            let plan = crate::latex_math::plan_formula_lines(&src);
            insets::formula_numbers(id, &plan, ctx, state.deleted_depth > 0);
            continue;
        }
        if kind.starts_with("CommandInset citation") {
            let key = find_property(ctx.doc(), id, "key").unwrap_or_default();
            for k in key.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                ctx.cited_keys.insert(k.to_string());
            }
        }
        if kind.starts_with("CommandInset bibtex") {
            if let Some(v) = inset_param(ctx.doc(), id, "bibfiles") {
                ctx.bibfiles = v.to_owned();
            }
            if let Some(v) = find_property(ctx.doc(), id, "btprint") {
                ctx.btprint = v;
            }
            if let Some(v) = find_property(ctx.doc(), id, "options") {
                ctx.biboptions = v;
            }
        }
        walk_index(
            &children,
            ctx,
            float_no.clone(),
            false,
            in_heading_layout,
            &enter_traversal_state(&state),
            in_float,
            current_heading,
            current_heading_title,
            current_float_caption,
        );
    }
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
                    mapping::warn_once(
                        ctx,
                        &format!("Bibliography file '{name}' exists but is not valid UTF-8."),
                    );
                    loaded = true;
                    break;
                }
                Err(_) => {}
            }
        }
        if !loaded {
            mapping::warn_once(ctx, &format!("Could not read bibliography file '{name}'."));
        }
    }
}

// Printed lists can precede their entries. Visit included files in document order
// here, before rendering, using the same child context as the reading pane.
fn index_child_lists(nodes: &[NodeId], ctx: &mut RenderCtx<'_>, inherited: &TraversalState) {
    let mut state = enter_traversal_state(inherited);
    for &id in nodes {
        match &ctx.doc().node(id).kind {
            NodeKind::Property { key, value } => {
                advance_traversal_state(&mut state, key, value.as_deref())
            }
            NodeKind::Block { tag, args, .. } => {
                if tag == "layout"
                    && matches!(
                        flow::role(args.as_deref().unwrap_or(""), ctx),
                        LayoutRole::Omit
                    )
                {
                    continue;
                }
                if tag == "inset" {
                    let kind = inset_kind(ctx.doc(), id);
                    if is_non_output_inset(ctx.doc(), id, ctx.branches())
                        || index_generated_inset(ctx, id, &kind, &state)
                    {
                        continue;
                    }
                }
                let children = ctx.doc().node(id).children.clone();
                index_child_lists(&children, ctx, &state);
            }
            _ => {}
        }
    }
}

fn index_generated_inset(
    ctx: &mut RenderCtx<'_>,
    id: NodeId,
    kind: &str,
    state: &TraversalState,
) -> bool {
    if kind == "Nomenclature" || kind.starts_with("Nomenclature ") {
        let entry = insets::collect_nomencl_entry(id, ctx);
        if !entry.symbol.is_empty() || !entry.desc.is_empty() {
            ctx.nomencl.push(entry);
        }
        return true;
    }
    if kind == "Index" || kind.starts_with("Index ") {
        let entry = insets::collect_index_entry(id, ctx);
        if !entry.terms.is_empty() || !entry.see.is_empty() {
            ctx.index.push(entry);
        }
        return true;
    }
    if state.deleted_depth > 0 || state.outer_deleted_depth > 0 {
        return kind == "ERT";
    }
    if kind == "ERT" {
        let tex = crate::prose::project_ert(ctx.doc(), id);
        for command in literal_commands(&tex.text).filter(|cmd| cmd.name == "label") {
            ctx.page_targets
                .ert
                .extend(command.keys().map(str::to_owned));
        }
        return true;
    }
    if ctx.foreign.is_some() {
        if kind == "CommandInset label"
            && let Some(name) = find_property(ctx.doc(), id, "name")
        {
            ctx.page_targets.extra.insert(name);
        } else if kind == "Formula" || kind.starts_with("Formula ") {
            let source = insets::formula_source(ctx.doc(), id);
            let plan = crate::latex_math::plan_formula_lines(&source);
            ctx.page_targets
                .extra
                .extend(plan.lines.into_iter().flat_map(|line| line.labels));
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
                    ctx.labels.insert(label.clone(), number.clone());
                    ctx.label_kinds.insert(label, LabelKind::Float);
                } else {
                    ctx.page_targets.extra.insert(label);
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
            if insets::with_child_document(id, &filename, ctx, |body, ctx| {
                index_child_lists(body, ctx, state)
            })
            .is_none()
            {
                ctx.page_targets.incomplete = true;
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

pub(crate) fn build_navigate(ctx: &RenderCtx<'_>) -> LiveNavigate {
    fn to_nav(e: &FloatListEntry) -> LiveNavEntry {
        LiveNavEntry {
            kind: float_nav_kind(&e.type_),
            number: e.number.clone(),
            text: e.text.clone(),
            id: e.id.clone(),
            name: None,
            line: e.line,
            children: e
                .children
                .as_ref()
                .map(|ch| ch.iter().map(to_nav).collect()),
        }
    }
    let mut figures = Vec::new();
    let mut tables = Vec::new();
    let mut listings = Vec::new();
    let mut algorithms = Vec::new();
    for e in &ctx.float_list_entries {
        match e.type_.as_str() {
            "figure" => figures.push(to_nav(e)),
            "table" => tables.push(to_nav(e)),
            "listing" => listings.push(to_nav(e)),
            "algorithm" => algorithms.push(to_nav(e)),
            _ => {}
        }
    }
    let mut labels: Vec<LiveNavEntry> = ctx
        .labels
        .keys()
        .filter_map(|name| {
            let LabelKind::Other(line) = ctx
                .label_kinds
                .get(name)
                .copied()
                .unwrap_or(LabelKind::Other(None))
            else {
                return None;
            };
            Some(LiveNavEntry {
                kind: "label".into(),
                number: String::new(),
                text: String::new(),
                id: xml_id(name),
                name: Some(name.clone()),
                line,
                children: None,
            })
        })
        .collect();
    labels.sort_by(|a, b| {
        a.name
            .as_deref()
            .unwrap_or("")
            .to_lowercase()
            .cmp(&b.name.as_deref().unwrap_or("").to_lowercase())
    });
    LiveNavigate {
        figures,
        tables,
        equations: ctx.nav_equations.clone(),
        labels,
        listings,
        algorithms,
    }
}

fn float_nav_kind(type_: &str) -> String {
    match type_ {
        "figure" | "table" | "listing" | "algorithm" => type_.to_string(),
        _ => {
            if type_.is_empty() {
                "float".into()
            } else {
                type_.to_string()
            }
        }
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
