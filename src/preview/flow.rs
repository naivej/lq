//! Flow flatten, lists, abstract, environments.

use super::styles::{Group, Label, LayoutRole};
use super::{FlowItem, RenderCtx, insets, mapping};
use crate::ast::{NodeId, NodeKind};
use crate::schema::LayoutAlignment;
use crate::text_utils::TraversalState;
use std::fmt::Write;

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

pub(super) fn inset_flow(ctx: &RenderCtx<'_>, inset: NodeId) -> Vec<FlowItem> {
    flatten_flow(ctx, &ctx.doc().node(inset).children)
}

pub(super) fn flatten_flow(ctx: &RenderCtx<'_>, nodes: &[NodeId]) -> Vec<FlowItem> {
    let mut out = Vec::new();
    flatten_into(ctx, nodes, 0, &mut out);
    out
}

fn flatten_into(ctx: &RenderCtx<'_>, nodes: &[NodeId], depth: i32, out: &mut Vec<FlowItem>) {
    let ast = ctx.doc();
    for &id in nodes {
        let NodeKind::Block { tag, args, .. } = &ast.node(id).kind else {
            continue;
        };
        if tag == "layout" {
            out.push(FlowItem {
                style: ctx.style(args.as_deref().unwrap_or("").trim()),
                depth,
                node: id,
            });
        } else if tag == "deeper" {
            // LyX caps the depth after a Standard paragraph at its own
            // level (Paragraph::getMaxDepthAfter).
            let deeper = !out
                .last()
                .is_some_and(|prev| prev.depth == depth && prev.style.name == "Standard");
            flatten_into(ctx, &ast.node(id).children, depth + i32::from(deeper), out);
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
        let layout = &item.style.role;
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
                    ("h1", "title")
                } else {
                    ("div", item.style.class.as_str())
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
                close_sections(html, &mut open_levels, *level);
                mapping::with_layout(ctx, item, |ctx, owner| {
                    let number = ctx
                        .number_at(item.node)
                        .and_then(|entry| entry.counter.as_deref())
                        .map_or_else(String::new, |value| format!("{value} "));
                    note_chapter_heading(ctx, *level, &number);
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
                        let text = super::titles::heading(ctx, item.node, &item.style.name);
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
                        paragraph_style_attr(ctx, item),
                        insets::render_layout_inline(item.node, ctx, outer_state)
                    )
                    .unwrap();
                });
                open_levels.push(*level);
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
            let super::inline::Paragraph {
                html: inner,
                deleted_only,
            } = super::inline::paragraph(item.node, ctx, outer_state);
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
            let first_of_run = i == 0
                || items[i - 1].style.name != item.style.name
                || items[i - 1].depth != item.depth;
            let label = static_layout_label(item, first_of_run, ctx);
            let deleted_class = if deleted_only { " change-deleted" } else { "" };
            let id = mapping::take_owner_id(ctx, None);
            mapping::emit_token(ctx, &id, owner);
            write!(
                html,
                "<div class=\"{}{}\"{}{}>{label}{inner}</div>",
                item.style.class,
                deleted_class,
                mapping::mapping_attrs(&id),
                paragraph_style_attr(ctx, item)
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

fn tag_has_class(tag: &str, class: &str) -> bool {
    tag.split_once(" class=\"")
        .and_then(|(_, value)| value.split_once('"'))
        .is_some_and(|(value, _)| value.split_ascii_whitespace().any(|token| token == class))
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
    tag: &'a str,
    item: &'a str,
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
        tag: &'a str,
        item_tag: &'a str,
        ctx: &mut RenderCtx<'_>,
        html: &mut String,
    ) {
        let description = item.style.name == "Description" || tag == "dl";
        if let Some(list) = self.0.last()
            && list.first.depth == item.depth
            && list.first.style.name == item.style.name
        {
            write!(html, "</{}>", list.item).unwrap();
        } else {
            self.close_from(item.depth, html);
            let depth = self.0.last().map_or(0, |parent| parent.child_enum_depth);
            let child_enum_depth = depth + usize::from(tag == "ol");
            html.push_str(&list_open_tag(tag, &item.style.name, depth));
            self.0.push(OpenList {
                first: item,
                tag: if description { "dl" } else { tag },
                item: if description { "dd" } else { item_tag },
                child_enum_depth,
            });
        }
        mapping::with_layout(ctx, item, |ctx, owner| {
            if description {
                let (label, rest) = super::inline::render_description(item.node, ctx);
                let dt = mapping::take_owner_id(ctx, None);
                mapping::emit_token(ctx, &dt, owner);
                let dd = mapping::take_owner_id(ctx, None);
                mapping::emit_token(ctx, &dd, owner);
                write!(
                    html,
                    "<dt{}>{label}</dt><dd{}{}>{rest}",
                    mapping::mapping_attrs(&dt),
                    mapping::mapping_attrs(&dd),
                    paragraph_style_attr(ctx, item)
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
                    paragraph_style_attr(ctx, item),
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
                let title = ctx.styles.bibliography_title();
                write!(
                    html,
                    r#"<div class="bibliography"><h2 class="bibliography">{}</h2>"#,
                    super::escape_live_html(title)
                )
                .unwrap();
                ("div", "div", r#" class="bibitem""#)
            }
            Self::Env { tag, item } => {
                write!(html, r#"<{tag} class="{}">"#, first.style.class).unwrap();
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
            if item.style.name != first.style.name || item.depth != first.depth {
                break;
            }
            if separate_lines && count > 0 {
                html.push('\n');
            }
            mapping::with_layout(ctx, item, |ctx, owner| {
                let id = mapping::take_owner_id(ctx, None);
                mapping::emit_token(ctx, &id, owner);
                let style = if styled {
                    paragraph_style_attr(ctx, item)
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

fn paragraph_style_attr(ctx: &RenderCtx<'_>, item: &FlowItem) -> String {
    let node = item.node;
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
    let effective = explicit.or(item.style.alignment).map(|a| {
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

fn static_layout_label(item: &FlowItem, first: bool, ctx: &mut RenderCtx<'_>) -> String {
    let node = item.node;
    let (format, counter) = match &item.style.label {
        Label::None => return String::new(),
        // Enumerated paragraphs outside lists (e.g. linguistic examples)
        // need an explicit label. Lists render their own markers.
        Label::Enumerate => {
            return ctx.number_at(node).map_or_else(String::new, |n| {
                format!(
                    r#"<span class="layout-label">{}</span> "#,
                    super::escape_live_html(n.display())
                )
            });
        }
        Label::Static { format, counter } => (format, counter),
    };
    if !first && (counter.is_none() || ctx.number_at(node).is_none()) {
        return String::new();
    }
    let mut fmt = format.clone();
    if let Some(label) = ctx.document_numbers().paragraph_label(node) {
        fmt = label.to_owned();
    } else if let Some(counter) = counter {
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
