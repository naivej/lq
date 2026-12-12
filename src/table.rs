//! Native LyX grids and structured cell edits.

mod cell;
mod cell_edit;

use self::cell::{Cell, CellSource};
use self::cell_edit::{CellEdit, Tracking};
use crate::address::{QueryIndex, node_selector};
use crate::ast::{Document, NodeId, NodeKind, alloc_block, alloc_text};
use crate::text_utils::{advance_change_depths, inset_args};
use crate::tracked_changes::{is_change_closer, is_change_opener};
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;

pub(crate) const OPS: &[&str] = &[
    "set",
    "add-row",
    "add-column",
    "delete-row",
    "delete-column",
];

#[derive(Debug)]
pub(crate) struct TableError {
    pub code: &'static str,
    pub message: String,
    pub rows: Option<usize>,
    pub columns: Option<usize>,
    pub coordinates: Option<(usize, usize)>,
    pub at: Option<String>,
}

impl TableError {
    pub(crate) fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            rows: None,
            columns: None,
            coordinates: None,
            at: None,
        }
    }

    pub(crate) fn with_size(mut self, rows: usize, columns: usize) -> Self {
        self.rows = Some(rows);
        self.columns = Some(columns);
        self
    }

    fn in_cell(mut self, r: usize, c: usize) -> Self {
        self.coordinates = Some((r, c));
        self.message = format!("Row {r}, column {c}. {}", self.message);
        self
    }

    fn with_at(mut self, at: String) -> Self {
        self.at = Some(at);
        self
    }
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct Merge {
    pub r: usize,
    pub c: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub colspan: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rowspan: Option<usize>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct LineChange {
    pub index: usize,
    pub region: String,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct CellChange {
    pub r: usize,
    pub c: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deleted: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inserted: Option<String>,
}

#[derive(Serialize)]
pub(crate) struct GridRead {
    rows: usize,
    columns: usize,
    data: Vec<Vec<Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    merges: Option<Vec<Merge>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    row_changes: Option<Vec<LineChange>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    column_changes: Option<Vec<LineChange>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cell_changes: Option<Vec<CellChange>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    insets_with_status: Vec<StatusInset>,
}

#[derive(Serialize)]
struct StatusInset {
    r: usize,
    c: usize,
    kind: String,
    at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    line: Option<u32>,
}

#[derive(Clone, Debug)]
struct CellModel {
    open: String,
    inset: NodeId,
}

#[derive(Clone, Debug)]
struct RowModel {
    open: String,
    cells: Vec<CellModel>,
}

#[derive(Clone, Debug)]
struct GridModel {
    tabular_open: String,
    features: String,
    columns: Vec<String>,
    rows: Vec<RowModel>,
}

impl GridModel {
    fn dimensions(&self) -> (usize, usize) {
        (self.rows.len(), self.rows[0].cells.len())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ColSpan {
    Normal,
    Begin,
    Part,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RowSpan {
    Normal,
    Begin,
    Part,
}

pub(crate) fn is_op(token: &str) -> bool {
    OPS.contains(&token)
}

pub(crate) fn parse_index_token(token: &str) -> Option<usize> {
    if token.is_empty() || !token.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    token.parse().ok()
}

fn parent_map(doc: &Document) -> HashMap<NodeId, NodeId> {
    let mut map = HashMap::new();
    fn walk(doc: &Document, parent: NodeId, map: &mut HashMap<NodeId, NodeId>) {
        for &c in &doc.node(parent).children {
            map.insert(c, parent);
            if matches!(doc.node(c).kind, NodeKind::Block { .. }) {
                walk(doc, c, map);
            }
        }
    }
    walk(doc, doc.root(), &mut map);
    map
}

pub(crate) fn is_tabular(doc: &Document, id: NodeId) -> bool {
    matches!(
        inset_args(doc, id),
        Some(a) if a == "Tabular" || a.starts_with("Tabular ")
    )
}

fn is_layout(doc: &Document, id: NodeId) -> bool {
    matches!(&doc.node(id).kind, NodeKind::Block { tag, .. } if tag == "layout")
}

fn parse_grid(doc: &Document, tabular: NodeId) -> Result<GridModel, TableError> {
    let mut xml_lines = Vec::new();
    let mut insets = Vec::new();
    for &c in &doc.node(tabular).children {
        match &doc.node(c).kind {
            NodeKind::Text { text } => xml_lines.push(text.clone()),
            NodeKind::Block { tag, args, .. } if tag == "inset" => {
                let name = args.as_deref().unwrap_or("").trim();
                if name == "Text" {
                    insets.push(c);
                }
            }
            _ => {}
        }
    }
    let xml = xml_lines.join("\n");
    let tabular_open = xml_lines
        .iter()
        .find(|l| l.starts_with("<lyxtabular") || l.starts_with("<Tabular"))
        .cloned()
        .ok_or_else(|| {
            TableError::new(
                "INVALID_CONTEXT",
                "This table is missing its <lyxtabular> header. Open it in LyX and save, then retry.",
            )
        })?;
    let features = xml_lines
        .iter()
        .find(|l| l.starts_with("<features"))
        .cloned()
        .unwrap_or_else(|| "<features tabularvalignment=\"middle\">".into());
    let columns: Vec<String> = xml_lines
        .iter()
        .filter(|l| l.starts_with("<column"))
        .cloned()
        .collect();
    let mut rows = Vec::new();
    let mut cur_row: Option<RowModel> = None;
    let mut pending_cell: Option<String> = None;
    let mut inset_i = 0usize;
    for line in xml.split('\n') {
        let t = line.trim_start();
        if t.starts_with("<row") {
            if let Some(row) = cur_row.take() {
                rows.push(row);
            }
            cur_row = Some(RowModel {
                open: line.to_string(),
                cells: Vec::new(),
            });
        } else if t.starts_with("<cell") {
            pending_cell = Some(line.to_string());
        } else if t.starts_with("</cell") {
            let open = pending_cell.take().unwrap_or_else(|| {
                "<cell alignment=\"left\" valignment=\"top\" usebox=\"none\">".into()
            });
            let inset = insets.get(inset_i).copied().ok_or_else(|| {
                TableError::new(
                    "INVALID_CONTEXT",
                    "This table's cells do not match its grid. Open it in LyX and save, then retry.",
                )
            })?;
            inset_i += 1;
            if let Some(ref mut row) = cur_row {
                row.cells.push(CellModel { open, inset });
            }
        } else if t.starts_with("</row")
            && let Some(row) = cur_row.take()
        {
            rows.push(row);
        }
    }
    if let Some(row) = cur_row {
        rows.push(row);
    }
    if rows.is_empty() {
        return Err(TableError::new(
            "INVALID_CONTEXT",
            "This table has no rows. Open it in LyX and save, then retry.",
        ));
    }
    let width = rows[0].cells.len();
    if width == 0 || rows.iter().any(|r| r.cells.len() != width) {
        return Err(TableError::new(
            "INVALID_CONTEXT",
            "This table's cells do not match its grid. Open it in LyX and save, then retry.",
        ));
    }
    Ok(GridModel {
        tabular_open,
        features,
        columns,
        rows,
    })
}

fn nonempty<T>(v: Vec<T>) -> Option<Vec<T>> {
    if v.is_empty() { None } else { Some(v) }
}

fn line_change_region(open: &str) -> Option<String> {
    let (kind, _) = parse_change_attr(open)?;
    if kind == "inserted" || kind == "deleted" {
        Some(kind)
    } else {
        None
    }
}

pub(crate) fn read_grid(
    doc: &Document,
    tabular: NodeId,
    addresses: &QueryIndex,
    source_lines: bool,
) -> Result<GridRead, TableError> {
    let grid = parse_grid(doc, tabular)?;
    let (rows, columns) = grid.dimensions();
    let mut data = Vec::new();
    let mut merges = Vec::new();
    let mut cell_changes = Vec::new();
    let mut insets_with_status = Vec::new();
    for (row_index, row) in grid.rows.iter().enumerate() {
        let mut fields = Vec::new();
        for (column_index, cell) in row.cells.iter().enumerate() {
            if merge_part(&cell.open) {
                fields.push(Value::String(String::new()));
                continue;
            }
            let (r, c) = (row_index + 1, column_index + 1);
            let cols = (col_span(&cell.open) == ColSpan::Begin)
                .then(|| {
                    row.cells[c..]
                        .iter()
                        .take_while(|next| col_span(&next.open) == ColSpan::Part)
                        .count()
                        + 1
                })
                .filter(|&span| span > 1);
            let rows = (row_span(&cell.open) == RowSpan::Begin)
                .then(|| {
                    grid.rows[r..]
                        .iter()
                        .take_while(|next| {
                            row_span(&next.cells[column_index].open) == RowSpan::Part
                        })
                        .count()
                        + 1
                })
                .filter(|&span| span > 1);
            if cols.is_some() || rows.is_some() {
                merges.push(Merge {
                    r,
                    c,
                    colspan: cols,
                    rowspan: rows,
                });
            }
            let source = CellSource::read(doc, cell.inset, addresses);
            fields.push(cell::cell_json(source.runs(doc)));
            let (deleted, inserted) = source.changes();
            if deleted.is_some() || inserted.is_some() {
                cell_changes.push(CellChange {
                    r,
                    c,
                    deleted,
                    inserted,
                });
            }
            insets_with_status.extend(
                source
                    .insets()
                    .filter(|(atom, inset)| !atom.state.is_deleted() && inset.inline.is_none())
                    .map(|(_, inset)| StatusInset {
                        r,
                        c,
                        kind: inset.kind.clone(),
                        at: inset.at.clone(),
                        line: source_lines
                            .then_some(doc)
                            .and_then(|doc| doc.line(inset.node)),
                    }),
            );
        }
        data.push(fields);
    }
    Ok(GridRead {
        rows,
        columns,
        data,
        merges: nonempty(merges),
        row_changes: line_changes(grid.rows.iter().map(|row| row.open.as_str())),
        column_changes: line_changes(grid.columns.iter().take(columns).map(String::as_str)),
        cell_changes: nonempty(cell_changes),
        insets_with_status,
    })
}

fn line_changes<'a>(opens: impl Iterator<Item = &'a str>) -> Option<Vec<LineChange>> {
    nonempty(
        opens
            .enumerate()
            .filter_map(|(index, open)| {
                line_change_region(open).map(|region| LineChange {
                    index: index + 1,
                    region,
                })
            })
            .collect(),
    )
}

pub(crate) struct SetEdit {
    pub(crate) rows: usize,
    pub(crate) columns: usize,
    cells: Vec<(NodeId, CellEdit)>,
    pub(crate) warnings: Vec<String>,
}

impl SetEdit {
    pub(crate) fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }

    pub(crate) fn apply(self, doc: &mut Document) {
        for (cell, edit) in self.cells {
            edit.apply(doc, cell);
        }
    }
}

const GRID_EXAMPLE: &str = r#"[["Label","Estimate"],["Total",{"formula":"$0.42$"}]]"#;
const LINE_EXAMPLE: &str = r#"["Total",{"formula":"$0.42$"}]"#;

fn json_data(input: &str, example: &str) -> Result<Value, TableError> {
    let input = input.strip_prefix('\u{feff}').unwrap_or(input);
    if input.trim().is_empty() {
        return Err(TableError::new(
            "MISSING_CONTENT",
            format!("Supply JSON data such as {example}."),
        ));
    }
    serde_json::from_str(input).map_err(|error| {
        let trimmed = input.trim_start();
        let looks_like_csv = !trimmed.starts_with('[')
            && !trimmed.starts_with('{')
            && (trimmed.contains(',') || trimmed.contains('\n'));
        let detail = if looks_like_csv {
            format!(
                "Could not parse JSON data ({error}). CSV table data is not supported; pass JSON such as {example}."
            )
        } else {
            format!("Could not parse JSON data ({error}). Use JSON such as {example}.")
        };
        TableError::new("INVALID_DATA", detail)
    })
}

fn rect(value: &Value) -> Option<Vec<&[Value]>> {
    let rows: Vec<_> = value
        .as_array()?
        .iter()
        .map(|row| row.as_array().map(Vec::as_slice))
        .collect::<Option<_>>()?;
    let columns = rows.first()?.len();
    (columns > 0 && rows.iter().all(|row| row.len() == columns)).then_some(rows)
}

fn sparse_coordinate(key: &str) -> Option<(usize, usize)> {
    let (row, column) = key.split_once(',')?;
    Some((
        parse_index_token(row)?.checked_sub(1)?,
        parse_index_token(column)?.checked_sub(1)?,
    ))
}

pub(crate) fn prepare_set(
    doc: &Document,
    tabular: NodeId,
    input: &str,
    addresses: &QueryIndex,
    tracking: Tracking<'_>,
    nth: usize,
) -> Result<SetEdit, TableError> {
    let value = json_data(input, GRID_EXAMPLE)?;
    let grid = parse_grid(doc, tabular)?;
    let (rows, columns) = grid.dimensions();
    let mut edit = SetEdit {
        rows,
        columns,
        cells: Vec::new(),
        warnings: Vec::new(),
    };
    let mut targets = Vec::new();
    let sparse = value.is_object();
    if let Some(patch) = value.as_object() {
        let mut seen = std::collections::HashSet::new();
        for (key, value) in patch {
            let (row, column) = sparse_coordinate(key).ok_or_else(|| {
                TableError::new(
                    "INVALID_DATA",
                    format!("Invalid cell key '{key}'. Use 1-based keys such as \"2,1\"."),
                )
            })?;
            if row >= rows || column >= columns || !seen.insert((row, column)) {
                return Err(TableError::new(
                    "INVALID_DATA",
                    format!("Use distinct cell keys within this {rows}×{columns} grid."),
                )
                .in_cell(row + 1, column + 1));
            }
            targets.push((row, column, value));
        }
        targets.sort_unstable_by_key(|&(row, column, _)| (row, column));
    } else {
        let matrix = rect(&value).filter(|matrix| matrix.len() == rows && matrix[0].len() == columns)
            .ok_or_else(|| TableError::new(
                "INVALID_DATA",
                format!("Supply a {rows}×{columns} JSON array or a sparse object such as {{\"1,1\":\"text\"}}."),
            ).with_size(rows, columns))?;
        targets.extend(matrix.into_iter().enumerate().flat_map(|(row, values)| {
            values
                .iter()
                .enumerate()
                .map(move |(column, value)| (row, column, value))
        }));
    }
    for (row, column, value) in targets {
        let cell = &grid.rows[row].cells[column];
        let context = |mut error: TableError| {
            if error.at.is_none() {
                error.at = Some(node_selector(doc, cell.inset, addresses));
            }
            error.in_cell(row + 1, column + 1)
        };
        if merge_part(&cell.open) {
            if sparse || value.as_str() != Some("") {
                return Err(context(TableError::new(
                    "INVALID_DATA",
                    "Use the merged cell's top-left coordinate. Fill the other positions with empty strings in a full grid.",
                )));
            }
            continue;
        }
        let runs = cell::parse_cell(value).map_err(context)?;
        let source = CellSource::read(doc, cell.inset, addresses);
        let prepared = cell_edit::prepare(
            doc,
            cell.inset,
            &source,
            runs,
            allows_multi_par(&cell.open),
            tracking,
        )
        .map_err(context)?;
        if let Some(prepared) = prepared {
            for kind in &prepared.moved {
                let view = if tracking.is_some() {
                    " in the accepted view"
                } else {
                    ""
                };
                edit.warnings.push(format!(
                    "In table {nth}, row {}, column {}, {kind} placement was ambiguous. lq placed it at the end of its cell paragraph{view}.",
                    row + 1, column + 1,
                ));
            }
            edit.cells.push((cell.inset, prepared));
        }
    }
    Ok(edit)
}

fn new_cell_data(value: &Value, open: &str, row: usize, column: usize) -> Result<Cell, TableError> {
    let context = |error: TableError| error.in_cell(row, column);
    if merge_part(open) && value.as_str() != Some("") {
        return Err(context(TableError::new(
            "INVALID_DATA",
            "Use an empty string for a position covered by a merged cell.",
        )));
    }
    let runs = cell::parse_cell(value).map_err(context)?;
    cell::validate_new(&runs).map_err(context)?;
    if !allows_multi_par(open)
        && runs
            .iter()
            .any(|run| matches!(run, cell::Run::Text(text) if text.contains('\n')))
    {
        return Err(context(TableError::new(
            "INVALID_CONTEXT",
            "This cell supports one paragraph in LyX. Supply a single paragraph or change the cell settings in LyX.",
        )));
    }
    Ok(runs)
}

pub(crate) fn parse_new_grid(input: &str) -> Result<Vec<Vec<Cell>>, TableError> {
    let value = json_data(input, GRID_EXAMPLE)?;
    let matrix = rect(&value).ok_or_else(|| {
        TableError::new(
            "INVALID_DATA",
            format!("Use a rectangular JSON grid such as {GRID_EXAMPLE}."),
        )
    })?;
    matrix
        .into_iter()
        .enumerate()
        .map(|(row, values)| {
            values
                .iter()
                .enumerate()
                .map(|(column, value)| new_cell_data(value, "", row + 1, column + 1))
                .collect()
        })
        .collect()
}

fn merge_part(open: &str) -> bool {
    col_span(open) == ColSpan::Part || row_span(open) == RowSpan::Part
}

fn allows_multi_par(open: &str) -> bool {
    // InsetTableCell::allowMultiPar permits ordinary cells, and fixed-width multicolumns.
    row_span(open) == RowSpan::Normal
        && (col_span(open) == ColSpan::Normal
            || xml_attr(open, "width")
                .is_some_and(|width| width.contains(|ch| matches!(ch, '1'..='9'))))
}

fn col_span(open: &str) -> ColSpan {
    match xml_attr(open, "multicolumn").as_deref() {
        Some("1") => ColSpan::Begin,
        Some("2") => ColSpan::Part,
        _ => ColSpan::Normal,
    }
}

fn row_span(open: &str) -> RowSpan {
    match xml_attr(open, "multirow").as_deref() {
        Some("3") => RowSpan::Begin,
        Some("4") => RowSpan::Part,
        _ => RowSpan::Normal,
    }
}

pub(crate) fn xml_attr(tag: &str, key: &str) -> Option<String> {
    let pat = format!("{key}=\"");
    let start = tag.find(&pat)? + pat.len();
    let rest = &tag[start..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

fn set_xml_attr(tag: &str, key: &str, value: Option<&str>) -> String {
    let pat = format!("{key}=\"");
    if let Some(i) = tag.find(&pat) {
        let val_start = i + pat.len();
        if let Some(rel) = tag[val_start..].find('"') {
            let val_end = val_start + rel;
            if let Some(v) = value {
                let mut out = String::new();
                out.push_str(&tag[..val_start]);
                out.push_str(v);
                out.push_str(&tag[val_end..]);
                return out;
            }
            let mut from = i;
            if from > 0 && tag.as_bytes()[from - 1] == b' ' {
                from -= 1;
            }
            let mut out = String::new();
            out.push_str(&tag[..from]);
            out.push_str(&tag[val_end + 1..]);
            return out;
        }
    }
    if let Some(v) = value
        && let Some(gt) = tag.rfind('>')
    {
        let mut out = String::new();
        out.push_str(&tag[..gt]);
        if !tag[..gt].ends_with(' ') {
            out.push(' ');
        }
        out.push_str(key);
        out.push_str("=\"");
        out.push_str(v);
        out.push('"');
        out.push_str(&tag[gt..]);
        return out;
    }
    tag.to_string()
}

fn default_cell_open() -> String {
    "<cell alignment=\"left\" valignment=\"top\" usebox=\"none\">".into()
}

fn copy_true_attr(from: &str, to: &mut String, key: &str) {
    if xml_attr(from, key).as_deref() == Some("true") {
        *to = set_xml_attr(to, key, Some("true"));
    }
}

fn inherit_cell_alignment(from: &str, mut open: String) -> String {
    if let Some(a) = xml_attr(from, "alignment") {
        open = set_xml_attr(&open, "alignment", Some(&a));
    }
    if let Some(a) = xml_attr(from, "valignment") {
        open = set_xml_attr(&open, "valignment", Some(&a));
    }
    open
}

/// Empty cell, then F3 insertRow: multirow Begin→Part and line inherit. Never copies colspan.
fn new_row_cell_open(above: &str, insert_after: bool) -> (String, bool, bool) {
    let mut open = inherit_cell_alignment(above, default_cell_open());
    let mut move_bottom = false;
    let mut move_top = false;
    if insert_after {
        if row_span(above) == RowSpan::Begin {
            open = set_xml_attr(&open, "multirow", Some("4"));
        }
        if row_span(above) != RowSpan::Part {
            copy_true_attr(above, &mut open, "leftline");
            copy_true_attr(above, &mut open, "rightline");
            copy_true_attr(above, &mut open, "topline");
            let top = xml_attr(above, "topline").as_deref() == Some("true");
            let bottom = xml_attr(above, "bottomline").as_deref() == Some("true");
            if top && bottom {
                open = set_xml_attr(&open, "bottomline", Some("true"));
                move_bottom = true;
            }
        }
    } else {
        copy_true_attr(above, &mut open, "leftline");
        copy_true_attr(above, &mut open, "rightline");
        copy_true_attr(above, &mut open, "topline");
        if xml_attr(above, "topline").as_deref() == Some("true") {
            move_top = true;
        }
    }
    (open, move_bottom, move_top)
}

/// Empty cell, then F3 insertColumn: may become a multicolumn part; inherit lines.
fn new_column_cell_open(left: &str, insert_after: bool, right_is_part: bool) -> String {
    let mut open = inherit_cell_alignment(left, default_cell_open());
    if insert_after {
        if col_span(left) == ColSpan::Begin || (col_span(left) == ColSpan::Part && right_is_part) {
            open = set_xml_attr(&open, "multicolumn", Some("2"));
        }
        if col_span(left) != ColSpan::Part {
            copy_true_attr(left, &mut open, "topline");
            copy_true_attr(left, &mut open, "bottomline");
            copy_true_attr(left, &mut open, "leftline");
            copy_true_attr(left, &mut open, "rightline");
        }
    } else {
        copy_true_attr(left, &mut open, "topline");
        copy_true_attr(left, &mut open, "bottomline");
        copy_true_attr(left, &mut open, "leftline");
        copy_true_attr(left, &mut open, "rightline");
    }
    open
}

fn cell_layout(doc: &Document, text_inset: NodeId) -> NodeId {
    first_layout(doc, text_inset).unwrap_or(text_inset)
}

fn first_layout(doc: &Document, root: NodeId) -> Option<NodeId> {
    fn walk(doc: &Document, id: NodeId) -> Option<NodeId> {
        for &c in &doc.node(id).children {
            if is_layout(doc, c) {
                return Some(c);
            }
            if matches!(doc.node(c).kind, NodeKind::Block { .. })
                && let Some(found) = walk(doc, c)
            {
                return Some(found);
            }
        }
        None
    }
    walk(doc, root)
}

fn cell_field(doc: &Document, cell: &CellModel) -> String {
    if col_span(&cell.open) == ColSpan::Part || row_span(&cell.open) == RowSpan::Part {
        String::new()
    } else {
        cell_prose(doc, cell_layout(doc, cell.inset))
    }
}

fn row_catalog_prose(doc: &Document, row: &RowModel) -> String {
    row.cells
        .iter()
        .map(|c| cell_field(doc, c))
        .collect::<Vec<_>>()
        .join(",")
}

fn column_catalog_prose(doc: &Document, grid: &GridModel, col: usize) -> String {
    grid.rows
        .iter()
        .map(|row| {
            row.cells
                .get(col)
                .map(|c| cell_field(doc, c))
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(",")
}

fn brief_line_prose(s: &str) -> String {
    if s.len() <= 60 {
        return s.to_string();
    }
    let mut end = 60;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}...", &s[..end])
}

fn cell_prose(doc: &Document, layout: NodeId) -> String {
    let mut prose = String::new();
    let mut d_depth = 0i32;
    let mut i_depth = 0i32;
    for &c in &doc.node(layout).children {
        match &doc.node(c).kind {
            NodeKind::Text { text } if d_depth == 0 => {
                prose.push_str(text);
            }
            NodeKind::Property { key, .. } if is_change_opener(key) || is_change_closer(key) => {
                let d = advance_change_depths(key, d_depth, i_depth);
                d_depth = d.0;
                i_depth = d.1;
            }
            NodeKind::Block { .. } => {}
            _ => {}
        }
    }
    prose.replace('\n', " ")
}

fn empty_cell_inset(doc: &mut Document) -> NodeId {
    let inset = alloc_block(doc, "inset", Some("Text"));
    let layout = alloc_block(doc, "layout", Some("Plain Layout"));
    let t = alloc_text(doc, "");
    doc.set_children(layout, vec![t]);
    let blank = alloc_text(doc, "");
    doc.set_children(inset, vec![blank, layout]);
    inset
}

fn write_grid(doc: &mut Document, tabular: NodeId, grid: &GridModel) {
    let rows = grid.rows.len();
    let cols = grid.rows.first().map(|r| r.cells.len()).unwrap_or(0);
    let mut tabular_open = set_xml_attr(&grid.tabular_open, "rows", Some(&rows.to_string()));
    tabular_open = set_xml_attr(&tabular_open, "columns", Some(&cols.to_string()));
    let mut kids = Vec::new();
    kids.push(alloc_text(doc, &tabular_open));
    kids.push(alloc_text(doc, &grid.features));
    for col in &grid.columns {
        kids.push(alloc_text(doc, col));
    }
    for row in &grid.rows {
        kids.push(alloc_text(doc, &row.open));
        for cell in &row.cells {
            kids.push(alloc_text(doc, &cell.open));
            kids.push(cell.inset);
            kids.push(alloc_text(doc, "</cell>"));
        }
        kids.push(alloc_text(doc, "</row>"));
    }
    kids.push(alloc_text(doc, "</lyxtabular>"));
    doc.set_children(tabular, kids);
}

pub(crate) fn parse_change_attr(open: &str) -> Option<(String, i32)> {
    let raw = xml_attr(open, "change")?;
    let mut parts = raw.split_whitespace();
    let kind = parts.next()?.to_string();
    let aid = parts.next()?.parse().ok()?;
    Some((kind, aid))
}

pub(crate) struct LineOpResult {
    pub rows: usize,
    pub columns: usize,
    pub index: usize,
    pub already_deleted: bool,
    pub pending: bool,
}

fn line_input(
    input: Option<&str>,
    count: usize,
    rows: usize,
    columns: usize,
) -> Result<Vec<Value>, TableError> {
    let Some(input) = input else {
        return Ok(vec![Value::String(String::new()); count]);
    };
    match json_data(input, LINE_EXAMPLE)? {
        Value::Array(fields) if fields.len() == count => Ok(fields),
        _ => Err(TableError::new(
            "INVALID_DATA",
            format!("Supply a JSON array with {count} cells, such as {LINE_EXAMPLE}."),
        )
        .with_size(rows, columns)),
    }
}

fn fill_new_cell(doc: &mut Document, runs: Cell, tracking: Tracking<'_>) -> NodeId {
    if runs.is_empty() {
        empty_cell_inset(doc)
    } else {
        cell_edit::new_cell(doc, runs, tracking)
    }
}

pub(crate) fn add_row(
    doc: &mut Document,
    tabular: NodeId,
    index: Option<usize>,
    data: Option<&str>,
    track: bool,
    aid: i32,
    ts: &str,
) -> Result<LineOpResult, TableError> {
    let mut grid = parse_grid(doc, tabular)?;
    let (nrows, ncols) = grid.dimensions();
    let at = match index {
        None => nrows + 1,
        Some(n) if n >= 1 && n <= nrows + 1 => n,
        Some(n) => {
            return Err(TableError::new(
                "INVALID_FLAG",
                format!("--index {n} is out of range (1..={}).", nrows + 1),
            ));
        }
    };
    let insert_at = at - 1;
    let above = if insert_at == 0 { 0 } else { insert_at - 1 };
    let values = line_input(data, ncols, nrows, ncols)?;
    let prepared = grid.rows[above]
        .cells
        .iter()
        .zip(&values)
        .enumerate()
        .map(|(c, (reference, value))| {
            let (open, move_bottom, move_top) = new_row_cell_open(&reference.open, insert_at > 0);
            let runs = new_cell_data(value, &open, at, c + 1)?;
            Ok((open, move_bottom, move_top, runs))
        })
        .collect::<Result<Vec<_>, TableError>>()?;
    let tracking = track.then_some((aid, ts));
    let mut new_cells = Vec::new();
    for (c, (open, move_bottom, move_top, runs)) in prepared.into_iter().enumerate() {
        new_cells.push(CellModel {
            open,
            inset: fill_new_cell(doc, runs, tracking),
        });
        if move_bottom {
            grid.rows[above].cells[c].open =
                set_xml_attr(&grid.rows[above].cells[c].open, "bottomline", None);
        }
        if move_top {
            grid.rows[above].cells[c].open =
                set_xml_attr(&grid.rows[above].cells[c].open, "topline", None);
        }
    }
    let mut row_open = grid.rows[above].open.clone();
    if track {
        row_open = set_xml_attr(&row_open, "change", Some(&format!("inserted {aid} {ts}")));
    } else {
        row_open = set_xml_attr(&row_open, "change", None);
    }
    grid.rows.insert(
        insert_at,
        RowModel {
            open: row_open,
            cells: new_cells,
        },
    );
    write_grid(doc, tabular, &grid);
    Ok(LineOpResult {
        rows: grid.rows.len(),
        columns: ncols,
        index: at,
        already_deleted: false,
        pending: false,
    })
}

pub(crate) fn add_column(
    doc: &mut Document,
    tabular: NodeId,
    index: Option<usize>,
    data: Option<&str>,
    track: bool,
    aid: i32,
    ts: &str,
) -> Result<LineOpResult, TableError> {
    let mut grid = parse_grid(doc, tabular)?;
    let (nrows, ncols) = grid.dimensions();
    let at = match index {
        None => ncols + 1,
        Some(n) if n >= 1 && n <= ncols + 1 => n,
        Some(n) => {
            return Err(TableError::new(
                "INVALID_FLAG",
                format!("--index {n} is out of range (1..={}).", ncols + 1),
            ));
        }
    };
    let insert_at = at - 1;
    let left = if insert_at == 0 { 0 } else { insert_at - 1 };
    let values = line_input(data, nrows, nrows, ncols)?;
    let prepared = grid
        .rows
        .iter()
        .zip(&values)
        .enumerate()
        .map(|(r, (row, value))| {
            let right_is_part = row
                .cells
                .get(insert_at)
                .is_some_and(|next| col_span(&next.open) == ColSpan::Part);
            let open = new_column_cell_open(&row.cells[left].open, insert_at > 0, right_is_part);
            let runs = new_cell_data(value, &open, r + 1, at)?;
            Ok((open, runs))
        })
        .collect::<Result<Vec<_>, TableError>>()?;
    let tracking = track.then_some((aid, ts));
    let ref_col = grid
        .columns
        .get(left)
        .cloned()
        .unwrap_or_else(|| "<column alignment=\"left\" valignment=\"top\">".into());
    let mut col_open = ref_col;
    if track {
        col_open = set_xml_attr(&col_open, "change", Some(&format!("inserted {aid} {ts}")));
    } else {
        col_open = set_xml_attr(&col_open, "change", None);
    }
    if insert_at >= grid.columns.len() {
        grid.columns.push(col_open);
    } else {
        grid.columns.insert(insert_at, col_open);
    }
    for (row, (open, runs)) in grid.rows.iter_mut().zip(prepared) {
        if insert_at > 0
            && xml_attr(&open, "leftline").as_deref() == Some("true")
            && col_span(&open) == ColSpan::Normal
        {
            row.cells[left].open = set_xml_attr(&row.cells[left].open, "rightline", None);
        }
        row.cells.insert(
            insert_at,
            CellModel {
                open,
                inset: fill_new_cell(doc, runs, tracking),
            },
        );
    }
    write_grid(doc, tabular, &grid);
    Ok(LineOpResult {
        rows: nrows,
        columns: grid.rows[0].cells.len(),
        index: at,
        already_deleted: false,
        pending: false,
    })
}

pub(crate) fn delete_row(
    doc: &mut Document,
    tabular: NodeId,
    index: usize,
    track: bool,
    aid: i32,
    ts: &str,
) -> Result<LineOpResult, TableError> {
    let mut grid = parse_grid(doc, tabular)?;
    let (nrows, ncols) = grid.dimensions();
    if index < 1 || index > nrows {
        return Err(TableError::new(
            "INVALID_FLAG",
            format!("--index {index} is out of range (1..={nrows})."),
        ));
    }
    if nrows == 1 {
        return Err(TableError::new(
            "INVALID_FLAG",
            "Cannot delete the last row of a table.",
        ));
    }
    let i = index - 1;
    if let Some((kind, _)) = parse_change_attr(&grid.rows[i].open)
        && kind == "deleted"
    {
        return Ok(LineOpResult {
            rows: nrows,
            columns: ncols,
            index,
            already_deleted: true,
            pending: false,
        });
    }
    let own_insert =
        parse_change_attr(&grid.rows[i].open).is_some_and(|(k, a)| k == "inserted" && a == aid);
    let pending = parse_change_attr(&grid.rows[i].open)
        .is_some_and(|(k, a)| k != "deleted" && !(k == "inserted" && a == aid));
    if i + 1 < nrows {
        for c in 0..ncols {
            if row_span(&grid.rows[i].cells[c].open) == RowSpan::Begin
                && row_span(&grid.rows[i + 1].cells[c].open) == RowSpan::Part
            {
                grid.rows[i + 1].cells[c].open = grid.rows[i].cells[c].open.clone();
            }
        }
    }
    if track && !own_insert {
        grid.rows[i].open = set_xml_attr(
            &grid.rows[i].open,
            "change",
            Some(&format!("deleted {aid} {ts}")),
        );
    } else {
        grid.rows.remove(i);
    }
    write_grid(doc, tabular, &grid);
    let grid = parse_grid(doc, tabular)?;
    Ok(LineOpResult {
        rows: grid.rows.len(),
        columns: ncols,
        index,
        already_deleted: false,
        pending,
    })
}

pub(crate) fn delete_column(
    doc: &mut Document,
    tabular: NodeId,
    index: usize,
    track: bool,
    aid: i32,
    ts: &str,
) -> Result<LineOpResult, TableError> {
    let mut grid = parse_grid(doc, tabular)?;
    let (nrows, ncols) = grid.dimensions();
    if index < 1 || index > ncols {
        return Err(TableError::new(
            "INVALID_FLAG",
            format!("--index {index} is out of range (1..={ncols})."),
        ));
    }
    if ncols == 1 {
        return Err(TableError::new(
            "INVALID_FLAG",
            "Cannot delete the last column of a table.",
        ));
    }
    let i = index - 1;
    let col_open = grid.columns.get(i).cloned().unwrap_or_default();
    if let Some((kind, _)) = parse_change_attr(&col_open)
        && kind == "deleted"
    {
        return Ok(LineOpResult {
            rows: nrows,
            columns: ncols,
            index,
            already_deleted: true,
            pending: false,
        });
    }
    let own_insert = parse_change_attr(&col_open).is_some_and(|(k, a)| k == "inserted" && a == aid);
    let pending = parse_change_attr(&col_open)
        .is_some_and(|(k, a)| k != "deleted" && !(k == "inserted" && a == aid));
    for r in 0..nrows {
        if i + 1 < ncols
            && col_span(&grid.rows[r].cells[i].open) == ColSpan::Begin
            && col_span(&grid.rows[r].cells[i + 1].open) == ColSpan::Part
        {
            grid.rows[r].cells[i + 1].open = grid.rows[r].cells[i].open.clone();
        }
    }
    if track && !own_insert {
        if let Some(col) = grid.columns.get_mut(i) {
            *col = set_xml_attr(col, "change", Some(&format!("deleted {aid} {ts}")));
        }
    } else {
        if i < grid.columns.len() {
            grid.columns.remove(i);
        }
        for row in &mut grid.rows {
            row.cells.remove(i);
        }
    }
    write_grid(doc, tabular, &grid);
    let grid = parse_grid(doc, tabular)?;
    Ok(LineOpResult {
        rows: nrows,
        columns: grid.rows[0].cells.len(),
        index,
        already_deleted: false,
        pending,
    })
}

/// Outcome of replaying `change=` on a Tabular (reject for this author).
#[derive(Debug, Default)]
pub(crate) struct LineReplayOutcome {
    pub labels: Vec<String>,
    pub mixed_axis: bool,
    pub last_line_skipped: bool,
    pub skipped_last_row: bool,
    pub skipped_last_column: bool,
    pub other_author_substring: bool,
}

#[derive(Clone, Copy)]
enum LineAxis {
    Row,
    Column,
}

struct LineTarget {
    axis: LineAxis,
    index: usize,
    kind: String,
    prose: String,
}

/// Revert this author's row/column `change=` on `tabular`. Never errors: a last-line
/// drop is skipped (LyX no-op). Substring on both axes reverts nothing (JC1-A).
pub(crate) fn replay_table_lines(
    doc: &mut Document,
    tabular: NodeId,
    author_id: Option<i32>,
    substring: Option<&str>,
) -> LineReplayOutcome {
    let mut out = LineReplayOutcome::default();
    let grid = match parse_grid(doc, tabular) {
        Ok(g) => g,
        Err(_) => return out,
    };

    let mut own_rows = Vec::new();
    let mut own_cols = Vec::new();
    for (i, row) in grid.rows.iter().enumerate() {
        collect_line_target(
            parse_change_attr(&row.open),
            row_catalog_prose(doc, row),
            LineAxis::Row,
            i,
            author_id,
            substring,
            &mut own_rows,
            &mut out.other_author_substring,
        );
    }
    for (i, col) in grid.columns.iter().enumerate() {
        collect_line_target(
            parse_change_attr(col),
            column_catalog_prose(doc, &grid, i),
            LineAxis::Column,
            i,
            author_id,
            substring,
            &mut own_cols,
            &mut out.other_author_substring,
        );
    }

    if substring.is_some() && !own_rows.is_empty() && !own_cols.is_empty() {
        out.mixed_axis = true;
        return out;
    }

    own_rows.sort_by_key(|t| std::cmp::Reverse(t.index));
    own_cols.sort_by_key(|t| std::cmp::Reverse(t.index));
    if let Some(author_id) = author_id {
        apply_line_targets(doc, tabular, author_id, own_rows, &mut out);
        apply_line_targets(doc, tabular, author_id, own_cols, &mut out);
    }
    out.last_line_skipped = out.skipped_last_row || out.skipped_last_column;
    out
}

#[allow(clippy::too_many_arguments)] // parsed mark + axis/index + substring + two output buckets
fn collect_line_target(
    parsed: Option<(String, i32)>,
    prose: String,
    axis: LineAxis,
    index: usize,
    author_id: Option<i32>,
    substring: Option<&str>,
    own: &mut Vec<LineTarget>,
    other_author_substring: &mut bool,
) {
    let Some((kind, aid)) = parsed else {
        return;
    };
    if kind != "inserted" && kind != "deleted" {
        return;
    }
    let matches_sub = substring.is_none_or(|s| prose.contains(s));
    if substring.is_some() && matches_sub && Some(aid) != author_id {
        *other_author_substring = true;
    }
    if Some(aid) == author_id && matches_sub {
        own.push(LineTarget {
            axis,
            index,
            kind,
            prose,
        });
    }
}

fn apply_line_targets(
    doc: &mut Document,
    tabular: NodeId,
    author_id: i32,
    targets: Vec<LineTarget>,
    out: &mut LineReplayOutcome,
) {
    for t in targets {
        let axis_name = match t.axis {
            LineAxis::Row => "row",
            LineAxis::Column => "column",
        };
        if t.kind == "deleted" {
            if unmark_line(doc, tabular, t.axis, t.index) {
                out.labels.push(format!(
                    "{axis_name}_deleted{{{}}}",
                    brief_line_prose(&t.prose)
                ));
            }
            continue;
        }
        if t.kind != "inserted" {
            continue;
        }
        let last = match t.axis {
            LineAxis::Row => parse_grid(doc, tabular).map(|g| g.rows.len() <= 1),
            LineAxis::Column => parse_grid(doc, tabular)
                .map(|g| g.rows.first().map(|r| r.cells.len() <= 1).unwrap_or(true)),
        };
        if last.unwrap_or(true) {
            mark_last_line_skip(out, t.axis);
            continue;
        }
        let dropped = match t.axis {
            LineAxis::Row => delete_row(doc, tabular, t.index + 1, false, author_id, ""),
            LineAxis::Column => delete_column(doc, tabular, t.index + 1, false, author_id, ""),
        };
        match dropped {
            Ok(_) => {
                out.labels.push(format!(
                    "{axis_name}_inserted{{{}}}",
                    brief_line_prose(&t.prose)
                ));
            }
            Err(e) if e.message.contains("last") => mark_last_line_skip(out, t.axis),
            Err(_) => {}
        }
    }
}

fn mark_last_line_skip(out: &mut LineReplayOutcome, axis: LineAxis) {
    match axis {
        LineAxis::Row => out.skipped_last_row = true,
        LineAxis::Column => out.skipped_last_column = true,
    }
}

fn unmark_line(doc: &mut Document, tabular: NodeId, axis: LineAxis, index: usize) -> bool {
    let Ok(mut grid) = parse_grid(doc, tabular) else {
        return false;
    };
    match axis {
        LineAxis::Row => {
            if index >= grid.rows.len() {
                return false;
            }
            grid.rows[index].open = set_xml_attr(&grid.rows[index].open, "change", None);
        }
        LineAxis::Column => {
            if index >= grid.columns.len() {
                return false;
            }
            grid.columns[index] = set_xml_attr(&grid.columns[index], "change", None);
        }
    }
    write_grid(doc, tabular, &grid);
    true
}

/// New Standard layout whose content is a table float with an empty caption (JC1-A).
pub(crate) fn build_create_layout(doc: &mut Document, rect: Vec<Vec<Cell>>) -> NodeId {
    let layout = alloc_block(doc, "layout", Some("Standard"));
    let float = alloc_block(doc, "inset", Some("Float table"));
    let mut float_kids = vec![
        alloc_text(doc, "placement document"),
        alloc_text(doc, "alignment document"),
        alloc_text(doc, "wide false"),
        alloc_text(doc, "sideways false"),
        alloc_text(doc, "status open"),
        alloc_text(doc, ""),
    ];
    let cap_par = alloc_block(doc, "layout", Some("Plain Layout"));
    let cap_inset = alloc_block(doc, "inset", Some("Caption Standard"));
    let cap_inner = alloc_block(doc, "layout", Some("Plain Layout"));
    let cap_blank = alloc_text(doc, "");
    doc.set_children(cap_inner, vec![cap_blank]);
    let cap_lead = alloc_text(doc, "");
    doc.set_children(cap_inset, vec![cap_lead, cap_inner]);
    let cap_trail = alloc_text(doc, "");
    doc.set_children(cap_par, vec![cap_inset, cap_trail]);
    float_kids.push(cap_par);
    float_kids.push(alloc_text(doc, ""));
    let tab_par = alloc_block(doc, "layout", Some("Plain Layout"));
    let tabular = build_tabular_inset(doc, rect);
    let tab_trail = alloc_text(doc, "");
    doc.set_children(tab_par, vec![tabular, tab_trail]);
    float_kids.push(tab_par);
    doc.set_children(float, float_kids);
    let layout_trail = alloc_text(doc, "");
    doc.set_children(layout, vec![float, layout_trail]);
    layout
}

fn build_tabular_inset(doc: &mut Document, rect: Vec<Vec<Cell>>) -> NodeId {
    let rows = rect.len();
    let cols = rect.first().map(|r| r.len()).unwrap_or(0);
    let tabular = alloc_block(doc, "inset", Some("Tabular"));
    let mut grid = GridModel {
        tabular_open: format!("<lyxtabular version=\"3\" rows=\"{rows}\" columns=\"{cols}\">"),
        features: "<features tabularvalignment=\"middle\">".into(),
        columns: (0..cols)
            .map(|_| "<column alignment=\"left\" valignment=\"top\">".into())
            .collect(),
        rows: Vec::new(),
    };
    for row in rect {
        let mut cells = Vec::new();
        for field in row {
            cells.push(CellModel {
                open: "<cell alignment=\"left\" valignment=\"top\" usebox=\"none\">".into(),
                inset: fill_new_cell(doc, field, None),
            });
        }
        grid.rows.push(RowModel {
            open: "<row>".into(),
            cells,
        });
    }
    write_grid(doc, tabular, &grid);
    tabular
}

pub(crate) fn is_document_layout_target(doc: &Document, node: NodeId) -> bool {
    if !is_layout(doc, node) {
        return false;
    }
    let parents = parent_map(doc);
    let mut cur = node;
    while let Some(&p) = parents.get(&cur) {
        if matches!(&doc.node(p).kind, NodeKind::Block { tag, .. } if tag == "inset") {
            return false;
        }
        cur = p;
    }
    true
}
