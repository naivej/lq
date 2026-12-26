//! LyX table rows, merged cells, shared rules and paragraph owners.

use super::{collect_visible_text, is_zero_length, render_layout_inline, width_to_css};
use crate::ast::{Document, NodeId, NodeKind};
use crate::preview::flow::flatten_flow;
use crate::preview::inline::render_children;
use crate::preview::mapping::{
    self, TokenOwner, collect_blocks, emit_token, inset_kind, mapping_attrs, take_owner_id,
    token_owner, with_layout,
};
use crate::preview::{RenderCtx, escape_live_html};
use crate::text_utils::{TraversalState, enter_traversal_state};
use std::collections::HashMap;

fn parse_xml_attrs(raw: &str) -> HashMap<String, String> {
    let mut attrs = HashMap::new();
    let mut rest = raw;
    while let Some(eq) = rest.find("=\"") {
        let key_area = &rest[..eq];
        let key = key_area
            .rsplit(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == ':' || c == '-'))
            .next()
            .unwrap_or("")
            .to_string();
        let after = &rest[eq + 2..];
        if let Some(end) = after.find('"') {
            if !key.is_empty() {
                attrs.insert(key, after[..end].to_string());
            }
            rest = &after[end + 1..];
        } else {
            break;
        }
    }
    attrs
}

fn attr_true(attr: &HashMap<String, String>, key: &str) -> bool {
    attr.get(key).map(String::as_str) == Some("true")
}

fn cell_at(
    cell_attrs: &[HashMap<String, String>],
    used_cols: usize,
    row: usize,
    col: usize,
) -> Option<&HashMap<String, String>> {
    if used_cols == 0 || col >= used_cols {
        return None;
    }
    cell_attrs.get(row.saturating_mul(used_cols).saturating_add(col))
}

/// Adjacent column already paints this same horizontal edge (this row, or the
/// cell across the row boundary). Used so meeting short rules join.
fn col_has_h_edge(
    cell_attrs: &[HashMap<String, String>],
    used_cols: usize,
    row: usize,
    col: usize,
    at_top: bool,
    other_row: usize,
) -> bool {
    let Some(here) = cell_at(cell_attrs, used_cols, row, col) else {
        return false;
    };
    if at_top {
        if attr_true(here, "topline") {
            return true;
        }
        return row
            .checked_sub(1)
            .and_then(|r| cell_at(cell_attrs, used_cols, r, col))
            .is_some_and(|a| attr_true(a, "bottomline"));
    }
    if attr_true(here, "bottomline") {
        return true;
    }
    cell_at(cell_attrs, used_cols, other_row, col).is_some_and(|a| attr_true(a, "topline"))
}

fn lyx_paint_color(name: &str) -> Option<String> {
    let n = name.trim();
    if n.is_empty() || n.eq_ignore_ascii_case("default") || n.eq_ignore_ascii_case("none") {
        return None;
    }
    Some(mapping::css_lyx_color(n))
}

fn row_space_css(value: Option<&str>) -> Option<String> {
    let v = value.map(str::trim).filter(|s| !s.is_empty())?;
    if v.eq_ignore_ascii_case("default") {
        return Some("10px".into());
    }
    if is_zero_length(v) {
        return None;
    }
    Some(v.to_string())
}

fn tabular_xml_meta(ast: &Document, block: NodeId) -> String {
    let mut meta = String::new();
    for &c in &ast.node(block).children {
        if let NodeKind::Text { text } = &ast.node(c).kind {
            meta.push_str(text);
        }
    }
    meta
}

pub(crate) fn tabular_is_longtable(ast: &Document, block: NodeId) -> bool {
    tabular_xml_meta(ast, block).contains("islongtable=\"true\"")
}

pub(super) fn render_tabular(
    block: NodeId,
    parent_state: &TraversalState,
    ctx: &mut RenderCtx<'_>,
) -> String {
    let meta = tabular_xml_meta(ctx.doc(), block);
    let cols = attr_after(&meta, "columns=\"")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(0);
    let features = find_tags(&meta, "features")
        .into_iter()
        .next()
        .map(|raw| parse_xml_attrs(&raw))
        .unwrap_or_default();
    let col_attrs: Vec<HashMap<String, String>> = find_tags(&meta, "column")
        .into_iter()
        .map(|raw| parse_xml_attrs(&raw))
        .collect();
    let row_attrs: Vec<HashMap<String, String>> = find_tags(&meta, "row")
        .into_iter()
        .map(|raw| parse_xml_attrs(&raw))
        .collect();
    let cell_attrs: Vec<HashMap<String, String>> = find_tags(&meta, "cell")
        .into_iter()
        .map(|raw| parse_xml_attrs(&raw))
        .collect();
    let cells = collect_blocks(
        ctx.doc(),
        block,
        |ast, id| {
            matches!(&ast.node(id).kind, NodeKind::Block { tag, .. } if tag == "inset")
                && inset_kind(ast, id) == "Text"
        },
        None,
    );
    // Do not allocate unbounded per-column state for an incomplete header.
    let physical = cell_attrs.len().max(col_attrs.len()).max(1);
    let used_cols = if cols > 0 {
        cols.min(physical)
    } else {
        cells.len().max(1)
    };
    let nrows = cell_attrs.len().div_ceil(used_cols);
    let is_long = meta.contains("islongtable=\"true\"");
    let booktabs = features.get("booktabs").map(String::as_str) == Some("true");
    let line_color = features
        .get("borderColor")
        .and_then(|n| lyx_paint_color(n))
        .unwrap_or_else(|| "black".into());
    let table_valign = match features
        .get("tabularvalignment")
        .map(String::as_str)
        .unwrap_or("middle")
    {
        "top" => "top",
        "bottom" => "bottom",
        _ => "middle",
    };
    let odd_row_color = features
        .get("oddRowsColor")
        .map(String::as_str)
        .unwrap_or("");
    let even_row_color = features
        .get("evenRowsColor")
        .map(String::as_str)
        .unwrap_or("");
    let alt_start = features
        .get("startAltRowColors")
        .and_then(|s| s.parse::<i32>().ok())
        .unwrap_or(0);
    let table_class = if is_long {
        match attr_after(&meta, "longtabularalignment=\"") {
            Some("left") => r#" class="longtable longtable-left""#,
            Some("right") => r#" class="longtable longtable-right""#,
            _ => r#" class="longtable""#,
        }
    } else {
        ""
    };
    let prev_lt = ctx.longtable_number.take();
    if is_long {
        ctx.longtable_number = match ctx.number_at(block) {
            Some(number) => number.counter.clone(),
            None => Some(ctx.counters.float("table", false)),
        };
    }
    let id_attr = ctx
        .longtable_number
        .as_deref()
        .map(|n| format!(r#" id="float-table-{}""#, n.replace('.', "-")))
        .unwrap_or_default();
    let decimal_point_of = |col: usize| -> String {
        col_attrs
            .get(col)
            .and_then(|a| a.get("decimal_point"))
            .cloned()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| ".".into())
    };
    let is_decimal_col = |col: usize| -> bool {
        col_attrs
            .get(col)
            .and_then(|a| a.get("alignment"))
            .map(String::as_str)
            == Some("decimal")
    };
    let mut decimal_widths: Vec<(usize, usize)> = vec![(0, 0); used_cols];
    for (col, widths) in decimal_widths.iter_mut().enumerate() {
        if !is_decimal_col(col) {
            continue;
        }
        let point = decimal_point_of(col);
        let mut left = 0usize;
        let mut right = 0usize;
        for row in 0..nrows {
            let i = row * used_cols + col;
            let Some(id) = cells.get(i).copied() else {
                continue;
            };
            let plain = collect_visible_text(ctx, id);
            if let Some(pos) = plain.find(&point) {
                left = left.max(plain[..pos].chars().count());
                right = right.max(plain[pos..].chars().count());
            }
        }
        *widths = (left, right);
    }
    let mut colgroup = String::new();
    if col_attrs
        .iter()
        .any(|a| !width_to_css(a.get("width").map(String::as_str)).is_empty())
    {
        colgroup.push_str("<colgroup>");
        for col in 0..used_cols {
            let w = width_to_css(
                col_attrs
                    .get(col)
                    .and_then(|a| a.get("width"))
                    .map(String::as_str),
            );
            if w.is_empty() {
                colgroup.push_str("<col>");
            } else {
                colgroup.push_str(&format!(r#"<col style="width: {}">"#, escape_live_html(&w)));
            }
        }
        colgroup.push_str("</colgroup>");
    }
    let mut html = format!("<table{table_class}{id_attr}>{colgroup}<tbody>");
    // Only complete rules across the full width can make a double
    // horizontal border. Compute the two flags once per physical row.
    let rules: Vec<_> = cell_attrs
        .chunks_exact(used_cols)
        .map(|cells| {
            (
                cells.iter().all(|a| attr_true(a, "topline")),
                cells.iter().all(|a| attr_true(a, "bottomline")),
            )
        })
        .collect();
    let h_double = |upper: usize, lower: usize| {
        rules.get(upper).is_some_and(|r| r.1) && rules.get(lower).is_some_and(|r| r.0)
    };
    for (row, row_cells) in cell_attrs.chunks(used_cols).enumerate() {
        html.push_str("<tr>");
        for (c, attr) in row_cells.iter().enumerate() {
            if attr.get("multicolumn").map(String::as_str) == Some("2")
                || attr.get("multirow").map(String::as_str) == Some("4")
            {
                continue;
            }
            let i = row * used_cols + c;
            let span = if attr.get("multicolumn").map(String::as_str) == Some("1") {
                1 + row_cells[c + 1..]
                    .iter()
                    .take_while(|a| a.get("multicolumn").map(String::as_str) == Some("2"))
                    .count()
            } else {
                1
            };
            let rowspan = if attr.get("multirow").map(String::as_str) == Some("3") {
                1 + cell_attrs[i..]
                    .iter()
                    .step_by(used_cols)
                    .skip(1)
                    .take_while(|a| a.get("multirow").map(String::as_str) == Some("4"))
                    .count()
            } else {
                1
            };
            let mut styles = Vec::new();
            let mut classes = Vec::new();
            let decimal_col = is_decimal_col(c);
            let point = decimal_point_of(c);
            let cell = cells.get(i).copied();
            let plain = cell
                .map(|id| collect_visible_text(ctx, id))
                .unwrap_or_default();
            let has_decimal = decimal_col && plain.contains(&point);
            let align = if has_decimal {
                None
            } else {
                attr.get("alignment")
                    .cloned()
                    .or_else(|| col_attrs.get(c).and_then(|a| a.get("alignment").cloned()))
            };
            let valign = attr
                .get("valignment")
                .cloned()
                .or_else(|| col_attrs.get(c).and_then(|a| a.get("valignment").cloned()));
            let width = width_to_css(attr.get("width").map(String::as_str).or_else(|| {
                col_attrs
                    .get(c)
                    .and_then(|a| a.get("width"))
                    .map(String::as_str)
            }));
            if let Some(a) = align.filter(|a| a != "decimal") {
                styles.push(format!("text-align: {a}"));
            } else if decimal_col && !has_decimal {
                styles.push("text-align: center".into());
            }
            if let Some(v) = valign {
                styles.push(format!("vertical-align: {v}"));
            }
            if !width.is_empty() {
                let w = escape_live_html(&width);
                styles.push(format!("width: {w}"));
                styles.push(format!("max-width: {w}"));
                styles.push("overflow-wrap: anywhere".into());
            }
            if let Some(pad) = row_space_css(
                row_attrs
                    .get(row)
                    .and_then(|a| a.get("topspace"))
                    .map(String::as_str),
            ) {
                styles.push(format!("padding-top: {pad}"));
            }
            if let Some(pad) = row_space_css(
                row_attrs
                    .get(row)
                    .and_then(|a| a.get("bottomspace"))
                    .map(String::as_str),
            ) {
                styles.push(format!("padding-bottom: {pad}"));
            }
            let bg = resolve_cell_bg(
                attr,
                row_attrs.get(row),
                col_attrs.get(c),
                row,
                odd_row_color,
                even_row_color,
                alt_start,
            );
            if let Some(bg) = bg {
                styles.push(format!("background-color: {}", escape_live_html(&bg)));
            }
            let color = escape_live_html(&line_color);
            let below = cell_attrs.get(i + rowspan * used_cols);
            let right = if c + span < used_cols {
                cell_attrs.get(i + span)
            } else {
                None
            };
            let above = if row > 0 {
                cell_attrs.get(i.saturating_sub(used_cols))
            } else {
                None
            };
            let left = if c > 0 { cell_attrs.get(i - 1) } else { None };
            let last_row = row + rowspan >= nrows;
            let heavy_top = booktabs && row == 0 && attr_true(attr, "topline");
            let heavy_bottom = booktabs && last_row && attr_true(attr, "bottomline");
            // LyX ignores vertical lines on booktabs tables (Tabular::leftLine/rightLine).
            let vline = |has: bool| !booktabs && has;
            let top_on = attr_true(attr, "topline");
            let top_nb = above.is_some_and(|a| attr_true(a, "bottomline"));
            // Meeting short rules are one line, including when one trim is this
            // row's bottom and the next is the cell below-right's top (Table 2.15).
            let top_trim_l = attr_true(attr, "toplineltrim")
                && !(c > 0 && col_has_h_edge(&cell_attrs, used_cols, row, c - 1, true, row));
            let top_trim_r = attr_true(attr, "toplinertrim")
                && !(c + span < used_cols
                    && col_has_h_edge(&cell_attrs, used_cols, row, c + span, true, row));
            push_box_edge(
                &mut styles,
                &mut classes,
                "top",
                top_on,
                top_nb,
                heavy_top,
                top_trim_l,
                top_trim_r,
                &color,
                top_on && top_nb && row > 0 && h_double(row - 1, row),
            );
            let bot_on = attr_true(attr, "bottomline");
            let bot_nb = below.is_some_and(|a| attr_true(a, "topline"));
            let below_row = row + rowspan;
            let bot_trim_l = attr_true(attr, "bottomlineltrim")
                && !(c > 0 && col_has_h_edge(&cell_attrs, used_cols, row, c - 1, false, below_row));
            let bot_trim_r = attr_true(attr, "bottomlinertrim")
                && !(c + span < used_cols
                    && col_has_h_edge(&cell_attrs, used_cols, row, c + span, false, below_row));
            push_box_edge(
                &mut styles,
                &mut classes,
                "bottom",
                bot_on,
                bot_nb,
                heavy_bottom,
                bot_trim_l,
                bot_trim_r,
                &color,
                bot_on && bot_nb && h_double(row + rowspan - 1, row + rowspan),
            );
            let left_on = vline(attr_true(attr, "leftline"));
            let left_nb = left.is_some_and(|a| vline(attr_true(a, "rightline")));
            // A multicolumn dummy stores the span's right line. That is this
            // cell's left edge, not a second parallel line (LyX
            // Tabular::interColumnSpace uses the visible cell's rightLine).
            let left_double = left_on
                && left_nb
                && left.is_some_and(|a| a.get("multicolumn").map(String::as_str) != Some("2"));
            push_box_edge(
                &mut styles,
                &mut classes,
                "left",
                left_on,
                left_nb,
                false,
                false,
                false,
                &color,
                left_double,
            );
            let right_on = vline(attr_true(attr, "rightline"));
            let right_nb = right.is_some_and(|a| vline(attr_true(a, "leftline")));
            push_box_edge(
                &mut styles,
                &mut classes,
                "right",
                right_on,
                right_nb,
                false,
                false,
                false,
                &color,
                right_on && right_nb,
            );
            let style = if styles.is_empty() {
                String::new()
            } else {
                format!(r#" style="{}""#, styles.join("; "))
            };
            let class_attr = if classes.is_empty() {
                String::new()
            } else {
                format!(r#" class="{}""#, classes.join(" "))
            };
            let span_attr = if span > 1 {
                format!(r#" colspan="{span}""#)
            } else {
                String::new()
            };
            let row_attr = if rowspan > 1 {
                format!(r#" rowspan="{rowspan}""#)
            } else {
                String::new()
            };
            let nested = cell
                .map(|id| flatten_flow(ctx.doc(), &ctx.doc().node(id).children, 0))
                .unwrap_or_default();
            let first = nested.first();
            let owner = if let Some(first) = first {
                token_owner(ctx, first.node)
            } else if let Some(cell) = cell {
                token_owner(ctx, cell)
            } else {
                ctx.current_inset
                    .clone()
                    .unwrap_or_else(|| TokenOwner::fallback("inset[Tabular]"))
            };
            let id = take_owner_id(ctx, None);
            emit_token(ctx, &id, &owner);
            let mut inner = cell
                .map(|cell| render_cell(cell, parent_state, ctx))
                .unwrap_or_default();
            if has_decimal {
                let (left_ch, right_ch) = decimal_widths[c];
                inner = wrap_decimal_inner(&inner, &plain, &point, left_ch, right_ch);
            }
            html.push_str(&format!(
                "<td{span_attr}{row_attr}{class_attr}{style}{}>{inner}</td>",
                mapping_attrs(&id)
            ));
        }
        html.push_str("</tr>");
    }
    html.push_str("</tbody></table>");
    if !is_long {
        // LyX pins the first/last table line to the surrounding text baseline
        // (Tabular::offsetVAlignment). CSS top/middle/bottom on <table> does
        // nothing when the tables are the same height. The wrapper is the
        // inline box; CSS pins its baseline. Top needs a 0-height strut so
        // that baseline sits at the top of the table, not the bottom.
        let strut = if table_valign == "top" {
            r#"<span class="lyx-tabular-strut"></span>"#
        } else {
            ""
        };
        html =
            format!(r#"<span class="lyx-tabular lyx-tabular-{table_valign}">{strut}{html}</span>"#);
    }
    ctx.longtable_number = prev_lt;
    html
}

fn resolve_cell_bg(
    cell: &HashMap<String, String>,
    row: Option<&HashMap<String, String>>,
    col: Option<&HashMap<String, String>>,
    row_idx: usize,
    odd_row_color: &str,
    even_row_color: &str,
    alt_start: i32,
) -> Option<String> {
    if let Some(c) = cell.get("color").and_then(|n| lyx_paint_color(n)) {
        return Some(c);
    }
    if let Some(c) = row
        .and_then(|r| r.get("color"))
        .and_then(|n| lyx_paint_color(n))
    {
        return Some(c);
    }
    if let Some(c) = col
        .and_then(|r| r.get("color"))
        .and_then(|n| lyx_paint_color(n))
    {
        return Some(c);
    }
    let real = (row_idx as i32) + 1;
    if alt_start <= real {
        let name = if real % 2 == 0 {
            even_row_color
        } else {
            odd_row_color
        };
        return lyx_paint_color(name);
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn push_box_edge(
    styles: &mut Vec<String>,
    classes: &mut Vec<String>,
    side: &str,
    on: bool,
    neighbor_on: bool,
    heavy: bool,
    trim_l: bool,
    trim_r: bool,
    color: &str,
    double: bool,
) {
    if (trim_l || trim_r) && on && (side == "top" || side == "bottom") {
        // Real border so the line shares the collapsed edge; CSS covers 10px.
        let thick = if heavy { "2px" } else { "1px" };
        styles.push(format!("border-{side}: {thick} solid {color}"));
        classes.push(format!("lyx-trim-{side}"));
        if trim_l {
            classes.push("lyx-trim-l".into());
        }
        if trim_r {
            classes.push("lyx-trim-r".into());
        }
        return;
    }
    if double {
        styles.push(format!("border-{side}: 3px double {color}"));
    } else if on && heavy {
        styles.push(format!("border-{side}: 2px solid {color}"));
    } else if on {
        styles.push(format!("border-{side}: 1px solid {color}"));
    } else if neighbor_on {
        styles.push(format!("border-{side}: none"));
    } else {
        styles.push(format!("border-{side}: 1px dashed #b0c4de"));
    }
}

fn wrap_decimal_inner(
    inner: &str,
    plain: &str,
    point: &str,
    left_ch: usize,
    right_ch: usize,
) -> String {
    let Some(pos) = plain.find(point) else {
        return inner.to_string();
    };
    let Some(at) = inner.find(plain) else {
        return inner.to_string();
    };
    format!(
        r#"{}<span class="decimal-int" style="min-width: {left_ch}ch">{}</span><span class="decimal-frac" style="min-width: {right_ch}ch">{}</span>{}"#,
        &inner[..at],
        escape_live_html(&plain[..pos]),
        escape_live_html(&plain[pos..]),
        &inner[at + plain.len()..]
    )
}

fn attr_after<'a>(meta: &'a str, key: &str) -> Option<&'a str> {
    let start = meta.find(key)? + key.len();
    let rest = &meta[start..];
    rest.split('"').next()
}

fn find_tags(meta: &str, tag: &str) -> Vec<String> {
    let mut out = Vec::new();
    let open = format!("<{tag}");
    let mut rest = meta;
    while let Some(pos) = rest.find(&open) {
        let after = &rest[pos + open.len()..];
        if let Some(end) = after.find('>') {
            out.push(after[..end].to_string());
            rest = &after[end + 1..];
        } else {
            break;
        }
    }
    out
}

fn render_cell(block: NodeId, parent_state: &TraversalState, ctx: &mut RenderCtx<'_>) -> String {
    let nested = flatten_flow(ctx.doc(), &ctx.doc().node(block).children, 0);
    if nested.is_empty() {
        let mut state = enter_traversal_state(parent_state);
        return render_children(block, &mut state, ctx);
    }
    // Several layouts in one cell stack as in the LyX window, not as inline spans.
    let stack = nested.len() > 1;
    nested
        .iter()
        .map(|item| {
            with_layout(ctx, item, |ctx, owner| {
                let id = take_owner_id(ctx, None);
                emit_token(ctx, &id, owner);
                let inner = render_layout_inline(item.node, ctx, false, Some(parent_state));
                let extra = if stack {
                    r#" style="display:block""#
                } else {
                    ""
                };
                format!("<span{extra}{}>{inner}</span>", mapping_attrs(&id))
            })
        })
        .collect()
}
