//! Plain text for the outliner, name references and caption lists.
//! LyX asks each visible inset for its outliner representation. An
//! inset can have editable children without contributing to a title.
use super::{RenderCtx, mapping, quotes};
use crate::ast::{NodeId, NodeKind};
use crate::text_utils::{
    ChangeContext, formula_source, inset_args, inset_param, is_non_output_inset, push_display,
};
use std::fmt::Write;

pub(super) fn heading(ctx: &RenderCtx<'_>, layout: NodeId, name: &str) -> String {
    let ast = ctx.doc();
    let style = ctx.numbering.styles.get(name);
    let mut short = None;
    let mut state = ChangeContext::CURRENT;
    for &node in &ast.node(layout).children {
        if let NodeKind::Property { key, .. } = &ast.node(node).kind {
            state.advance(key);
        } else if !state.deleted()
            && let Some(slot) =
                inset_args(ast, node).and_then(|kind| kind.strip_prefix("Argument "))
            && style.map_or(slot == "1", |s| {
                s.arguments.get(slot).is_some_and(|a| a.is_toc_caption)
            })
        {
            short = Some(node);
        }
    }
    if let Some(id) = short {
        let title = outline(ctx, id);
        if !title.is_empty() {
            return title;
        }
    }
    outline(ctx, layout)
}

pub(super) fn outline(ctx: &RenderCtx<'_>, node: NodeId) -> String {
    let mut text = String::new();
    Projection::Outline.write(ctx, node, &mut text);
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(super) fn visible(ctx: &RenderCtx<'_>, node: NodeId) -> String {
    let mut text = String::new();
    Projection::Content.write(ctx, node, &mut text);
    text
}

/// Subentries, sort keys and descriptions have their own text. Report
/// their position in the accepted text without flattening their contents.
pub(super) fn fields(
    ctx: &RenderCtx<'_>,
    node: NodeId,
    mut visit: impl FnMut(&mut String, &str, NodeId),
) -> String {
    let mut text = String::new();
    Projection::Fields(&mut visit).write(ctx, node, &mut text);
    text
}

enum Projection<'a> {
    Outline,
    Content,
    Fields(&'a mut dyn FnMut(&mut String, &str, NodeId)),
}

impl Projection<'_> {
    fn write(&mut self, ctx: &RenderCtx<'_>, id: NodeId, out: &mut String) {
        let doc = ctx.doc();
        let paragraph = mapping::is_paragraph(doc, id);
        let mut state = ChangeContext::CURRENT;
        let mut lang = None;
        for &child in &doc.node(id).children {
            match &doc.node(child).kind {
                kind @ NodeKind::Property { key, value } => {
                    state.advance(key);
                    if key == "lang" {
                        lang = value.as_deref();
                    } else if paragraph && !state.deleted() {
                        push_display(out, kind.syntax());
                    }
                }
                // Skip the entire subtree, even if it contains a nested
                // change_unchanged or locally inserted text.
                _ if state.deleted() => {}
                kind @ NodeKind::Text { .. } if paragraph => push_display(out, kind.syntax()),
                NodeKind::Block { tag, args, .. } if tag == "inset" => {
                    let kind = args.as_deref().unwrap_or("").trim();
                    if is_non_output_inset(doc, child, ctx.branches()) {
                        continue;
                    }
                    let name = kind.split_once(' ').map_or(kind, |(k, _)| k);
                    if let Self::Fields(visit) = self
                        && matches!(name, "Argument" | "IndexMacro")
                    {
                        visit(out, kind, child);
                        continue;
                    }
                    match name {
                        "ERT" | "Index" | "IndexMacro" | "Nomenclature" | "FormulaMacro" => {}
                        "Quotes" => out.push_str(&quotes::display(
                            ctx,
                            Some(id),
                            &kind["Quotes".len()..],
                            ctx.settings().language(lang),
                        )),
                        "space" => out.push(' '),
                        "Formula" => out.push_str(
                            &crate::latex_math::unwrap_latex_source(&formula_source(doc, child))
                                .body,
                        ),
                        "CommandInset" => command(ctx, child, kind, out),
                        _ if match self {
                            Self::Content => true,
                            Self::Outline => in_toc(ctx, kind),
                            Self::Fields(_) => !mapping::is_omitted_inset_kind(kind),
                        } =>
                        {
                            self.write(ctx, child, out)
                        }
                        _ => {}
                    }
                }
                NodeKind::Block { .. } => self.write(ctx, child, out),
                _ => {}
            }
        }
    }
}

fn in_toc(ctx: &RenderCtx<'_>, kind: &str) -> bool {
    let key;
    let name = if let Some(flex) = kind.strip_prefix("Flex ") {
        key = format!("Flex:{flex}");
        key.as_str()
    } else if kind.starts_with("script ") {
        "Script"
    } else {
        kind.split_once(' ').map_or(kind, |(name, _)| name)
    };
    ctx.numbering
        .styles
        .get(name)
        .and_then(|s| s.in_toc)
        .unwrap_or(matches!(name, "Branch" | "Script"))
}

fn command(ctx: &RenderCtx<'_>, node: NodeId, kind: &str, out: &mut String) {
    let get = |key| inset_param(ctx.doc(), node, key).unwrap_or("");
    match kind {
        "CommandInset ref" => {
            if let Some(key) = inset_param(ctx.doc(), node, "reference") {
                write!(out, "[{key}]").unwrap();
            }
        }
        "CommandInset href" => {
            let name = get("name");
            out.push_str(if name.is_empty() { get("target") } else { name });
        }
        "CommandInset citation" => out.push_str(&super::cite::label(ctx, node, true).1),
        _ => {}
    }
}
