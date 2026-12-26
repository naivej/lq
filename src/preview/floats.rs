//! Build navigation rows in document order. A single LyX float can
//! contain several numbered captions, e.g. two side-by-side minipages.
//! Repeated longtable captions still belong to the same counter.
use super::insets::{
    captions_are_unnumbered, collect_visible_text, float_nameref_prefix, subfloat_nameref_prefix,
};
use super::mapping::layout_slug;
use super::{FloatListEntry, RenderCtx};
use crate::ast::NodeId;
use std::rc::Rc;

pub(super) struct OpenFloat {
    rows: Vec<FloatListEntry>,
    slot: Option<usize>,
}

pub(super) struct ExtraCaption {
    pub title: Rc<str>,
    pub number: String,
}

pub(super) fn anchor(variant: &str, parent: Option<&str>, number: &str) -> String {
    let path = match parent {
        Some(p) => format!("{p}-{number}"),
        None => number.to_string(),
    };
    format!("float-{}-{}", layout_slug(variant), path.replace('.', "-"))
}

pub(super) fn open(
    ctx: &mut RenderCtx<'_>,
    block: NodeId,
    variant: &str,
    number: Option<&str>,
    nested: bool,
    captions: &[NodeId],
) -> bool {
    let Some(number) = number else { return false };
    if captions_are_unnumbered(ctx.doc(), captions) {
        return false;
    }

    let parent = if nested {
        ctx.float_number_stack.last().map(String::as_str)
    } else {
        None
    };
    let mut first = FloatListEntry {
        type_: variant.to_string(),
        number: number.to_string(),
        text: String::new(),
        id: anchor(variant, parent, number),
        line: ctx.master_line(block),
        children: None,
    };
    let table = crate::text_utils::inset_args(ctx.doc(), block) == Some("Tabular");
    let mut rest = Vec::new();
    let mut seen = false;
    for &node in captions {
        let Some(value) = ctx.number_at(node).and_then(|n| n.counter.as_deref()) else {
            continue;
        };
        let text = collect_visible_text(ctx, node)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if !seen || table {
            if !first.text.is_empty() && !text.is_empty() {
                first.text.push(' ');
            }
            first.text.push_str(&text);
            seen = true;
            continue;
        }
        let prefix = if nested {
            subfloat_nameref_prefix(variant)
        } else {
            float_nameref_prefix(variant)
        };
        rest.push(FloatListEntry {
            type_: variant.to_string(),
            number: value.to_string(),
            text,
            id: ctx.inset_anchor("caption", node),
            line: ctx.master_line(node),
            children: None,
        });
        ctx.extra_captions.insert(
            node,
            ExtraCaption {
                title: format!("{prefix} {value}").into(),
                number: value.to_string(),
            },
        );
    }
    let rows = std::iter::once(first).chain(rest).collect();
    let slot = (!nested).then_some(ctx.float_list_entries.len());
    ctx.float_stack.push(OpenFloat { rows, slot });
    true
}

pub(super) fn close(ctx: &mut RenderCtx<'_>) {
    let Some(OpenFloat { rows, slot }) = ctx.float_stack.pop() else {
        return;
    };
    if let Some(slot) = slot {
        // A listing nested in this float may already have added a root row.
        ctx.float_list_entries.splice(slot..slot, rows);
    } else if let Some(parent) = ctx.float_stack.last_mut() {
        parent.rows[0]
            .children
            .get_or_insert_with(Vec::new)
            .extend(rows);
    }
}
