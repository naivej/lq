//! Flow flatten, lists, abstract, environments.

use super::{FlowItem, RenderCtx, insets, mapping};
use crate::ast::{Document, NodeId, NodeKind};
use crate::schema::{LayoutAlignment, LayoutHtml};
use crate::text_utils::{
    TextRegion, TraversalState, advance_traversal_state, create_traversal_state,
    enter_traversal_state, is_non_output_inset, traversal_region,
};
use std::collections::HashMap;
use std::fmt::Write;

#[derive(Clone, Debug)]
pub(crate) enum LayoutRole {
    Heading { tag: String, level: i32 },
    List { tag: String, item: String },
    Group(Group),
    Title,
    Front,
    Initial,
    Omit,
    Flow,
}

#[derive(Clone, Debug)]
pub(crate) enum Group {
    Env { tag: String, item: String },
    Abstract,
    Bibliography,
}

const PAGE_CHROME: &[&str] = &[
    "Left Header",
    "Center Header",
    "Right Header",
    "Left Footer",
    "Center Footer",
    "Right Footer",
];

fn heading_table(name: &str) -> Option<(&'static str, i32)> {
    Some(match name {
        "Part" => ("h1", -1),
        "Chapter" => ("h1", 0),
        "Section" | "Section*" => ("h2", 1),
        "Subsection" | "Subsection*" => ("h3", 2),
        "Subsubsection" | "Subsubsection*" => ("h4", 3),
        "Paragraph" => ("h5", 4),
        "Subparagraph" => ("h6", 5),
        _ => return None,
    })
}

fn heading_level_from_tag(tag: &str, name: &str) -> i32 {
    match tag {
        "h1" => {
            if name == "Part" || name == "Part*" {
                -1
            } else {
                0
            }
        }
        "h2" => 1,
        "h3" => 2,
        "h4" => 3,
        "h5" => 4,
        "h6" => 5,
        _ => 1,
    }
}

fn role_from_html(name: &str, spec: Option<&LayoutHtml>) -> Option<LayoutRole> {
    if name == "Abstract" {
        return Some(LayoutRole::Group(Group::Abstract));
    }
    if name == "Title" || spec.and_then(|s| s.html_title) == Some(true) {
        return Some(LayoutRole::Title);
    }
    if PAGE_CHROME.contains(&name)
        || spec.and_then(|s| s.category.as_deref()) == Some("Header/Footer")
    {
        return Some(LayoutRole::Omit);
    }
    if spec.and_then(|s| s.category.as_deref()) == Some("FrontMatter") {
        return Some(LayoutRole::Front);
    }
    let tag = spec
        .and_then(|s| s.html_tag.as_deref())
        .map(|t| t.to_ascii_lowercase());
    if let Some(ref tag) = tag
        && matches!(tag.as_str(), "h1" | "h2" | "h3" | "h4" | "h5" | "h6")
    {
        let level = spec
            .and_then(|s| s.toc_level)
            .unwrap_or_else(|| heading_level_from_tag(tag, name));
        return Some(LayoutRole::Heading {
            tag: tag.clone(),
            level,
        });
    }
    if let Some(ref tag) = tag
        && matches!(tag.as_str(), "ul" | "ol" | "dl")
    {
        let item = spec
            .and_then(|s| s.html_item.as_deref())
            .unwrap_or(if tag == "dl" { "dd" } else { "li" })
            .to_ascii_lowercase();
        return Some(LayoutRole::List {
            tag: tag.clone(),
            item,
        });
    }
    if let Some(ref tag) = tag
        && (tag == "blockquote" || tag == "pre")
    {
        let item = spec.and_then(|s| s.html_item.clone()).unwrap_or_else(|| {
            if tag == "pre" {
                "NONE".into()
            } else {
                "div".into()
            }
        });
        return Some(LayoutRole::Group(Group::Env {
            tag: tag.clone(),
            item,
        }));
    }
    None
}

fn fallback_role(name: &str) -> LayoutRole {
    if name == "Title" {
        return LayoutRole::Title;
    }
    if name == "Abstract" {
        return LayoutRole::Group(Group::Abstract);
    }
    if PAGE_CHROME.contains(&name) {
        return LayoutRole::Omit;
    }
    if name == "Author" || name == "Date" || name == "Subtitle" {
        return LayoutRole::Front;
    }
    if let Some((tag, level)) = heading_table(name) {
        return LayoutRole::Heading {
            tag: tag.into(),
            level,
        };
    }
    match name {
        "Initial" => LayoutRole::Initial,
        "Bibliography" => LayoutRole::Group(Group::Bibliography),
        "Itemize" => LayoutRole::List {
            tag: "ul".into(),
            item: "li".into(),
        },
        "Enumerate" | "Enumerate-Resume" => LayoutRole::List {
            tag: "ol".into(),
            item: "li".into(),
        },
        "Description" => LayoutRole::List {
            tag: "dl".into(),
            item: "dd".into(),
        },
        "Quote" | "Quotation" => LayoutRole::Group(Group::Env {
            tag: "blockquote".into(),
            item: "div".into(),
        }),
        "Verse" => LayoutRole::Group(Group::Env {
            tag: "blockquote".into(),
            item: "p".into(),
        }),
        "Verbatim" | "Verbatim*" | "LyX-Code" => LayoutRole::Group(Group::Env {
            tag: "pre".into(),
            item: "NONE".into(),
        }),
        _ => LayoutRole::Flow,
    }
}

pub(crate) fn layout_html_spec<'a>(
    name: &str,
    html: Option<&'a HashMap<String, LayoutHtml>>,
) -> Option<&'a LayoutHtml> {
    let html = html?;
    html.get(name)
        .or_else(|| html.get(&name.replace(' ', "_")))
        .or_else(|| html.get(&name.replace('_', " ")))
}

pub(crate) fn role(name: &str, ctx: &RenderCtx<'_>) -> LayoutRole {
    role_from_html(name, layout_html_spec(name, ctx.layout_html.as_ref()))
        .unwrap_or_else(|| fallback_role(name))
}

pub(crate) fn section_id(number: &str, text: &str) -> String {
    let n = number.trim();
    if !n.is_empty() {
        return format!("sec-{}", n.replace('.', "-"));
    }
    let mut slug = String::new();
    let mut pending_dash = false;
    for c in text.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            if pending_dash && !slug.is_empty() {
                slug.push('-');
            }
            slug.push(c);
            pending_dash = false;
        } else {
            pending_dash = true;
        }
    }
    let slug: String = slug.chars().take(40).collect();
    format!("sec-{}", if slug.is_empty() { "x" } else { &slug })
}

pub(crate) fn heading_plain_text(ctx: &RenderCtx<'_>, layout: NodeId, name: &str) -> String {
    let ast = ctx.doc();
    let style = ctx.numbering.styles.get(name);
    let mut short = None;
    let mut state = create_traversal_state();
    for &node in &ast.node(layout).children {
        if let NodeKind::Property { key, value } = &ast.node(node).kind {
            advance_traversal_state(&mut state, key, value.as_deref());
        } else if let Some(slot) =
            crate::text_utils::inset_args(ast, node).and_then(|kind| kind.strip_prefix("Argument "))
            && traversal_region(&state) != TextRegion::Deleted
            && style.map_or(slot == "1", |s| {
                s.arguments.get(slot).is_some_and(|a| a.is_toc_caption)
            })
        {
            short = Some(node);
        }
    }
    let mut out = String::new();
    if let Some(id) = short {
        walk_heading_text(ast, id, &mut out);
    }
    if out.trim().is_empty() {
        walk_heading_text(ast, layout, &mut out);
    }
    collapse_ws(&out)
}

fn walk_heading_text(ast: &Document, id: NodeId, out: &mut String) {
    for &c in &ast.node(id).children {
        match &ast.node(c).kind {
            NodeKind::Text { text } => {
                if mapping::is_paragraph(ast, id) {
                    out.push_str(&mapping::expand_special_in_text(text));
                }
            }
            NodeKind::Property { key, value } if key == "SpecialChar" => {
                out.push_str(mapping::special_char(value.as_deref().unwrap_or("")));
            }
            NodeKind::Block { tag, args, .. } => {
                if tag == "inset" {
                    let kind = args.as_deref().unwrap_or("").trim();
                    // InsetRef::forOutliner uses the plain-text key even
                    // when the reference has a formatted display value.
                    if kind == "CommandInset ref" {
                        if let Some(key) = mapping::find_property(ast, c, "reference") {
                            write!(out, "[{key}]").unwrap();
                        }
                        continue;
                    }
                    if kind == "space" || kind.starts_with("space ") {
                        out.push(' ');
                        continue;
                    }
                    if mapping::is_omitted_inset_kind(kind) {
                        continue;
                    }
                }
                walk_heading_text(ast, c, out);
            }
            _ => {}
        }
    }
}

fn collapse_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(crate) fn note_chapter_heading(ctx: &mut RenderCtx<'_>, level: i32, number: &str) {
    if level != 0 {
        return;
    }
    let label = number.trim();
    if label.is_empty() {
        return;
    }
    ctx.counters.enter_chapter(label);
}

pub(crate) fn flatten_flow(ast: &Document, nodes: &[NodeId], depth: i32) -> Vec<FlowItem> {
    let mut out = Vec::new();
    flatten_into(ast, nodes, depth, &mut out);
    out
}

fn flatten_into(ast: &Document, nodes: &[NodeId], depth: i32, out: &mut Vec<FlowItem>) {
    for &id in nodes {
        let NodeKind::Block { tag, args, .. } = &ast.node(id).kind else {
            continue;
        };
        if tag == "layout" {
            out.push(FlowItem {
                layout: args.as_deref().unwrap_or("").trim().to_string(),
                depth,
                node: id,
            });
        } else if tag == "deeper" {
            // LyX caps the depth after a Standard paragraph at its own
            // level (Paragraph::getMaxDepthAfter).
            let deeper = !out
                .last()
                .is_some_and(|prev| prev.depth == depth && prev.layout == "Standard");
            flatten_into(ast, &ast.node(id).children, depth + i32::from(deeper), out);
        }
    }
}

pub(crate) fn render_flow_items(
    items: &[FlowItem],
    ctx: &mut RenderCtx<'_>,
    outer_state: Option<&TraversalState>,
) -> String {
    let mut html = String::new();
    write_flow(items, ctx, outer_state, &mut html);
    html
}

pub(super) fn write_flow(
    items: &[FlowItem],
    ctx: &mut RenderCtx<'_>,
    outer_state: Option<&TraversalState>,
    html: &mut String,
) {
    let mut i = 0;
    let mut lists = OpenLists::default();
    let mut open_levels: Vec<i32> = Vec::new();
    let mut appendix_open = false;

    let close_sections = |html: &mut String, open_levels: &mut Vec<i32>, level: i32| {
        while open_levels.last().is_some_and(|&l| l >= level) {
            html.push_str("</section>");
            open_levels.pop();
        }
    };

    while i < items.len() {
        let item = &items[i];
        lists.close_from(item.depth + 1, html);
        if crate::counters::starts_appendix(ctx.doc(), item.node) && !appendix_open {
            lists.close_from(0, html);
            close_sections(html, &mut open_levels, -999);
            html.push_str(
                r#"<div class="appendix-frame"><span class="appendix-label">Appendix</span>"#,
            );
            appendix_open = true;
        }
        let layout = role(&item.layout, ctx);
        if !matches!(layout, LayoutRole::List { .. } | LayoutRole::Flow) {
            lists.close_from(0, html);
        }
        match layout {
            LayoutRole::Omit => {
                i += 1;
                continue;
            }
            LayoutRole::Title | LayoutRole::Front => {
                let (tag, class) = if matches!(layout, LayoutRole::Title) {
                    ("h1", "title".to_owned())
                } else {
                    ("div", mapping::layout_slug(&item.layout))
                };
                mapping::with_layout(ctx, item, |ctx, owner| {
                    let id = mapping::take_owner_id(ctx, None);
                    mapping::emit_token(ctx, &id, owner);
                    write!(
                        html,
                        r#"<{tag} class="{class}"{}>{}</{tag}>"#,
                        mapping::mapping_attrs(&id),
                        insets::render_layout_inline(item.node, ctx, outer_state)
                    )
                    .unwrap();
                });
                i += 1;
                continue;
            }
            LayoutRole::Initial => {
                mapping::with_layout(ctx, item, |ctx, owner| {
                    let id = mapping::take_owner_id(ctx, None);
                    mapping::emit_token(ctx, &id, owner);
                    html.push_str(&insets::render_initial(
                        item.node,
                        ctx,
                        &mapping::mapping_attrs(&id),
                    ));
                });
                i += 1;
                continue;
            }
            LayoutRole::Group(group) => {
                i += group.write(&items[i..], ctx, html);
                continue;
            }
            LayoutRole::Heading { tag, level } => {
                close_sections(html, &mut open_levels, level);
                mapping::with_layout(ctx, item, |ctx, owner| {
                    let number = ctx
                        .number_at(item.node)
                        .and_then(|entry| entry.counter.as_deref())
                        .map_or_else(String::new, |value| format!("{value} "));
                    note_chapter_heading(ctx, level, &number);
                    // The raw heading slug may have been claimed by another
                    // heading, including one from an input file. Publish the
                    // actual rendered ID in the corresponding master row.
                    let id = if ctx.foreign.is_none()
                        && let Some(row) = ctx.heading_rows.remove(&item.node)
                    {
                        let preferred = std::mem::take(&mut ctx.outline[row].id);
                        let id = mapping::take_owner_id(ctx, Some(&preferred));
                        ctx.outline[row].id.clone_from(&id);
                        id
                    } else {
                        let text = heading_plain_text(ctx, item.node, &item.layout);
                        mapping::take_owner_id(ctx, Some(&section_id(&number, &text)))
                    };
                    mapping::emit_token(ctx, &id, owner);
                    let num_html = if number.is_empty() {
                        String::new()
                    } else {
                        format!(
                            "<span class=\"heading-number\">{}</span>",
                            super::escape_live_html(&number)
                        )
                    };
                    write!(
                        html,
                        "<section><{tag}{}{}>{num_html}{}</{tag}>",
                        mapping::mapping_attrs(&id),
                        paragraph_style_attr(ctx, item.node, &item.layout),
                        insets::render_layout_inline(item.node, ctx, outer_state)
                    )
                    .unwrap();
                });
                open_levels.push(level);
                i += 1;
                continue;
            }
            LayoutRole::List {
                tag,
                item: item_tag,
            } => {
                lists.write_item(item, tag, item_tag, ctx, html);
                i += 1;
                continue;
            }
            LayoutRole::Flow => {}
        }
        mapping::with_layout(ctx, item, |ctx, owner| {
            let inner = insets::render_layout_inline(item.node, ctx, outer_state);
            let trimmed = inner.trim();
            if trimmed.is_empty() || (lists.is_open() && is_break_chrome_only(trimmed)) {
                // A separator ends this level but leaves outer items open.
                lists.close_from(item.depth, html);
                return;
            }
            lists.close_from(0, html);
            if is_bare_figure(trimmed) {
                html.push_str(&inner);
                return;
            }
            let first_of_run =
                i == 0 || items[i - 1].layout != item.layout || items[i - 1].depth != item.depth;
            let label = static_layout_label(item.node, &item.layout, first_of_run, ctx);
            let deleted_only = rendered_tags(&inner)
                .any(|tag| tag_has_class(tag, "change-deleted"))
                && !layout_content_kinds(ctx.doc(), item.node, ctx.branches()).non_deleted;
            let deleted_class = if deleted_only { " change-deleted" } else { "" };
            let id = mapping::take_owner_id(ctx, None);
            mapping::emit_token(ctx, &id, owner);
            write!(
                html,
                "<div class=\"{}{}\"{}{}>{label}{inner}</div>",
                mapping::layout_slug(&item.layout),
                deleted_class,
                mapping::mapping_attrs(&id),
                paragraph_style_attr(ctx, item.node, &item.layout)
            )
            .unwrap();
        });
        i += 1;
    }
    lists.close_from(0, html);
    close_sections(html, &mut open_levels, -999);
    if appendix_open {
        html.push_str("</div>");
    }
}

fn is_bare_figure(trimmed: &str) -> bool {
    (trimmed.starts_with("<figure") && trimmed.ends_with("</figure>"))
        || (trimmed.starts_with("<details")
            && trimmed.contains(" wrap")
            && trimmed.ends_with("</details>"))
}

const ENUM_CLASS: [&str; 4] = ["enumi", "enumii", "enumiii", "enumiv"];

fn is_break_chrome_only(html: &str) -> bool {
    let classes = ["lyx-pagebreak", "lyx-separator", "lyx-vspace"];
    let mut rest = html.trim();
    while rest.starts_with("<div ") {
        let Some((tag, body)) = rest.split_once('>') else {
            return false;
        };
        if !classes.iter().any(|class| tag_has_class(tag, class)) {
            return false;
        }
        let Some((_, tail)) = body.split_once("</div>") else {
            return false;
        };
        rest = tail.trim_start();
        if rest.is_empty() {
            return true;
        }
    }
    false
}

fn rendered_tags(html: &str) -> impl Iterator<Item = &str> {
    html.split('<')
        .skip(1)
        .filter_map(|part| part.split_once('>').map(|(tag, _)| tag))
}

fn tag_has_class(tag: &str, class: &str) -> bool {
    tag.split_once(" class=\"")
        .and_then(|(_, value)| value.split_once('"'))
        .is_some_and(|(value, _)| value.split_ascii_whitespace().any(|token| token == class))
}

struct ContentKinds {
    non_deleted: bool,
    deleted: bool,
}

fn layout_content_kinds(
    ast: &Document,
    block: NodeId,
    branches: &HashMap<String, bool>,
) -> ContentKinds {
    let mut kinds = ContentKinds {
        non_deleted: false,
        deleted: false,
    };
    walk_content_kinds(
        ast,
        block,
        &mut create_traversal_state(),
        &mut kinds,
        branches,
    );
    kinds
}

fn walk_content_kinds(
    ast: &Document,
    id: NodeId,
    state: &mut TraversalState,
    kinds: &mut ContentKinds,
    branches: &HashMap<String, bool>,
) {
    if kinds.non_deleted && kinds.deleted {
        return;
    }
    for &c in &ast.node(id).children {
        if kinds.non_deleted && kinds.deleted {
            return;
        }
        match &ast.node(c).kind {
            NodeKind::Property { key, value } => {
                if key == "SpecialChar" || key == "backslash" {
                    if traversal_region(state) == TextRegion::Deleted {
                        kinds.deleted = true;
                    } else {
                        kinds.non_deleted = true;
                    }
                    continue;
                }
                advance_traversal_state(state, key, value.as_deref());
            }
            NodeKind::Text { text } => {
                if !mapping::is_paragraph(ast, id) || text.trim().is_empty() {
                    continue;
                }
                if traversal_region(state) == TextRegion::Deleted {
                    kinds.deleted = true;
                } else {
                    kinds.non_deleted = true;
                }
            }
            NodeKind::Block { tag, args, .. } => {
                if tag == "inset" {
                    let kind = args.as_deref().unwrap_or("").trim();
                    if kind == "ERT"
                        || is_non_output_inset(ast, c, branches)
                        || mapping::is_omitted_inset_kind(kind)
                    {
                        continue;
                    }
                }
                let mut child = enter_traversal_state(state);
                walk_content_kinds(ast, c, &mut child, kinds, branches);
            }
            _ => {}
        }
    }
}

fn list_open_tag(tag: &str, layout: &str, enum_depth: usize) -> String {
    if layout == "Description" || tag == "dl" {
        return r#"<dl class="description">"#.into();
    }
    if tag == "ol" {
        let cls = ENUM_CLASS[enum_depth.min(ENUM_CLASS.len() - 1)];
        return format!(r#"<ol class="{cls}">"#);
    }
    format!("<{tag}>")
}

// Keep each list's last item open until we see its next sibling or a
// shallower paragraph. In particular, deciding whether a paragraph is
// empty never needs a speculative render of its insets and their lists.
#[derive(Default)]
struct OpenLists<'a>(Vec<OpenList<'a>>);

struct OpenList<'a> {
    first: &'a FlowItem,
    tag: String,
    item: String,
    child_enum_depth: usize,
}

impl<'a> OpenLists<'a> {
    fn is_open(&self) -> bool {
        !self.0.is_empty()
    }

    fn close_from(&mut self, depth: i32, html: &mut String) {
        while self.0.last().is_some_and(|list| list.first.depth >= depth) {
            let list = self.0.pop().unwrap();
            write!(html, "</{}></{}>", list.item, list.tag).unwrap();
        }
    }

    fn write_item(
        &mut self,
        item: &'a FlowItem,
        tag: String,
        item_tag: String,
        ctx: &mut RenderCtx<'_>,
        html: &mut String,
    ) {
        let description = item.layout == "Description" || tag == "dl";
        if let Some(list) = self.0.last()
            && list.first.depth == item.depth
            && list.first.layout == item.layout
        {
            write!(html, "</{}>", list.item).unwrap();
        } else {
            self.close_from(item.depth, html);
            let depth = self.0.last().map_or(0, |parent| parent.child_enum_depth);
            let child_enum_depth = depth + usize::from(tag == "ol");
            html.push_str(&list_open_tag(&tag, &item.layout, depth));
            self.0.push(OpenList {
                first: item,
                tag: if description { "dl".into() } else { tag },
                item: if description { "dd".into() } else { item_tag },
                child_enum_depth,
            });
        }
        mapping::with_layout(ctx, item, |ctx, owner| {
            if description {
                let (label, rest) = split_description(item.node, ctx);
                let dt = mapping::take_owner_id(ctx, None);
                mapping::emit_token(ctx, &dt, owner);
                let dd = mapping::take_owner_id(ctx, None);
                mapping::emit_token(ctx, &dd, owner);
                write!(
                    html,
                    "<dt{}>{label}</dt><dd{}{}>{rest}",
                    mapping::mapping_attrs(&dt),
                    mapping::mapping_attrs(&dd),
                    paragraph_style_attr(ctx, item.node, &item.layout)
                )
                .unwrap();
            } else {
                let id = mapping::take_owner_id(ctx, None);
                mapping::emit_token(ctx, &id, owner);
                write!(
                    html,
                    "<{}{}{}>{}",
                    self.0.last().unwrap().item,
                    mapping::mapping_attrs(&id),
                    paragraph_style_attr(ctx, item.node, &item.layout),
                    insets::render_layout_inline(item.node, ctx, None)
                )
                .unwrap();
            }
        });
    }
}

// Consecutive paragraphs in an environment share one container. Each
// paragraph still gets its own mapping and any inline changes it carries.
impl Group {
    fn write(&self, items: &[FlowItem], ctx: &mut RenderCtx<'_>, html: &mut String) -> usize {
        let first = &items[0];
        let (tag, item_tag, attrs) = match self {
            Self::Abstract => {
                html.push_str(
                    r#"<div class="abstract"><span class="abstract_label">Abstract</span>"#,
                );
                ("div", "div", r#" class="abstract_item""#)
            }
            Self::Bibliography => {
                let title = ctx
                    .layout_html
                    .as_ref()
                    .and_then(|h| h.get("Bibliography"))
                    .and_then(|s| s.label_string.as_deref())
                    .unwrap_or("References");
                write!(
                    html,
                    r#"<div class="bibliography"><h2 class="bibliography">{}</h2>"#,
                    super::escape_live_html(title)
                )
                .unwrap();
                ("div", "div", r#" class="bibitem""#)
            }
            Self::Env { tag, item } => {
                write!(
                    html,
                    r#"<{tag} class="{}">"#,
                    mapping::layout_slug(&first.layout)
                )
                .unwrap();
                (
                    tag.as_str(),
                    if item == "NONE" {
                        "span"
                    } else {
                        item.as_str()
                    },
                    "",
                )
            }
        };
        let separate_lines = matches!(self, Self::Env { item, .. } if item == "NONE");

        let styled = matches!(self, Self::Env { .. }) && !separate_lines;
        let mut count = 0;
        for item in items {
            if item.layout != first.layout || item.depth != first.depth {
                break;
            }
            if separate_lines && count > 0 {
                html.push('\n');
            }
            mapping::with_layout(ctx, item, |ctx, owner| {
                let id = mapping::take_owner_id(ctx, None);
                mapping::emit_token(ctx, &id, owner);
                let style = if styled {
                    paragraph_style_attr(ctx, item.node, &item.layout)
                } else {
                    String::new()
                };
                write!(
                    html,
                    "<{item_tag}{attrs}{}{style}>{}</{item_tag}>",
                    mapping::mapping_attrs(&id),
                    insets::render_layout_inline(item.node, ctx, None)
                )
                .unwrap();
            });
            count += 1;
        }
        write!(html, "</{tag}>").unwrap();
        count
    }
}

fn split_description(layout: NodeId, ctx: &mut RenderCtx<'_>) -> (String, String) {
    if crate::tracked_changes::has_direct_tracked_changes(
        ctx.doc(),
        &ctx.doc().node(layout).children,
    ) {
        return super::inline::render_tracked_description(layout, ctx);
    }
    let mut label = String::new();
    let mut rest = String::new();
    let mut in_rest = false;
    let mut state = create_traversal_state();
    split_description_walk(layout, ctx, &mut state, &mut label, &mut rest, &mut in_rest);
    (label.trim().to_string(), rest.trim().to_string())
}

fn split_description_walk(
    id: NodeId,
    ctx: &mut RenderCtx<'_>,
    state: &mut TraversalState,
    label: &mut String,
    rest: &mut String,
    in_rest: &mut bool,
) {
    let children = ctx.doc().node(id).children.clone();
    for &c in &children {
        match &ctx.doc().node(c).kind.clone() {
            NodeKind::Property { key, value } => {
                if *in_rest && key == "SpecialChar" {
                    if traversal_region(state) != TextRegion::Deleted {
                        rest.push_str(&super::escape_live_html(mapping::special_char(
                            value.as_deref().unwrap_or(""),
                        )));
                    }
                    continue;
                }
                if *in_rest && key == "backslash" {
                    if traversal_region(state) != TextRegion::Deleted {
                        rest.push('\\');
                    }
                    continue;
                }
                advance_traversal_state(state, key, value.as_deref());
            }
            NodeKind::Text { text } => {
                if traversal_region(state) == TextRegion::Deleted {
                    continue;
                }
                if *in_rest {
                    rest.push_str(&super::escape_live_html(&mapping::expand_special_in_text(
                        text,
                    )));
                    continue;
                }
                let cut = text.find([' ', '\t']);
                if let Some(cut) = cut {
                    label.push_str(&super::escape_live_html(&text[..cut]));
                    let tail = &text[cut + 1..];
                    if !tail.is_empty() {
                        rest.push_str(&super::escape_live_html(&mapping::expand_special_in_text(
                            tail,
                        )));
                    }
                    *in_rest = true;
                } else {
                    label.push_str(&super::escape_live_html(text));
                }
            }
            NodeKind::Block { tag, args, .. } => {
                let tag = tag.clone();
                let args = args.clone();
                if *in_rest {
                    if traversal_region(state) == TextRegion::Deleted {
                        continue;
                    }
                    rest.push_str(&insets::render_inset(c, state, ctx));
                    continue;
                }
                if traversal_region(state) == TextRegion::Deleted {
                    continue;
                }
                let kind = if tag == "inset" {
                    args.as_deref().unwrap_or("").trim().to_string()
                } else {
                    String::new()
                };
                if tag == "inset"
                    && (mapping::is_omitted_inset_kind(&kind)
                        || is_non_output_inset(ctx.doc(), c, ctx.branches()))
                {
                    if kind == "Index"
                        || kind.starts_with("Index ")
                        || kind == "Nomenclature"
                        || kind.starts_with("Nomenclature ")
                    {
                        label.push_str(&insets::render_inset(c, state, ctx));
                    }
                    continue;
                }
                if tag == "inset" {
                    label.push_str(&insets::render_inset(c, state, ctx));
                    continue;
                }
                let mut child = enter_traversal_state(state);
                split_description_walk(c, ctx, &mut child, label, rest, in_rest);
            }
            _ => {}
        }
    }
}

fn paragraph_style_attr(ctx: &RenderCtx<'_>, node: NodeId, layout: &str) -> String {
    let ast = ctx.doc();
    let mut align = None;
    let mut noindent = false;
    let mut leftindent = None;
    let mut spacing = None;
    for &c in &ast.node(node).children {
        let NodeKind::Property { key, value: v } = &ast.node(c).kind else {
            continue;
        };
        match key.as_str() {
            "align" => {
                if let Some(v) = v {
                    align = Some(v.to_ascii_lowercase());
                }
            }
            "noindent" => noindent = true,
            "indent" => noindent = false,
            "leftindent" => leftindent = v.clone(),
            "paragraph_spacing" => spacing = v.clone(),
            _ => {}
        }
    }
    let mut styles = Vec::new();
    let rtl = mapping::paragraph_is_rtl(ctx, node);
    let explicit = align
        .as_deref()
        .and_then(LayoutAlignment::parse)
        .filter(|a| *a != LayoutAlignment::Layout);
    let default = ctx
        .layout_alignments
        .get(layout)
        .copied()
        // The existing article fallback can have no installed class metadata.
        .or_else(|| (layout == "Standard").then_some(LayoutAlignment::Block));
    let effective = explicit.or(default).map(|a| {
        if explicit.is_none() && rtl {
            match a {
                LayoutAlignment::Left => LayoutAlignment::Right,
                LayoutAlignment::Right => LayoutAlignment::Left,
                other => other,
            }
        } else {
            a
        }
    });
    let css_alignment = match effective {
        Some(LayoutAlignment::Block) if ctx.justify => Some("justify"),
        Some(LayoutAlignment::Block) if rtl => Some("right"),
        Some(LayoutAlignment::Block | LayoutAlignment::Left) => Some("left"),
        Some(LayoutAlignment::Right) => Some("right"),
        Some(LayoutAlignment::Center) => Some("center"),
        _ => None,
    };
    if let Some(value) = css_alignment {
        styles.push(format!("text-align: {value}"));
    }
    if rtl {
        styles.push("direction: rtl".into());
    }
    let center_or_right = matches!(
        effective,
        Some(LayoutAlignment::Center | LayoutAlignment::Right)
    );
    if noindent || (ctx.par_indent && center_or_right) {
        styles.push("text-indent: 0".into());
    }
    if let Some(len) = leftindent
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        styles.push(format!("padding-left: {len}"));
    }
    if let Some(line_height) = spacing_line_height(spacing.as_deref()) {
        styles.push(format!("line-height: {line_height}"));
    }
    if styles.is_empty() {
        String::new()
    } else {
        format!(r#" style="{}""#, styles.join("; "))
    }
}

fn spacing_line_height(value: Option<&str>) -> Option<String> {
    let raw = value?.trim();
    let mut parts = raw.split_whitespace();
    let kind = parts.next()?.to_ascii_lowercase();
    match kind.as_str() {
        "single" => Some("1".into()),
        "onehalf" => Some("1.5".into()),
        "double" => Some("2".into()),
        "other" => {
            let n = parts.next()?.trim();
            if n.is_empty() {
                None
            } else {
                Some(n.to_string())
            }
        }
        _ => None,
    }
}

fn static_layout_label(node: NodeId, name: &str, first: bool, ctx: &mut RenderCtx<'_>) -> String {
    let Some(spec) = layout_html_spec(name, ctx.layout_html.as_ref()) else {
        return String::new();
    };
    // Enumerated layouts with no list tag (e.g. linguistic examples)
    // need an explicit item label. Ordinary lists render their own marker.
    if spec
        .label_type
        .as_deref()
        .is_some_and(|t| t.eq_ignore_ascii_case("enumerate"))
    {
        return ctx.number_at(node).map_or_else(String::new, |n| {
            format!(
                r#"<span class="layout-label">{}</span> "#,
                super::escape_live_html(n.display())
            )
        });
    }
    if spec
        .label_type
        .as_deref()
        .map(|t| t.eq_ignore_ascii_case("static"))
        != Some(true)
    {
        return String::new();
    }
    if !first && (spec.label_counter.is_none() || ctx.number_at(node).is_none()) {
        return String::new();
    }
    let mut fmt = spec.label_string.clone().unwrap_or_default();
    if fmt == name {
        return String::new();
    }
    if let Some(label) = ctx.document_numbers().paragraph_label(node) {
        fmt = label.to_owned();
    } else if let Some(counter) = spec.label_counter.as_deref() {
        let number = match ctx.number_at(node) {
            Some(n) => n.counter.as_deref().unwrap_or("??").to_owned(),
            None => ctx.counters.local_label(counter).to_string(),
        };
        fmt = if fmt.is_empty() {
            number
        } else {
            replace_the_counters(&fmt, &number)
        };
    }
    fmt = replace_the_counters(&fmt, "");
    let fmt = collapse_ws(&fmt);
    if fmt.is_empty() {
        return String::new();
    }
    format!(
        r#"<span class="layout-label">{}</span> "#,
        super::escape_live_html(&fmt)
    )
}

fn replace_the_counters(fmt: &str, with: &str) -> String {
    let mut out = String::new();
    let mut rest = fmt;
    while let Some(pos) = rest.find("\\the") {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + 4..];
        let n = after
            .find(|c: char| !c.is_ascii_alphabetic())
            .unwrap_or(after.len());
        out.push_str(with);
        rest = &after[n..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod class_tests {
    use super::{is_break_chrome_only, tag_has_class};

    #[test]
    fn class_matching_uses_whole_tokens() {
        let tag = r#"div id="mark" class="body change-deleted change-author-1""#;
        assert!(tag_has_class(tag, "change-deleted"));
        assert!(!tag_has_class(tag, "change"));
        assert!(!tag_has_class(
            r#"div data-class="change-deleted""#,
            "change-deleted"
        ));
    }

    #[test]
    fn break_chrome_checks_all_classes_and_keeps_content() {
        let breaks = r#"<div class="break lyx-pagebreak"></div> <div class="lyx-vspace"></div>"#;
        assert!(is_break_chrome_only(breaks));
        assert!(!is_break_chrome_only(
            r#"<div class="lyx-vspace-label">Text</div>"#
        ));
        assert!(!is_break_chrome_only(&format!("{breaks}<p>Text</p>")));
    }
}
