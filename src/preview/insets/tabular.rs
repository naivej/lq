//! LyX table rows, merged cells, shared rules and paragraph owners.

use super::{collect_visible_text, is_zero_length, render_layout_inline, width_to_css};
use crate::ast::{Document, NodeId, NodeKind};
use crate::preview::flow::flatten_flow;
use crate::preview::inline::render_children;
use crate::preview::mapping::{
    self, TokenOwner, emit_token, mapping_attrs, take_owner_id, token_owner, with_layout,
};
use crate::preview::{FlowItem, RenderCtx, escape_live_html};
use crate::table::{attributes, xml_attr};
use crate::text_utils::{TraversalState, enter_traversal_state, inset_args};
use std::fmt::Write;

// Borrow the metadata from the CST. A cell owns the text of an inset by
// node ID, so XML inside that inset belongs only to the nested table.
#[derive(Default)]
struct Grid<'a> {
    width: usize,
    features: &'a str,
    columns: Vec<Column<'a>>,
    rows: Vec<Row<'a>>,
    cells: Vec<Cell<'a>>,
    double_rules: Vec<bool>,
}

#[derive(Default)]
struct Row<'a> {
    color: Option<&'a str>,
    top: Option<&'a str>,
    bottom: Option<&'a str>,
}

#[derive(Default)]
struct Column<'a> {
    style: Style<'a>,
    decimal: Option<&'a str>,
    decimal_widths: (usize, usize),
}

#[derive(Default)]
struct Style<'a> {
    color: Option<&'a str>,
    width: Option<&'a str>,
    align: Option<&'a str>,
    valign: Option<&'a str>,
}

impl<'a> Style<'a> {
    fn set(&mut self, key: &str, value: &'a str) {
        match key {
            "color" => self.color = Some(value),
            "width" => self.width = Some(value),
            "alignment" => self.align = Some(value),
            "valignment" => self.valign = Some(value),
            _ => {}
        }
    }
}

#[derive(Default, PartialEq)]
enum Span {
    #[default]
    Single,
    First,
    Covered,
}

#[derive(Default, Copy, Clone)]
struct Rule {
    on: bool,
    trim_left: bool,
    trim_right: bool,
}

#[derive(Default)]
struct Cell<'a> {
    node: Option<NodeId>,
    style: Style<'a>,
    across: Span,
    down: Span,
    top: Rule,
    bottom: Rule,
    left: bool,
    right: bool,
}

impl<'a> Cell<'a> {
    fn read(tag: &'a str, node: Option<NodeId>) -> Self {
        let mut cell = Self {
            node,
            ..Self::default()
        };
        for attr in attributes(tag) {
            let on = attr.value == "true";
            match (attr.key, attr.value) {
                ("multicolumn", "1") => cell.across = Span::First,
                ("multicolumn", "2") => cell.across = Span::Covered,
                ("multirow", "3") => cell.down = Span::First,
                ("multirow", "4") => cell.down = Span::Covered,
                ("leftline", _) => cell.left = on,
                ("rightline", _) => cell.right = on,
                ("topline", _) => cell.top.on = on,
                ("bottomline", _) => cell.bottom.on = on,
                ("toplineltrim", _) => cell.top.trim_left = on,
                ("toplinertrim", _) => cell.top.trim_right = on,
                ("bottomlineltrim", _) => cell.bottom.trim_left = on,
                ("bottomlinertrim", _) => cell.bottom.trim_right = on,
                (key, value) => cell.style.set(key, value),
            }
        }
        cell
    }
}

fn tags<'a>(
    ast: &'a Document,
    block: NodeId,
    joined: &'a mut String,
) -> impl Iterator<Item = &'a str> {
    let mut lines = ast
        .node(block)
        .children
        .iter()
        .filter_map(|&id| match &ast.node(id).kind {
            NodeKind::Text { text } => Some(text.as_str()),
            _ => None,
        });
    // LyX puts complete tags on a line. Keep compatibility with hand-wrapped
    // attributes without copying the usual (potentially very large) grid.
    if lines.clone().any(|line| {
        let line = line.trim_end();
        !line.is_empty() && !line.ends_with('>')
    }) {
        joined.extend(lines.by_ref());
    }
    lines
        .chain((!joined.is_empty()).then_some(joined.as_str()))
        .flat_map(|line| line.split_terminator('>'))
        .map(str::trim_start)
        .filter(|tag| tag.starts_with('<') && !tag.starts_with("</"))
}

pub(crate) fn tabular_is_longtable(ast: &Document, block: NodeId) -> bool {
    tags(ast, block, &mut String::new())
        .find(|t| t.starts_with("<features"))
        .and_then(|t| xml_attr(t, "islongtable"))
        == Some("true")
}

impl<'a> Grid<'a> {
    fn read(doc: &'a Document, block: NodeId, joined: &'a mut String) -> Self {
        let mut grid = Self::default();
        let mut contents = doc
            .node(block)
            .children
            .iter()
            .copied()
            .filter(|&id| inset_args(doc, id) == Some("Text"));
        for tag in tags(doc, block, joined) {
            match tag.split_ascii_whitespace().next().unwrap_or_default() {
                "<lyxtabular" | "<Tabular" => {
                    grid.width = xml_attr(tag, "columns")
                        .and_then(|v| v.parse().ok())
                        .unwrap_or_default();
                }
                "<features" => grid.features = tag,
                "<column" => {
                    let mut col = Column::default();
                    let mut point = ".";
                    for attr in attributes(tag) {
                        if attr.key == "decimal_point" && !attr.value.is_empty() {
                            point = attr.value;
                        } else {
                            col.style.set(attr.key, attr.value);
                        }
                    }
                    if col.style.align == Some("decimal") {
                        col.decimal = Some(point);
                    }
                    grid.columns.push(col);
                }
                "<row" => {
                    let mut row = Row::default();
                    for attr in attributes(tag) {
                        match attr.key {
                            "color" => row.color = Some(attr.value),
                            "topspace" => row.top = Some(attr.value),
                            "bottomspace" => row.bottom = Some(attr.value),
                            _ => {}
                        }
                    }
                    grid.rows.push(row);
                }
                "<cell" => grid.cells.push(Cell::read(tag, contents.next())),
                _ => {}
            }
        }
        // Preview tolerates incomplete saves. Bound per-column storage by
        // physical metadata even if a partial header claims more columns.
        if grid.width == 0 {
            grid.width = grid
                .cells
                .iter()
                .filter(|cell| cell.node.is_some())
                .count()
                .max(1);
        } else {
            grid.width = grid
                .width
                .min(grid.cells.len().max(grid.columns.len()).max(1));
        }
        grid.columns.resize_with(grid.width, Column::default);
        let mut previous_bottom = false;
        for row in grid.cells.chunks(grid.width) {
            // A double line requires two adjacent full-width rules.
            let complete = row.len() == grid.width;
            grid.double_rules
                .push(previous_bottom && complete && row.iter().all(|cell| cell.top.on));
            previous_bottom = complete && row.iter().all(|cell| cell.bottom.on);
        }
        grid
    }

    fn measure_decimals(&mut self, ctx: &RenderCtx<'_>) {
        for (col, spec) in self.columns.iter_mut().enumerate() {
            let Some(point) = spec.decimal else { continue };
            let (left, right) = &mut spec.decimal_widths;
            for node in self
                .cells
                .iter()
                .skip(col)
                .step_by(self.width)
                .filter_map(|cell| cell.node)
            {
                let plain = collect_visible_text(ctx, node);
                if let Some(pos) = plain.find(point) {
                    *left = (*left).max(plain[..pos].chars().count());
                    *right = (*right).max(plain[pos..].chars().count());
                }
            }
        }
    }

    fn write_columns(&self, html: &mut String) {
        if !self
            .columns
            .iter()
            .any(|c| !width_to_css(c.style.width).is_empty())
        {
            return;
        }
        html.push_str("<colgroup>");
        for col in &self.columns {
            let width = width_to_css(col.style.width);
            if width.is_empty() {
                html.push_str("<col>");
            } else {
                write!(html, r#"<col style="width: {}">"#, escape_live_html(&width)).unwrap();
            }
        }
        html.push_str("</colgroup>");
    }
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

struct TableStyle<'a> {
    long: bool,
    booktabs: bool,
    line_color: String,
    valign: &'a str,
    table_class: &'static str,
    odd_color: Option<&'a str>,
    even_color: Option<&'a str>,
    alt_start: i32,
}

impl<'a> TableStyle<'a> {
    fn read(features: &'a str) -> Self {
        let long = xml_attr(features, "islongtable") == Some("true");
        let table_class = if long {
            match xml_attr(features, "longtabularalignment") {
                Some("left") => r#" class="longtable longtable-left""#,
                Some("right") => r#" class="longtable longtable-right""#,
                _ => r#" class="longtable""#,
            }
        } else {
            ""
        };
        let color = xml_attr(features, "borderColor")
            .and_then(lyx_paint_color)
            .unwrap_or_else(|| "black".into());
        Self {
            long,
            booktabs: xml_attr(features, "booktabs") == Some("true"),
            table_class,
            line_color: escape_live_html(&color),
            valign: xml_attr(features, "tabularvalignment")
                .filter(|v| matches!(*v, "top" | "bottom"))
                .unwrap_or("middle"),
            odd_color: xml_attr(features, "oddRowsColor"),
            even_color: xml_attr(features, "evenRowsColor"),
            alt_start: xml_attr(features, "startAltRowColors")
                .and_then(|s| s.parse().ok())
                .unwrap_or_default(),
        }
    }

    fn background(
        &self,
        index: usize,
        row: Option<&Row<'_>>,
        col: &Column<'_>,
        cell: &Cell<'_>,
    ) -> Option<String> {
        let line = index + 1;
        let alternating = if (line as i32) < self.alt_start {
            None
        } else if line.is_multiple_of(2) {
            self.even_color
        } else {
            self.odd_color
        };
        [
            cell.style.color,
            row.and_then(|r| r.color),
            col.style.color,
            alternating,
        ]
        .into_iter()
        .flatten()
        .find_map(lyx_paint_color)
    }
}

// Coordinates always count physical cells, including the covered part of
// a merge. This keeps neighbors well-defined at the start and end of a row.
struct Position {
    row: usize,
    col: usize,
    across: usize,
    down: usize,
}

impl Grid<'_> {
    fn position(&self, row: usize, col: usize, cell: &Cell<'_>) -> Position {
        let index = row * self.width + col;
        let across = if cell.across == Span::First {
            1 + self.cells[index + 1..]
                .iter()
                .take(self.width - col - 1)
                .take_while(|next| next.across == Span::Covered)
                .count()
        } else {
            1
        };
        let down = if cell.down == Span::First {
            1 + self.cells[index..]
                .iter()
                .step_by(self.width)
                .skip(1)
                .take_while(|next| next.down == Span::Covered)
                .count()
        } else {
            1
        };
        Position {
            row,
            col,
            across,
            down,
        }
    }

    fn at(&self, row: usize, col: usize) -> Option<&Cell<'_>> {
        if col >= self.width {
            return None;
        }
        self.cells.get(row * self.width + col)
    }

    fn borders(&self, p: &Position, cell: &Cell<'_>, table: &TableStyle<'_>, css: &mut CellCss) {
        let Position {
            row,
            col,
            across,
            down,
        } = *p;
        let above = row.checked_sub(1).and_then(|r| self.at(r, col));
        let below = self.at(row + down, col);
        let left = col.checked_sub(1).and_then(|c| self.at(row, c));
        let right = self.at(row, col + across);
        let heavy_top = table.booktabs && row == 0;
        let heavy_bottom = table.booktabs && row + down >= self.double_rules.len();

        // When short rules meet, including from opposite sides of a row
        // boundary, there is no gap at that end (Embedded Objects 2.15).
        let trim = |mut rule: Rule, top: bool| {
            let meets = |c| {
                let Some(here) = self.at(row, c) else {
                    return false;
                };
                if top {
                    here.top.on
                        || row
                            .checked_sub(1)
                            .and_then(|r| self.at(r, c))
                            .is_some_and(|a| a.bottom.on)
                } else {
                    here.bottom.on || self.at(row + down, c).is_some_and(|a| a.top.on)
                }
            };
            rule.trim_left = rule.trim_left && (col == 0 || !meets(col - 1));
            rule.trim_right = rule.trim_right && !meets(col + across);
            rule
        };
        let full = |boundary| self.double_rules.get(boundary).copied().unwrap_or(false);
        let color = &table.line_color;
        css.edge(
            "top",
            trim(cell.top, true),
            above.is_some_and(|a| a.bottom.on),
            heavy_top,
            full(row),
            color,
        );
        css.edge(
            "bottom",
            trim(cell.bottom, false),
            below.is_some_and(|a| a.top.on),
            heavy_bottom,
            full(row + down),
            color,
        );
        // Booktabs suppresses vertical rules. A multicolumn continuation
        // carries its leader's right edge and cannot add another line.
        let vertical = |on| Rule {
            on: !table.booktabs && on,
            ..Rule::default()
        };
        css.edge(
            "left",
            vertical(cell.left),
            !table.booktabs && left.is_some_and(|a| a.right),
            false,
            left.is_some_and(|a| a.across != Span::Covered),
            color,
        );
        css.edge(
            "right",
            vertical(cell.right),
            !table.booktabs && right.is_some_and(|a| a.left),
            false,
            true,
            color,
        );
    }
}

#[derive(Default)]
struct CellCss {
    styles: Vec<String>,
    classes: Vec<&'static str>,
}

impl CellCss {
    fn edge(
        &mut self,
        side: &str,
        rule: Rule,
        neighbor: bool,
        heavy: bool,
        allow_double: bool,
        color: &str,
    ) {
        let thickness = if heavy { 2 } else { 1 };
        let css = if rule.on && (rule.trim_left || rule.trim_right) {
            self.classes.push(if side == "top" {
                "lyx-trim-top"
            } else {
                "lyx-trim-bottom"
            });
            if rule.trim_left {
                self.classes.push("lyx-trim-l");
            }
            if rule.trim_right {
                self.classes.push("lyx-trim-r");
            }
            format!("border-{side}: {thickness}px solid {color}")
        } else if rule.on && neighbor && allow_double {
            format!("border-{side}: 3px double {color}")
        } else if rule.on {
            format!("border-{side}: {thickness}px solid {color}")
        } else if neighbor {
            format!("border-{side}: none")
        } else {
            format!("border-{side}: 1px dashed #b0c4de")
        };
        self.styles.push(css);
    }

    fn write(&self, html: &mut String) {
        if !self.classes.is_empty() {
            write!(html, r#" class="{}""#, self.classes.join(" ")).unwrap();
        }
        if !self.styles.is_empty() {
            write!(html, r#" style="{}""#, self.styles.join("; ")).unwrap();
        }
    }
}

impl Grid<'_> {
    fn cell_css(
        &self,
        p: &Position,
        cell: &Cell<'_>,
        table: &TableStyle<'_>,
        has_decimal: bool,
    ) -> CellCss {
        let col = &self.columns[p.col];
        let row = self.rows.get(p.row);
        let mut css = CellCss::default();
        let styles = &mut css.styles;
        if !has_decimal {
            let align = cell.style.align.or(col.style.align);
            if let Some(a) = align.filter(|a| *a != "decimal") {
                styles.push(format!("text-align: {a}"));
            } else if col.decimal.is_some() {
                styles.push("text-align: center".into());
            }
        }
        if let Some(v) = cell.style.valign.or(col.style.valign) {
            styles.push(format!("vertical-align: {v}"));
        }
        let width = width_to_css(cell.style.width.or(col.style.width));
        if !width.is_empty() {
            let w = escape_live_html(&width);
            styles.push(format!("width: {w}"));
            styles.push(format!("max-width: {w}"));
            styles.push("overflow-wrap: anywhere".into());
        }
        if let Some(pad) = row_space_css(row.and_then(|r| r.top)) {
            styles.push(format!("padding-top: {pad}"));
        }
        if let Some(pad) = row_space_css(row.and_then(|r| r.bottom)) {
            styles.push(format!("padding-bottom: {pad}"));
        }
        if let Some(bg) = table.background(p.row, row, col, cell) {
            styles.push(format!("background-color: {}", escape_live_html(&bg)));
        }
        self.borders(p, cell, table, &mut css);
        css
    }

    fn write_cell(
        &self,
        p: Position,
        cell: &Cell<'_>,
        table: &TableStyle<'_>,
        parent_state: &TraversalState,
        ctx: &mut RenderCtx<'_>,
        html: &mut String,
    ) {
        let col = &self.columns[p.col];
        let decimal = col.decimal.zip(cell.node).and_then(|(point, node)| {
            let plain = collect_visible_text(ctx, node);
            let pos = plain.find(point)?;
            Some((plain, pos))
        });
        let css = self.cell_css(&p, cell, table, decimal.is_some());
        let nested = cell
            .node
            .map(|id| flatten_flow(ctx.doc(), &ctx.doc().node(id).children, 0))
            .unwrap_or_default();
        let owner = if let Some(node) = nested.first().map(|item| item.node).or(cell.node) {
            token_owner(ctx, node)
        } else {
            ctx.current_inset
                .clone()
                .unwrap_or_else(|| TokenOwner::fallback("inset[Tabular]"))
        };
        let id = take_owner_id(ctx, None);
        emit_token(ctx, &id, &owner);
        html.push_str("<td");
        if p.across > 1 {
            write!(html, r#" colspan="{}""#, p.across).unwrap();
        }
        if p.down > 1 {
            write!(html, r#" rowspan="{}""#, p.down).unwrap();
        }
        css.write(html);
        write!(html, "{}>", mapping_attrs(&id)).unwrap();
        if let Some(node) = cell.node {
            let inner = render_cell(node, &nested, parent_state, ctx);
            if let Some((plain, pos)) = decimal
                && let Some(at) = inner.find(&plain)
            {
                let (left_ch, right_ch) = col.decimal_widths;
                write!(html,
                    r#"{}<span class="decimal-int" style="min-width: {left_ch}ch">{}</span><span class="decimal-frac" style="min-width: {right_ch}ch">{}</span>{}"#,
                    &inner[..at],escape_live_html(&plain[..pos]),escape_live_html(&plain[pos..]), &inner[at+plain.len()..]
                ).unwrap();
            } else {
                html.push_str(&inner);
            }
        }
        html.push_str("</td>");
    }
}

pub(super) fn render_tabular(
    block: NodeId,
    parent_state: &TraversalState,
    ctx: &mut RenderCtx<'_>,
) -> String {
    // The active document may switch while rendering a nested Include.
    let source = ctx.foreign.as_ref().map(|f| f.source.clone());
    let doc = source.as_ref().map_or(ctx.ast, |s| &s.doc);
    let mut joined = String::new();
    let mut grid = Grid::read(doc, block, &mut joined);
    let style = TableStyle::read(grid.features);
    let prev_lt = ctx.longtable_number.take();
    if style.long {
        ctx.longtable_number = match ctx.number_at(block) {
            Some(number) => number.counter.clone(),
            None => Some(ctx.counters.float("table", false)),
        };
    }
    let mut html = String::new();
    if !style.long {
        // LyX pins the table to the surrounding text baseline. The inline
        // wrapper supplies that baseline, with a zero-height strut for top.
        write!(
            html,
            r#"<span class="lyx-tabular lyx-tabular-{}">"#,
            style.valign
        )
        .unwrap();
        if style.valign == "top" {
            html.push_str(r#"<span class="lyx-tabular-strut"></span>"#);
        }
    }
    write!(html, "<table{}", style.table_class).unwrap();
    if let Some(n) = ctx.longtable_number.as_deref() {
        write!(html, r#" id="float-table-{}""#, n.replace('.', "-")).unwrap();
    }
    html.push('>');
    grid.measure_decimals(ctx);
    grid.write_columns(&mut html);
    html.push_str("<tbody>");
    for (row, cells) in grid.cells.chunks(grid.width).enumerate() {
        html.push_str("<tr>");
        for (col, cell) in cells.iter().enumerate() {
            if cell.across == Span::Covered || cell.down == Span::Covered {
                continue;
            }
            let p = grid.position(row, col, cell);
            grid.write_cell(p, cell, &style, parent_state, ctx, &mut html);
        }
        html.push_str("</tr>");
    }
    html.push_str("</tbody></table>");
    if !style.long {
        html.push_str("</span>");
    }
    ctx.longtable_number = prev_lt;
    html
}

fn render_cell(
    block: NodeId,
    nested: &[FlowItem],
    parent_state: &TraversalState,
    ctx: &mut RenderCtx<'_>,
) -> String {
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
