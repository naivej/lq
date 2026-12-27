//! `.layout` / `.inc` / `.module` class schema (Deno `schema.ts`).

use crate::ast::{Document, NodeId, Syntax};
use crate::paths::{TextReadError, dependencies::Dependencies};
use crate::registry::{INLINE_PROPERTIES, INSET_CATALOG, InsetKind, InsetMeta};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HeadingLevel {
    pub layout: String,
    pub toc_level: i32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SchemaInset {
    pub name: String,
    pub kind: InsetKind,
    pub subtypes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LyxSchema {
    pub textclass: String,
    pub document_layouts: Vec<String>,
    pub inset_layouts: Vec<String>,
    pub insets: Vec<SchemaInset>,
    pub inline_properties: Vec<String>,
    pub heading_hierarchy: Vec<HeadingLevel>,
}

pub const INSET_LAYOUTS: &[&str] = &["Plain Layout"];

pub(crate) fn default_heading_hierarchy() -> Vec<HeadingLevel> {
    [
        ("Part", -1),
        ("Chapter", 0),
        ("Section", 1),
        ("Bibliography", 1),
        ("Subsection", 2),
        ("Subsubsection", 3),
        ("Paragraph", 4),
        ("Subparagraph", 5),
    ]
    .into_iter()
    .map(|(layout, toc_level)| HeadingLevel {
        layout: layout.to_string(),
        toc_level,
    })
    .collect()
}

pub(crate) fn fallback_schema(textclass: &str) -> LyxSchema {
    LyxSchema {
        textclass: textclass.to_string(),
        document_layouts: Vec::new(),
        inset_layouts: INSET_LAYOUTS
            .iter()
            .map(|layout| (*layout).to_string())
            .collect(),
        insets: INSET_CATALOG
            .iter()
            .map(|inset| SchemaInset {
                name: inset.name.to_string(),
                kind: inset.kind,
                subtypes: inset
                    .subtypes
                    .iter()
                    .map(|subtype| (*subtype).to_string())
                    .collect(),
            })
            .collect(),
        inline_properties: INLINE_PROPERTIES
            .iter()
            .map(|property| (*property).to_string())
            .collect(),
        heading_hierarchy: default_heading_hierarchy(),
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LayoutFont {
    pub color: Option<String>,
    pub shape: Option<String>,
    pub series: Option<String>,
    pub family: Option<String>,
    pub size: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LayoutHtml {
    pub html_tag: Option<String>,
    pub html_class: Option<String>,
    pub html_item: Option<String>,
    pub html_title: Option<bool>,
    pub category: Option<String>,
    pub toc_level: Option<i32>,
    pub label_type: Option<String>,
    pub label_string: Option<String>,
    pub label_counter: Option<String>,
    pub font: Option<LayoutFont>,
}

/// Work-area alignment, kept out of the public HTML/schema structures.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum LayoutAlignment {
    #[default]
    Block,
    Left,
    Right,
    Center,
    Layout,
}

impl LayoutAlignment {
    pub(crate) fn parse(value: &str) -> Option<Self> {
        match value.to_ascii_lowercase().as_str() {
            "block" => Some(Self::Block),
            "left" => Some(Self::Left),
            "right" => Some(Self::Right),
            "center" => Some(Self::Center),
            "layout" => Some(Self::Layout),
            _ => None,
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct LayoutRenderMetadata {
    pub html: HashMap<String, LayoutHtml>,
    pub alignments: HashMap<String, LayoutAlignment>,
    pub outline: OutlineLayout,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct OutlineLayout {
    pub loaded: bool,
    pub styles: HashMap<String, OutlineStyle>,
    pub style_order: Vec<String>,
    pub counters: HashMap<String, CounterLayout>,
    pub removed_counters: HashSet<String>,
    pub floats: HashMap<String, FloatLayout>,
    pub names: HashMap<String, String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct LayoutArgument {
    pub label: Option<String>,
    pub is_toc_caption: bool,
}

impl LayoutArgument {
    fn parse(lines: &[&str]) -> Self {
        let mut arg = Self::default();
        for (key, mut value) in layout_fields(lines) {
            if key.eq_ignore_ascii_case("IsTocCaption") {
                arg.is_toc_caption = layout_true(&value);
            } else if key.eq_ignore_ascii_case("LabelString") {
                // LyX removes translation context before InsetArgument
                // strips the accelerator (e.g. "Label[[Form]]|L").
                if value.contains("[[") {
                    let mut label = String::new();
                    let mut rest = value.as_str();
                    while let Some((head, context)) = rest.split_once("[[")
                        && let Some((_, tail)) = context.split_once("]]")
                    {
                        label.push_str(head);
                        rest = tail;
                    }
                    label.push_str(rest);
                    value = label;
                }
                if let Some(pos) = value.rfind('|').filter(|&pos| pos > 0) {
                    value.truncate(pos);
                }
                arg.label = Some(value);
            }
        }
        arg
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct OutlineStyle {
    pub level: Option<i32>,
    pub counter: Option<String>,
    pub label_template: Option<String>,
    pub arguments: HashMap<String, LayoutArgument>,
    pub add_to_toc: Option<String>,
    pub is_toc_caption: Option<bool>,
    pub latex_type: Option<String>,
    pub enumerate: bool,
    pub resume_counter: Option<bool>,
    pub step_parent_counter: Option<bool>,
    pub in_title: Option<bool>,
    pub in_toc: Option<bool>,
    pub pass_thru: Option<bool>,
    pub inset_counter: Option<String>,
}

impl OutlineLayout {
    pub(crate) fn is_enumeration(&self, name: &str) -> bool {
        self.styles
            .get(name)
            .map_or(name == "Enumerate", |style| style.enumerate)
    }

    pub(crate) fn is_environment(&self, name: &str) -> bool {
        self.styles
            .get(name)
            .and_then(|style| style.latex_type.as_deref())
            .map_or(
                matches!(name, "Enumerate" | "Itemize" | "Description" | "Labeling"),
                |kind| {
                    matches!(
                        kind,
                        "environment" | "bib_environment" | "item_environment" | "list_environment"
                    )
                },
            )
    }

    pub(crate) fn inset_style(&self, kind: &str) -> Option<&OutlineStyle> {
        self.styles.get(kind).or_else(|| {
            let (base, name) = kind.split_once(' ')?;
            self.styles.get(&format!("{base}:{name}"))
        })
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct CounterLayout {
    pub within: Option<String>,
    pub step_other: Option<String>,
    pub label: Option<String>,
    pub appendix_label: Option<String>,
    pub formats: CounterFormats,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct CounterFormats {
    pub pretty: String,
    pub by_prefix: HashMap<String, String>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct FloatLayout {
    pub gui_name: Option<String>,
    pub list_name: Option<String>,
    pub number_within: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct RawStyle {
    html: LayoutHtml,
    outline: OutlineStyle,
    alignment: LayoutAlignment,
}

#[derive(Clone, Debug, Default)]
struct ParsedLayout {
    default_style: Option<String>,
    style_order: Vec<String>,
    disallowed_insets: HashSet<String>,
    styles: HashMap<String, RawStyle>,
    inset_styles: HashMap<String, RawStyle>,
    outline: OutlineLayout,
}

fn split_layout_lines(text: &str) -> Vec<&str> {
    text.split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect()
}

fn parse_layout_file(
    file_path: &Path,
    search_paths: &[PathBuf],
    active_files: &mut HashSet<PathBuf>,
    parsed: &mut ParsedLayout,
    inputs: &mut Dependencies,
) -> Result<(), SchemaError> {
    let path = file_path
        .canonicalize()
        .unwrap_or_else(|_| file_path.to_path_buf());
    if !active_files.insert(path.clone()) {
        inputs.discard();
        return Ok(());
    }
    let text = match inputs.read(file_path) {
        Ok(text) => text,
        Err(TextReadError::NotUtf8) => {
            return Err(SchemaError {
                message: format!(
                    "File exists but is not valid UTF-8: {}",
                    file_path.display()
                ),
            });
        }
        Err(TextReadError::Io(error)) => {
            return Err(SchemaError {
                message: format!("Could not read {}: {error}", file_path.display()),
            });
        }
    };
    let result = parse_layout_text(&text, search_paths, active_files, parsed, inputs);
    active_files.remove(&path);
    result
}

fn parse_layout_text(
    text: &str,
    search_paths: &[PathBuf],
    active_files: &mut HashSet<PathBuf>,
    parsed: &mut ParsedLayout,
    inputs: &mut Dependencies,
) -> Result<(), SchemaError> {
    let lines = split_layout_lines(text);
    let mut i = 0;
    while i < lines.len() {
        let mut line = lines[i].trim().to_string();
        if line.starts_with('#') || line.is_empty() {
            i += 1;
            continue;
        }
        if let Some(comment_idx) = line.find('#') {
            line = line[..comment_idx].trim().to_string();
        }

        if let Some(rest) = strip_keyword_ci(&line, "DefaultStyle") {
            parsed.default_style = Some(layout_name(rest));
            i += 1;
            continue;
        }
        if let Some(rest) = strip_keyword(&line, "Style") {
            let name = layout_name(rest);
            parsed.default_style.get_or_insert_with(|| name.clone());
            let (style, end) = parse_style_body(&lines, i, &name, &parsed.styles);
            if !parsed.styles.contains_key(&name) {
                parsed.style_order.push(name.clone());
            }
            parsed.styles.insert(name, style);
            i = end + 1;
            continue;
        }

        if let Some(rest) = strip_keyword(&line, "NoStyle") {
            let name = layout_name(rest);
            if name != "Plain Layout"
                && parsed.default_style.as_ref() != Some(&name)
                && parsed.styles.remove(&name).is_some()
            {
                parsed.style_order.retain(|style| style != &name);
            }
            i += 1;
            continue;
        }

        if let Some(rest) = strip_keyword(&line, "InsetLayout") {
            let name = layout_name(rest);
            let (style, end) = parse_style_body(&lines, i, &name, &parsed.inset_styles);
            parsed.disallowed_insets.remove(&name);
            parsed.inset_styles.insert(name, style);
            i = end + 1;
            continue;
        }

        if let Some(rest) = strip_keyword(&line, "NoInsetLayout") {
            let name = layout_name(rest);
            parsed.inset_styles.remove(&name);
            parsed.disallowed_insets.insert(name);
            i += 1;
            continue;
        }

        if let Some(rest) = strip_keyword_ci(&line, "NoCounter") {
            let name = strip_wrapping_quotes(rest);
            remove_counter(&mut parsed.outline, name);
            i += 1;
            continue;
        }

        if let Some(rest) = strip_keyword_ci(&line, "Counter") {
            let end = skip_until(&lines, i, "End");
            let name = strip_wrapping_quotes(rest);
            parsed.outline.removed_counters.remove(&name);
            let entry = parsed.outline.counters.entry(name).or_default();
            for (key, value) in layout_fields(lines.get(i + 1..end).unwrap_or_default()) {
                match key.to_ascii_lowercase().as_str() {
                    "within" => entry.within = Some(value),
                    "stepothercounter" => entry.step_other = Some(value),
                    "prettyformat" => entry.formats.pretty = value,
                    "refformat" => {
                        if let Some((name, text)) = value.split_once(char::is_whitespace) {
                            entry
                                .formats
                                .by_prefix
                                .insert(strip_wrapping_quotes(name), strip_wrapping_quotes(text));
                        }
                    }
                    "labelstring" => {
                        entry.label = Some(value.clone());
                        entry.appendix_label = Some(value);
                    }
                    "labelstringappendix" => entry.appendix_label = Some(value),
                    _ => {}
                }
            }
            i = end + 1;
            continue;
        }

        if line.eq_ignore_ascii_case("Float") {
            let end = skip_until(&lines, i, "End");
            let mut name = None;
            let mut float = FloatLayout::default();
            for (key, value) in layout_fields(lines.get(i + 1..end).unwrap_or_default()) {
                match key.to_ascii_lowercase().as_str() {
                    "type" => name = Some(value),
                    "guiname" => float.gui_name = Some(value),
                    "listname" => float.list_name = Some(value),
                    "numberwithin" => float.number_within = Some(value),
                    _ => {}
                }
            }
            if let Some(name) = name {
                parsed.outline.removed_counters.remove(&name);
                let counter = parsed.outline.counters.entry(name.clone()).or_default();
                if float.number_within.is_some() {
                    counter.within.clone_from(&float.number_within);
                }
                merge_float(parsed.outline.floats.entry(name).or_default(), float);
            }
            i = end + 1;
            continue;
        }

        if let Some(rest) = strip_keyword_ci(&line, "OutlinerName")
            && let Some((key, name)) = rest.split_once(char::is_whitespace)
        {
            parsed
                .outline
                .names
                .insert(key.to_string(), strip_wrapping_quotes(name.trim()));
            i += 1;
            continue;
        }

        if let Some(rest) = strip_keyword(&line, "Input") {
            let mut inc_file = rest.trim().to_string();
            if !inc_file.ends_with(".inc") && !inc_file.ends_with(".layout") {
                inc_file.push_str(".inc");
            }
            if let Some(found) = inputs.find(&inc_file, search_paths) {
                parse_layout_file(&found, search_paths, active_files, parsed, inputs)?;
            }
        }

        i += 1;
    }

    Ok(())
}

fn strip_keyword<'a>(line: &'a str, keyword: &str) -> Option<&'a str> {
    let rest = line.strip_prefix(keyword)?;
    if rest.starts_with(char::is_whitespace) {
        Some(rest.trim_start())
    } else {
        None
    }
}

fn strip_keyword_ci<'a>(line: &'a str, keyword: &str) -> Option<&'a str> {
    if !line.get(..keyword.len())?.eq_ignore_ascii_case(keyword) {
        return None;
    }
    let rest = &line[keyword.len()..];
    if rest.starts_with(char::is_whitespace) {
        Some(rest.trim_start())
    } else {
        None
    }
}

/// LyX uses spaces in saved layout names even when the definition uses underscores.
fn layout_name(name: &str) -> String {
    let t = name.trim();
    let b = t.as_bytes();
    let name = if b.len() >= 2
        && ((b[0] == b'"' && b[b.len() - 1] == b'"') || (b[0] == b'\'' && b[b.len() - 1] == b'\''))
    {
        t[1..t.len() - 1].trim()
    } else {
        t
    };
    name.replace('_', " ")
}

fn layout_fields<'a>(lines: &[&'a str]) -> impl Iterator<Item = (&'a str, String)> {
    lines.iter().filter_map(|line| {
        let line = line.trim();
        let (key, value) = line.split_once(char::is_whitespace)?;
        Some((key, strip_wrapping_quotes(value.trim())))
    })
}

fn merge_float(previous: &mut FloatLayout, next: FloatLayout) {
    if next.gui_name.is_some() {
        previous.gui_name = next.gui_name;
    }
    if next.list_name.is_some() {
        previous.list_name = next.list_name;
    }
    if next.number_within.is_some() {
        previous.number_within = next.number_within;
    }
}

fn remove_counter(layout: &mut OutlineLayout, name: String) {
    layout.counters.remove(&name);
    for counter in layout.counters.values_mut() {
        if counter.within.as_deref() == Some(name.as_str()) {
            counter.within = Some(String::new());
        }
    }
    layout.removed_counters.insert(name);
}

fn merge_font(prev: Option<LayoutFont>, next: Option<LayoutFont>) -> Option<LayoutFont> {
    match (prev, next) {
        (None, n) => n,
        (p, None) => p,
        (Some(p), Some(n)) => Some(LayoutFont {
            color: n.color.or(p.color),
            shape: n.shape.or(p.shape),
            series: n.series.or(p.series),
            family: n.family.or(p.family),
            size: n.size.or(p.size),
        }),
    }
}

fn skip_until(lines: &[&str], start: usize, end_marker: &str) -> usize {
    let mut i = start;
    while i + 1 < lines.len() {
        i += 1;
        if lines[i].trim() == end_marker {
            break;
        }
    }
    i
}

fn first_token(s: &str) -> &str {
    s.split_whitespace().next().unwrap_or("")
}

fn strip_wrapping_quotes(s: &str) -> String {
    let t = s.trim();
    let mut out = t.to_string();
    if let Some(stripped) = out.strip_prefix('"') {
        out = stripped.to_string();
    }
    if let Some(stripped) = out.strip_suffix('"') {
        out = stripped.to_string();
    }
    out
}

fn layout_token(line: &str) -> Option<(&str, &str)> {
    let separator = |c: char| c.is_whitespace() || c == ',';
    let line = line.trim_start_matches(separator);
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    if let Some(quoted) = line.strip_prefix('"') {
        return Some(quoted.split_once('"').unwrap_or((quoted, "")));
    }
    let end = line.find(separator).unwrap_or(line.len());
    Some(line.split_at(end))
}

fn parse_style_body(
    lines: &[&str],
    start: usize,
    name: &str,
    styles: &HashMap<String, RawStyle>,
) -> (RawStyle, usize) {
    let mut style = styles.get(name).cloned().unwrap_or_default();
    let mut i = start;
    while i + 1 < lines.len() {
        i += 1;
        let body_line = lines[i].trim();
        if body_line == "Font" {
            let (font, end) = parse_font_body(lines, i);
            i = end;
            style.html.font = merge_font(style.html.font.clone(), Some(font));
            continue;
        }
        if body_line == "LabelFont" {
            i = skip_until(lines, i, "EndFont");
            continue;
        }
        if body_line == "Preamble" {
            i = skip_until(lines, i, "EndPreamble");
            continue;
        }
        if body_line == "HTMLStyle" {
            i = skip_until(lines, i, "EndHTMLStyle");
            continue;
        }
        if let Some(name) = strip_keyword_ci(body_line, "Argument") {
            let end = skip_until(lines, i, "EndArgument");
            let argument = LayoutArgument::parse(lines.get(i + 1..end).unwrap_or_default());
            style
                .outline
                .arguments
                .insert(strip_wrapping_quotes(name), argument);
            i = end;
            continue;
        }
        let mut tail = body_line;
        while let Some((key, rest)) = layout_token(tail) {
            if key.eq_ignore_ascii_case("End") {
                return (style, i);
            }
            let Some((value, remaining)) = layout_token(rest) else {
                break;
            };
            tail = remaining;
            match key.to_ascii_lowercase().as_str() {
                "htmltag" => style.html.html_tag = Some(value.to_string()),
                "htmlclass" => style.html.html_class = Some(value.to_string()),
                "htmlitem" => style.html.html_item = Some(value.to_string()),
                "htmltitle" => style.html.html_title = Some(value.eq_ignore_ascii_case("true")),
                "category" => style.html.category = Some(value.to_string()),
                "toclevel" => {
                    if let Ok(level) = value.parse() {
                        style.html.toc_level = Some(level);
                    }
                }
                "copystyle" => {
                    let source = layout_name(value);
                    if source != name
                        && let Some(base) = styles.get(&source)
                    {
                        style = base.clone();
                    }
                }
                "align" => {
                    if let Some(alignment) = LayoutAlignment::parse(value) {
                        style.alignment = alignment;
                    }
                }
                "labeltype" => style.html.label_type = Some(value.to_string()),
                "labelstring" => style.html.label_string = Some(value.to_string()),
                "labelcounter" => style.html.label_counter = Some(value.to_string()),
                "addtotoc" => style.outline.add_to_toc = Some(value.to_string()),
                "resetargs" if layout_true(value) => style.outline.arguments.clear(),
                "intoc" => style.outline.in_toc = Some(layout_true(value)),
                "istoccaption" => style.outline.is_toc_caption = Some(layout_true(value)),
                "latextype" => style.outline.latex_type = Some(value.to_ascii_lowercase()),
                "resumecounter" => style.outline.resume_counter = Some(layout_true(value)),
                "stepparentcounter" => style.outline.step_parent_counter = Some(layout_true(value)),
                "passthru" => style.outline.pass_thru = Some(layout_true(value)),
                "intitle" => style.outline.in_title = Some(layout_true(value)),
                "counter" => style.outline.inset_counter = Some(value.to_string()),
                _ => break,
            }
        }
    }
    (style, i)
}

fn layout_true(value: &str) -> bool {
    let token = first_token(value);
    token == "1" || token.eq_ignore_ascii_case("true")
}

fn parse_font_body(lines: &[&str], start: usize) -> (LayoutFont, usize) {
    let mut font = LayoutFont::default();
    let mut i = start;
    while i + 1 < lines.len() {
        i += 1;
        let mut body_line = lines[i].trim().to_string();
        if body_line == "EndFont" {
            break;
        }
        if body_line.starts_with('#') || body_line.is_empty() {
            continue;
        }
        if let Some(comment_idx) = body_line.find('#') {
            body_line = body_line[..comment_idx].trim().to_string();
        }
        if let Some(rest) = strip_keyword_ci(&body_line, "Color") {
            font.color = Some(first_token(rest).to_string());
            continue;
        }
        if let Some(rest) = strip_keyword_ci(&body_line, "Shape") {
            font.shape = Some(first_token(rest).to_string());
            continue;
        }
        if let Some(rest) = strip_keyword_ci(&body_line, "Series") {
            font.series = Some(first_token(rest).to_string());
            continue;
        }
        if let Some(rest) = strip_keyword_ci(&body_line, "Family") {
            font.family = Some(first_token(rest).to_string());
            continue;
        }
        if let Some(rest) = strip_keyword_ci(&body_line, "Size") {
            font.size = Some(first_token(rest).to_string());
            continue;
        }
    }
    (font, i)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LocalLayoutTexts {
    pub forced: Option<String>,
    pub normal: Option<String>,
}

fn layout_block_to_text(doc: &Document, block: NodeId) -> String {
    let mut lines = Vec::new();
    for &c in doc.children(block) {
        match doc.kind(c) {
            Syntax::Text(text) => lines.push(text.to_owned()),
            Syntax::Property { key, value } => match value {
                Some(v) if !v.is_empty() => lines.push(format!("\\{key} {v}")),
                _ => lines.push(format!("\\{key}")),
            },
            _ => {}
        }
    }
    lines.join("\n")
}

#[derive(PartialEq, Eq)]
pub struct DocumentLayoutContext {
    pub textclass: Option<String>,
    pub modules: Vec<String>,
    pub local: LocalLayoutTexts,
}

/// textclass, modules, and LocalLayout bodies from a parsed document.
pub fn extract_document_layout_context(ast: &Document) -> DocumentLayoutContext {
    let mut textclass = None;
    let mut modules = Vec::new();
    let mut local = LocalLayoutTexts::default();
    walk_layout_context(ast, ast.root(), &mut textclass, &mut modules, &mut local);
    DocumentLayoutContext {
        textclass,
        modules,
        local,
    }
}

fn walk_layout_context(
    ast: &Document,
    id: NodeId,
    textclass: &mut Option<String>,
    modules: &mut Vec<String>,
    local: &mut LocalLayoutTexts,
) {
    for &n in ast.children(id) {
        match ast.kind(n) {
            Syntax::Property {
                key: "textclass",
                value,
            } => {
                if textclass.is_none()
                    && let Some(v) = value
                    && !v.is_empty()
                {
                    *textclass = Some(v.to_owned());
                }
            }
            Syntax::Block { tag, .. } => match tag {
                "modules" => {
                    for &c in ast.children(n) {
                        if let Syntax::Text(text) = ast.kind(c) {
                            let name = text.trim();
                            if !name.is_empty() {
                                modules.push(name.to_string());
                            }
                        }
                    }
                }
                "forced_local_layout" => {
                    if local.forced.is_none() {
                        local.forced = Some(layout_block_to_text(ast, n));
                    }
                }
                "local_layout" => {
                    if local.normal.is_none() {
                        local.normal = Some(layout_block_to_text(ast, n));
                    }
                }
                "header" | "document" => {
                    walk_layout_context(ast, n, textclass, modules, local);
                }
                _ => {}
            },
            _ => {}
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct LayoutSearchOptions {
    pub overlay_layouts_dir: Option<PathBuf>,
    pub system_layouts_dir: Option<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayoutSearchResolved {
    pub system: PathBuf,
    pub user: Option<PathBuf>,
    pub overlay: Option<PathBuf>,
    pub search_paths: Vec<PathBuf>,
}

fn is_dir(p: &Path) -> bool {
    p.is_dir()
}

/// LyX user-dir layouts folder aligned with the install that owns `system_layouts_dir`.
pub fn get_lyx_user_layouts_dir(system_layouts_dir: Option<&Path>) -> Option<PathBuf> {
    let family = system_layouts_dir.and_then(version_family_from_system_layouts);
    let dotted = family.as_ref().and_then(|f| {
        if f.len() >= 2 {
            Some(format!("{}.{}", &f[..1], &f[1..]))
        } else {
            None
        }
    });

    if cfg!(windows) {
        let roaming = std::env::var("APPDATA").ok()?;
        let roaming = PathBuf::from(roaming);
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Some(ref fam) = family {
            candidates.push(roaming.join(format!("LyX{fam}")).join("layouts"));
        }
        if let Ok(rd) = fs::read_dir(&roaming) {
            for entry in rd.flatten() {
                if !entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                    continue;
                }
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if is_lyx_user_folder_name(&name) {
                    candidates.push(roaming.join(name.as_ref()).join("layouts"));
                }
            }
        }
        return candidates.into_iter().find(|c| is_dir(c));
    }

    if cfg!(target_os = "macos") {
        let home = std::env::var("HOME").ok()?;
        let home = PathBuf::from(home);
        let library = home.join("Library").join("Application Support");
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Some(ref d) = dotted {
            candidates.push(library.join(format!("LyX{d}")).join("layouts"));
        }
        if let Some(ref fam) = family {
            candidates.push(library.join(format!("LyX{fam}")).join("layouts"));
        }
        candidates.push(home.join(".lyx").join("layouts"));
        return candidates.into_iter().find(|c| is_dir(c));
    }

    let home = std::env::var("HOME").ok()?;
    let home = PathBuf::from(home);
    let mut candidates = vec![home.join(".lyx").join("layouts")];
    if let Some(ref d) = dotted {
        candidates.insert(0, home.join(format!(".lyx{d}")).join("layouts"));
    }
    candidates.into_iter().find(|c| is_dir(c))
}

fn is_lyx_user_folder_name(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("LyX") else {
        return false;
    };
    !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit())
}

fn version_family_from_system_layouts(system_layouts_dir: &Path) -> Option<String> {
    let norm = system_layouts_dir.to_string_lossy().replace('\\', "/");
    if let Some(fam) = capture_lyx_space_version(&norm) {
        return Some(fam);
    }
    capture_lyx_nospace_version(&norm)
}

fn find_ci_substr(hay: &str, needle: &str) -> Option<usize> {
    hay.to_ascii_lowercase().find(&needle.to_ascii_lowercase())
}

fn take_digits(s: &str) -> Option<(&str, &str)> {
    let n = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    if n == 0 {
        return None;
    }
    Some((&s[..n], &s[n..]))
}

fn capture_lyx_space_version(norm: &str) -> Option<String> {
    let mut start = 0;
    while let Some(rel) = find_ci_substr(&norm[start..], "lyx ") {
        let i = start + rel;
        let rest = &norm[i + 4..];
        if let Some((maj, rest2)) = take_digits(rest)
            && let Some(after_dot) = rest2.strip_prefix('.')
            && let Some((min, _)) = take_digits(after_dot)
        {
            return Some(format!("{maj}{min}"));
        }
        start = i + 1;
    }
    None
}

fn capture_lyx_nospace_version(norm: &str) -> Option<String> {
    let mut start = 0;
    while let Some(rel) = find_ci_substr(&norm[start..], "lyx") {
        let i = start + rel;
        let rest = &norm[i + 3..];
        if rest.starts_with(char::is_whitespace) {
            start = i + 1;
            continue;
        }
        if let Some((maj, rest2)) = take_digits(rest)
            && let Some(after_dot) = rest2.strip_prefix('.')
            && let Some((min, _)) = take_digits(after_dot)
        {
            return Some(format!("{maj}{min}"));
        }
        start = i + 1;
    }
    None
}

/// Search path order (LyX-like): config overlay, LyX user-dir, system install.
pub fn resolve_layout_search_paths(opts: &LayoutSearchOptions) -> LayoutSearchResolved {
    let system = match opts.system_layouts_dir.as_ref() {
        Some(p) if is_dir(p) => p.clone(),
        _ => get_default_layouts_dir(),
    };
    let user = get_lyx_user_layouts_dir(Some(&system));
    let overlay = opts
        .overlay_layouts_dir
        .as_ref()
        .filter(|p| is_dir(p))
        .cloned();
    let mut search_paths: Vec<PathBuf> = Vec::new();
    if let Some(ref o) = overlay {
        search_paths.push(o.clone());
    }
    if let Some(ref u) = user
        && Some(u) != overlay.as_ref()
        && u != &system
    {
        search_paths.push(u.clone());
    }
    if !search_paths.iter().any(|p| p == &system) {
        search_paths.push(system.clone());
    }
    LayoutSearchResolved {
        system,
        user,
        overlay,
        search_paths,
    }
}

/// First hit for `file_name` in ordered search paths (overlay → user → system).
pub fn find_layout_file(file_name: &str, search_paths: &[PathBuf]) -> Option<PathBuf> {
    Dependencies::default().find(file_name, search_paths)
}

fn load_parsed_for_class(
    main_layout_path: &Path,
    layouts_dir: &[PathBuf],
    modules: &[&str],
    local: Option<&LocalLayoutTexts>,
    inputs: &mut Dependencies,
) -> Result<ParsedLayout, SchemaError> {
    let mut active_files = HashSet::new();
    let mut parsed = ParsedLayout::default();
    parse_layout_file(
        main_layout_path,
        layouts_dir,
        &mut active_files,
        &mut parsed,
        inputs,
    )?;
    for name in modules {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some(module_path) = inputs.find(&format!("{trimmed}.module"), layouts_dir) else {
            continue;
        };
        parse_layout_file(
            &module_path,
            layouts_dir,
            &mut active_files,
            &mut parsed,
            inputs,
        )?;
    }
    merge_local_layouts(&mut parsed, local, layouts_dir, &mut active_files, inputs)?;
    Ok(parsed)
}

fn merge_local_layouts(
    parsed: &mut ParsedLayout,
    local: Option<&LocalLayoutTexts>,
    layouts_dir: &[PathBuf],
    active_files: &mut HashSet<PathBuf>,
    inputs: &mut Dependencies,
) -> Result<(), SchemaError> {
    if let Some(local) = local {
        for text in [local.forced.as_deref(), local.normal.as_deref()]
            .into_iter()
            .flatten()
        {
            if !text.trim().is_empty() {
                parse_layout_text(text, layouts_dir, active_files, parsed, inputs)?;
            }
        }
    }
    Ok(())
}

/// Renderer-private HTML keys, including any local styles in the document.
pub fn get_layout_html_for_class(
    textclass: &str,
    layouts_dir: &[PathBuf],
    modules: &[&str],
    local: Option<&LocalLayoutTexts>,
) -> HashMap<String, LayoutHtml> {
    get_layout_render_metadata(
        find_layout_file(&format!("{textclass}.layout"), layouts_dir).as_deref(),
        layouts_dir,
        modules,
        local,
        &mut Dependencies::default(),
    )
    .html
}

/// Load the existing class/module/local-layout chain once for Preview.
pub(crate) fn get_layout_render_metadata(
    main: Option<&Path>,
    layouts_dir: &[PathBuf],
    modules: &[&str],
    local: Option<&LocalLayoutTexts>,
    inputs: &mut Dependencies,
) -> LayoutRenderMetadata {
    if let Some(path) = main
        && let Ok(parsed) = load_parsed_for_class(path, layouts_dir, modules, local, inputs)
    {
        return render_metadata(parsed, true);
    }
    // An unavailable class still leaves us the document's own layout
    // declarations. Keep the built-in heading and counter fallbacks active.
    let mut parsed = ParsedLayout::default();
    if merge_local_layouts(&mut parsed, local, layouts_dir, &mut HashSet::new(), inputs).is_ok() {
        return render_metadata(parsed, false);
    }
    LayoutRenderMetadata::default()
}

pub(crate) fn get_outline_layout(
    textclass: &str,
    layouts_dir: &[PathBuf],
    modules: &[&str],
    local: &LocalLayoutTexts,
) -> OutlineLayout {
    get_layout_render_metadata(
        find_layout_file(&format!("{textclass}.layout"), layouts_dir).as_deref(),
        layouts_dir,
        modules,
        Some(local),
        &mut Dependencies::default(),
    )
    .outline
}

fn render_metadata(parsed: ParsedLayout, class_loaded: bool) -> LayoutRenderMetadata {
    let mut out = LayoutRenderMetadata {
        html: HashMap::new(),
        alignments: HashMap::new(),
        outline: parsed.outline,
    };
    out.outline.loaded = class_loaded;
    out.outline.style_order = parsed.style_order;
    let inset_styles = parsed
        .inset_styles
        .into_iter()
        .map(|(name, style)| (name, style, false));
    let paragraph_styles = parsed
        .styles
        .into_iter()
        .map(|(name, style)| (name, style, true));
    for (name, mut style, paragraph) in inset_styles.chain(paragraph_styles) {
        if paragraph {
            style.outline.level = style.html.toc_level;
            out.alignments.insert(name.clone(), style.alignment);
        }
        style.outline.counter = if style
            .html
            .label_type
            .as_deref()
            .is_some_and(|label| label.eq_ignore_ascii_case("no_label"))
        {
            Some(String::new())
        } else {
            style.html.label_counter.clone()
        };
        style.outline.enumerate = style
            .html
            .label_type
            .as_deref()
            .is_some_and(|label| label.eq_ignore_ascii_case("enumerate"));
        if paragraph
            && style
                .html
                .label_type
                .as_deref()
                .is_some_and(|v| v.eq_ignore_ascii_case("static"))
        {
            style.outline.label_template = style
                .html
                .label_string
                .as_ref()
                .filter(|s| s.contains('\\'))
                .cloned();
        }
        out.outline.styles.insert(name.clone(), style.outline);
        out.html.insert(name, style.html);
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchemaError {
    pub message: String,
}

impl fmt::Display for SchemaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for SchemaError {}

pub fn get_schema_for_class(
    textclass: &str,
    layouts_dir: &[PathBuf],
    modules: &[&str],
    local: Option<&LocalLayoutTexts>,
) -> Result<LyxSchema, SchemaError> {
    let Some(main) = find_layout_file(&format!("{textclass}.layout"), layouts_dir) else {
        let hint = layouts_dir
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join(", ");
        return Err(SchemaError {
            message: format!("Layout file not found for textclass '{textclass}' in: {hint}"),
        });
    };
    let parsed = load_parsed_for_class(
        &main,
        layouts_dir,
        modules,
        local,
        &mut Dependencies::default(),
    )?;

    let mut all_insets: HashSet<String> =
        INSET_CATALOG.iter().map(|e| e.name.to_string()).collect();
    for s in parsed.inset_styles.keys() {
        all_insets.insert(s.clone());
    }
    for s in &parsed.disallowed_insets {
        all_insets.remove(s);
    }

    let mut heading_hierarchy = Vec::new();
    for layout in &parsed.style_order {
        if let Some(toc_level) = parsed
            .styles
            .get(layout)
            .and_then(|style| style.html.toc_level)
        {
            heading_hierarchy.push(HeadingLevel {
                layout: layout.clone(),
                toc_level,
            });
        }
    }
    heading_hierarchy.sort_by_key(|h| h.toc_level);

    let catalog_by_name: HashMap<&str, &InsetMeta> =
        INSET_CATALOG.iter().map(|e| (e.name, e)).collect();
    let mut names: Vec<String> = all_insets.into_iter().collect();
    names.sort();
    let insets: Vec<SchemaInset> = names
        .into_iter()
        .map(|name| {
            if let Some(builtin) = catalog_by_name.get(name.as_str()) {
                SchemaInset {
                    name: builtin.name.to_string(),
                    kind: builtin.kind,
                    subtypes: builtin.subtypes.iter().map(|s| (*s).to_string()).collect(),
                }
            } else {
                SchemaInset {
                    name,
                    kind: InsetKind::Collapsible,
                    subtypes: Vec::new(),
                }
            }
        })
        .collect();

    let mut document_layouts = parsed.style_order;
    document_layouts.sort();

    Ok(LyxSchema {
        textclass: textclass.to_string(),
        document_layouts,
        inset_layouts: INSET_LAYOUTS.iter().map(|s| (*s).to_string()).collect(),
        insets,
        inline_properties: INLINE_PROPERTIES.iter().map(|s| (*s).to_string()).collect(),
        heading_hierarchy,
    })
}

fn parse_dotted_version(s: &str) -> Option<Vec<u32>> {
    if s.is_empty() {
        return None;
    }
    let mut parts = Vec::new();
    for p in s.split('.') {
        if p.is_empty() || !p.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
        parts.push(p.parse().ok()?);
    }
    Some(parts)
}

fn cmp_version_desc(a: &[u32], b: &[u32]) -> std::cmp::Ordering {
    let n = a.len().max(b.len());
    for i in 0..n {
        let va = a.get(i).copied().unwrap_or(0);
        let vb = b.get(i).copied().unwrap_or(0);
        if va != vb {
            return vb.cmp(&va);
        }
    }
    std::cmp::Ordering::Equal
}

fn lyx_windows_install_version(name: &str) -> Option<Vec<u32>> {
    let rest = name.strip_prefix("LyX ")?;
    parse_dotted_version(rest)
}

fn lyx_darwin_app_version(name: &str) -> Option<Vec<u32>> {
    let rest = name.strip_prefix("LyX")?;
    let rest = rest.strip_suffix(".app")?;
    parse_dotted_version(rest)
}

/// Scan installed LyX versions for the layouts directory.
pub fn get_default_layouts_dir() -> PathBuf {
    if cfg!(windows) {
        let mut bases: Vec<PathBuf> = Vec::new();
        if let Ok(pf) = std::env::var("PROGRAMFILES") {
            bases.push(PathBuf::from(pf));
        }
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            bases.push(PathBuf::from(local).join("Programs"));
        }

        let mut candidates: Vec<(Vec<u32>, PathBuf)> = Vec::new();
        for base in &bases {
            let Ok(rd) = fs::read_dir(base) else {
                continue;
            };
            for entry in rd.flatten() {
                if !entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                    continue;
                }
                let name = entry.file_name();
                let name = name.to_string_lossy();
                let Some(version) = lyx_windows_install_version(&name) else {
                    continue;
                };
                let layouts_dir = base.join(name.as_ref()).join("Resources").join("layouts");
                if layouts_dir.is_dir() {
                    candidates.push((version, layouts_dir));
                }
            }
        }

        candidates.sort_by(|a, b| cmp_version_desc(&a.0, &b.0));
        if let Some((_, dir)) = candidates.into_iter().next() {
            return dir;
        }

        let fallbacks = [
            PathBuf::from(std::env::var("LOCALAPPDATA").unwrap_or_default())
                .join("Programs")
                .join("LyX 2.5")
                .join("Resources")
                .join("layouts"),
            PathBuf::from(r"C:\Program Files\LyX 2.5\Resources\layouts"),
        ];
        return fallbacks
            .into_iter()
            .find(|f| f.is_dir())
            .unwrap_or_else(|| PathBuf::from(r"C:\Program Files\LyX 2.5\Resources\layouts"));
    }

    if cfg!(target_os = "macos") {
        let apps = PathBuf::from("/Applications");
        let mut candidates: Vec<(Vec<u32>, PathBuf)> = Vec::new();
        if let Ok(rd) = fs::read_dir(&apps) {
            for entry in rd.flatten() {
                if !entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                    continue;
                }
                let name = entry.file_name();
                let name = name.to_string_lossy();
                let Some(version) = lyx_darwin_app_version(&name) else {
                    continue;
                };
                let layouts_dir = apps
                    .join(name.as_ref())
                    .join("Contents")
                    .join("Resources")
                    .join("layouts");
                if layouts_dir.is_dir() {
                    candidates.push((version, layouts_dir));
                }
            }
        }
        candidates.sort_by(|a, b| cmp_version_desc(&a.0, &b.0));
        if let Some((_, dir)) = candidates.into_iter().next() {
            return dir;
        }
        return PathBuf::from("/Applications/LyX.app/Contents/Resources/layouts");
    }

    let linux_paths = [
        PathBuf::from("/usr/share/lyx/layouts"),
        PathBuf::from("/usr/local/share/lyx/layouts"),
    ];
    linux_paths
        .into_iter()
        .find(|p| p.is_dir())
        .unwrap_or_else(|| PathBuf::from("/usr/share/lyx/layouts"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(prefix: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!(
            "lq_schema_{prefix}_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn style_merge_copy_quoted_names_and_overlay_input() {
        let system = temp_dir("sys");
        let overlay = temp_dir("ovl");
        fs::write(
            system.join("stdclass.inc"),
            [
                "Style Section",
                "HTMLTag               h2",
                "TocLevel              1",
                "End",
                "Style Labeling",
                "HTMLTag               ol",
                "End",
                "Style Quote",
                "HTMLTag               blockquote",
                "End",
            ]
            .join("\n"),
        )
        .unwrap();
        fs::write(
            overlay.join("article.layout"),
            [
                "Input stdclass.inc",
                "Style OverlayProbe",
                "HTMLTag               div",
                "Category             FrontMatter",
                "End",
                "Style Labeling",
                "Category             List",
                "End",
                "Style Quotation",
                "CopyStyle             Quote",
                "End",
                "Style \"Left Header\"",
                "Category             Header/Footer",
                "End",
                "Style Center Footer",
                "CopyStyle             \"Left Header\"",
                "End",
                "InsetLayout Flex:Emph",
                "HTMLTag               em",
                "End",
            ]
            .join("\n"),
        )
        .unwrap();

        let search = vec![overlay.clone(), system.clone()];
        let html = get_layout_html_for_class("article", &search, &[], None);
        assert_eq!(
            html.get("OverlayProbe").and_then(|h| h.html_tag.as_deref()),
            Some("div")
        );
        assert_eq!(
            html.get("Section").and_then(|h| h.html_tag.as_deref()),
            Some("h2")
        );
        assert_eq!(html.get("Section").and_then(|h| h.toc_level), Some(1));
        assert_eq!(
            html.get("Labeling").and_then(|h| h.html_tag.as_deref()),
            Some("ol"),
            "later Style Labeling must merge, not replace"
        );
        assert_eq!(
            html.get("Labeling").and_then(|h| h.category.as_deref()),
            Some("List")
        );
        assert_eq!(
            html.get("Quotation").and_then(|h| h.html_tag.as_deref()),
            Some("blockquote")
        );
        assert_eq!(
            html.get("Left Header").and_then(|h| h.category.as_deref()),
            Some("Header/Footer")
        );
        assert_eq!(
            html.get("Center Footer")
                .and_then(|h| h.category.as_deref()),
            Some("Header/Footer")
        );
        assert!(!html.contains_key("\"Left Header\""));
        assert_eq!(
            html.get("Flex:Emph").and_then(|h| h.html_tag.as_deref()),
            Some("em")
        );

        let schema = get_schema_for_class(
            "article",
            &search,
            &[],
            Some(&LocalLayoutTexts {
                normal: Some("Style LocalOnly\nHTMLTag div\nEnd\n".into()),
                forced: None,
            }),
        )
        .unwrap();
        assert!(schema.document_layouts.iter().any(|s| s == "LocalOnly"));
        assert!(schema.document_layouts.iter().any(|s| s == "Section"));
        assert!(schema.insets.iter().any(|e| e.name == "Flex:Emph"));

        let missing = get_layout_html_for_class(
            "article",
            &[PathBuf::from("Z:\\lq-no-such-layouts")],
            &[],
            None,
        );
        assert!(missing.is_empty());
        assert!(get_schema_for_class("nope", &search, &[], None).is_err());

        let _ = fs::remove_dir_all(&system);
        let _ = fs::remove_dir_all(&overlay);
    }
}
