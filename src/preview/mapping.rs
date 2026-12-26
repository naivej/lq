//! Query-order mapping tokens (DL135).

use super::{FlowItem, ForeignInclude, LiveDiagnostic, RenderCtx, escape_live_html};
use crate::address::{QueryIndex, node_selector};
use crate::ast::{Document, NodeId, NodeKind};
use crate::text_utils::{header_value, special_char_spans};

pub(crate) fn inset_kind(ast: &Document, block: NodeId) -> String {
    crate::text_utils::inset_args(ast, block)
        .unwrap_or("")
        .to_owned()
}

fn active_query_index<'a>(ctx: &'a RenderCtx<'_>) -> &'a QueryIndex {
    match &ctx.foreign {
        Some(ForeignInclude { source, .. }) => source.addresses(),
        None => &ctx.query_index,
    }
}

/// A deeper block changes indentation within one text. Each inset starts
/// its own text, so its last paragraph cannot join the enclosing one.
pub(super) fn has_following_paragraph(ctx: &RenderCtx<'_>, layout: NodeId) -> bool {
    fn last_layout(doc: &Document, container: NodeId) -> Option<NodeId> {
        doc.node(container)
            .children
            .iter()
            .rev()
            .find_map(|&id| match &doc.node(id).kind {
                NodeKind::Block { tag, .. } if tag == "layout" => Some(id),
                NodeKind::Block { tag, .. } if tag == "deeper" => last_layout(doc, id),
                _ => None,
            })
    }
    let doc = ctx.doc();
    active_query_index(ctx)
        .ancestors(layout)
        .find(|&id| !matches!(&doc.node(id).kind, NodeKind::Block { tag, .. } if tag == "deeper"))
        .and_then(|container| last_layout(doc, container))
        .is_some_and(|last| last != layout)
}

#[derive(Clone)]
pub(crate) struct TokenOwner {
    pub selector: String,
    pub node: Option<NodeId>,
}

impl TokenOwner {
    pub(crate) fn fallback(selector: &str) -> Self {
        Self {
            selector: selector.into(),
            node: None,
        }
    }
}

pub(crate) fn token_owner(ctx: &RenderCtx<'_>, node: NodeId) -> TokenOwner {
    TokenOwner {
        selector: node_selector(ctx.doc(), node, active_query_index(ctx)),
        node: Some(node),
    }
}

pub(crate) fn emit_token(ctx: &mut RenderCtx<'_>, id: &str, owner: &TokenOwner) {
    let line = owner.node.and_then(|node| ctx.source_line(node));
    ctx.tokens.push(
        id,
        &owner.selector,
        line,
        ctx.foreign.as_ref().map(|f| f.origin.clone()),
    );
}

pub(crate) fn take_owner_id(ctx: &mut RenderCtx<'_>, existing: Option<&str>) -> String {
    // Explicit IDs come from xml_id (no hyphens), sec-* or eq-*.
    // Monotone tok-* and change-* sequences cannot collide with them.
    if let Some(existing) = existing
        && ctx.named_ids.insert(existing.to_owned())
    {
        return existing.to_owned();
    }
    ctx.tok_seq += 1;
    format!("tok-{}", ctx.tok_seq)
}

pub(crate) fn mapping_attrs(id: &str) -> String {
    format!(
        " id=\"{}\" data-ref=\"{}\"",
        escape_live_html(id),
        escape_live_html(id)
    )
}

pub(crate) fn with_layout<T>(
    ctx: &mut RenderCtx<'_>,
    item: &FlowItem,
    f: impl FnOnce(&mut RenderCtx<'_>, &TokenOwner) -> T,
) -> T {
    let owner = token_owner(ctx, item.node);
    let previous = ctx.current_layout.replace(owner.clone());
    let out = f(ctx, &owner);
    ctx.current_layout = previous;
    out
}

pub(crate) fn warn_once(ctx: &mut RenderCtx<'_>, message: &str) {
    if !ctx.warnings.iter().any(|w| w == message) {
        ctx.warnings.push(message.to_string());
    }
}

pub(crate) fn diagnostic(ctx: &mut RenderCtx<'_>, code: &str, message: &str) {
    if !ctx
        .diagnostics
        .iter()
        .any(|d| d.code == code && d.message == message)
    {
        ctx.diagnostics.push(LiveDiagnostic {
            code: code.to_string(),
            message: message.to_string(),
        });
    }
}

pub(crate) fn layout_slug(name: &str) -> String {
    let slug: String = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    let slug = slug.trim_matches('_').to_string();
    if slug.is_empty() {
        "standard".into()
    } else {
        slug
    }
}

pub(crate) fn flex_native_class(kind_or_name: &str) -> String {
    let name = if let Some(rest) = kind_or_name.strip_prefix("Flex ") {
        rest.trim()
    } else if let Some(rest) = kind_or_name.strip_prefix("Flex:") {
        rest.trim()
    } else {
        kind_or_name
    };
    let mut slug = name
        .replace(['(', ')'], "_")
        .replace('.', "_")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join("_");
    while slug.contains("__") {
        slug = slug.replace("__", "_");
    }
    let slug = slug.trim_matches('_').to_lowercase();
    format!("flex_{slug}")
}

pub(crate) fn xml_id(name: &str) -> String {
    name.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect()
}

/// Inset parameters and paragraph text use the same CST node. A paragraph
/// can start with any parameter name (for example, "range of values").
pub(crate) fn is_paragraph(ast: &Document, id: NodeId) -> bool {
    matches!(&ast.node(id).kind, NodeKind::Block {tag, ..} if tag == "layout")
}

const SPECIAL_CHAR: &[(&str, &str)] = &[
    ("LyX", "LyX"),
    ("TeX", "TeX"),
    ("LaTeX", "LaTeX"),
    ("LaTeX2e", "LaTeX2ε"),
    ("lyx", "lyx"),
    ("tex", "tex"),
    ("latex", "latex"),
    ("ldots", "…"),
    ("dots", "…"),
    ("endash", "–"),
    ("emdash", "—"),
    ("slash", "/"),
    ("breakableslash", "\u{2044}"),
    ("hyphenation", "\u{00ad}"),
    ("softhyphen", "\u{00ad}"),
    ("noboundry", ""),
    ("noboundary", ""),
    ("allowbreak", "\u{200b}"),
    ("ligaturebreak", "\u{200c}"),
    ("endofsentence", "."),
    ("menuseparator", "\u{21d2}"),
    ("menu-separator", "\u{21d2}"),
    ("nobreakdash", "\u{2011}"),
];

pub(crate) fn special_char(name: &str) -> &str {
    SPECIAL_CHAR
        .iter()
        .find(|(k, _)| *k == name)
        .map_or(name, |(_, v)| *v)
}

pub(crate) fn expand_special_in_text(text: &str) -> String {
    let mut out = String::new();
    let mut last = 0;
    for (start, end, name) in special_char_spans(text) {
        out.push_str(&text[last..start]);
        out.push_str(special_char(name));
        last = end;
    }
    out.push_str(&text[last..]);
    out
}

pub(crate) fn is_omitted_inset_kind(kind: &str) -> bool {
    kind == "ERT"
        || kind == "Index"
        || kind.starts_with("Index ")
        || kind.starts_with("IndexMacro")
        || kind == "Nomenclature"
        || kind.starts_with("Nomenclature ")
        || kind == "Argument"
        || kind.starts_with("Argument ")
        || kind.starts_with("CommandInset label")
        || kind == "FormulaMacro"
        || kind.starts_with("FormulaMacro")
        || kind == "Phantom"
        || kind.starts_with("Phantom ")
}

pub(crate) fn css_lyx_color(name: &str) -> String {
    let lower = name.trim().to_ascii_lowercase();
    let key = lower
        .strip_prefix("svg:")
        .or_else(|| lower.strip_prefix("dvips:"))
        .unwrap_or(&lower);
    match key {
        "red" => "red".into(),
        "green" => "green".into(),
        "blue" => "blue".into(),
        "cyan" => "cyan".into(),
        "magenta" => "magenta".into(),
        "yellow" => "yellow".into(),
        "black" => "black".into(),
        "white" => "white".into(),
        "brown" => "brown".into(),
        "gray" | "grey" => "gray".into(),
        "darkgray" => "#404040".into(),
        "lightgray" => "#c0c0c0".into(),
        "lime" => "lime".into(),
        "olive" => "olive".into(),
        "orange" => "orange".into(),
        "pink" => "pink".into(),
        "purple" => "purple".into(),
        "teal" => "teal".into(),
        "violet" => "violet".into(),
        "darkred" => "#8b0000".into(),
        "darkgreen" => "#008000".into(),
        "darkblue" => "#00008b".into(),
        other => other.to_string(),
    }
}

pub(crate) fn html_lang_from_lyx(name: &str) -> String {
    let key = name.trim().to_ascii_lowercase();
    match key.as_str() {
        "english" => "en".into(),
        "american" => "en-US".into(),
        "british" => "en-GB".into(),
        "australian" => "en-AU".into(),
        "canadian" => "en-CA".into(),
        "german" | "ngerman" => "de".into(),
        "austrian" | "naustrian" => "de-AT".into(),
        "french" | "francais" => "fr".into(),
        "spanish" => "es".into(),
        "italian" => "it".into(),
        "dutch" => "nl".into(),
        "portuguese" => "pt".into(),
        "brazilian" => "pt-BR".into(),
        "russian" => "ru".into(),
        "polish" => "pl".into(),
        "czech" => "cs".into(),
        "slovak" => "sk".into(),
        "hungarian" => "hu".into(),
        "swedish" => "sv".into(),
        "danish" => "da".into(),
        "finnish" => "fi".into(),
        "norwegian" | "norsk" => "no".into(),
        "nynorsk" => "nn".into(),
        "greek" => "el".into(),
        "hebrew" => "he".into(),
        "arabic" => "ar".into(),
        "chinese" => "zh".into(),
        "japanese" => "ja".into(),
        "korean" => "ko".into(),
        "turkish" => "tr".into(),
        "latin" => "la".into(),
        _ => key,
    }
}

pub(crate) fn font_size_css(size: &str) -> Option<&'static str> {
    Some(match size {
        "tiny" | "scriptsize" | "footnotesize" => "x-small",
        "small" => "small",
        "large" => "large",
        "larger" | "largest" => "x-large",
        "huge" | "huger" => "xx-large",
        "increase" => "larger",
        "decrease" => "smaller",
        _ => return None,
    })
}

pub(crate) const SKIP_LAYOUT_PROPS: &[&str] = &[
    "align",
    "noindent",
    "indent",
    "start_of_appendix",
    "leftindent",
    "paragraph_spacing",
    "labelwidthstring",
    "labeling_width",
];

pub(crate) const AUTHOR_COLOR_COUNT: u32 = 8;

pub(crate) const TITLE_MARKS: &[&str] = &["*", "†", "‡", "§", "¶", "‖", "**", "††"];

pub(crate) fn find_property(ast: &Document, block: NodeId, key: &str) -> Option<String> {
    for &child in &ast.node(block).children {
        match &ast.node(child).kind {
            NodeKind::Property { key: k, value } if k == key => {
                return value.clone();
            }
            NodeKind::Text { text } => {
                if let Some(v) = property_from_text(text, key) {
                    return Some(v);
                }
            }
            NodeKind::Block { .. } => {
                if let Some(inner) = find_property(ast, child, key) {
                    return Some(inner);
                }
            }
            _ => {}
        }
    }
    None
}

/// LyX default is indent (`BufferParams::ParagraphIndentSeparation`).
pub(crate) fn document_par_indent(ast: &Document) -> bool {
    !matches!(
        header_value(ast, "paragraph_separation"),
        Some(v) if v.eq_ignore_ascii_case("skip")
    )
}

/// Stock LyX enables screen justification; a document can explicitly disable it.
pub(crate) fn document_justified(ast: &Document) -> bool {
    matches!(
        header_value(ast, "justification"),
        None | Some("default" | "true")
    )
}

/// These two settings follow the active file through a nested Include.
/// Paragraph separation and justification belong to the master document.
#[derive(Clone, Copy)]
pub(super) struct FileSettings {
    rtl: bool,
    pub formatted_refs: bool,
}

impl FileSettings {
    pub fn read(ast: &Document) -> Self {
        Self {
            rtl: header_value(ast, "language").is_some_and(is_rtl),
            formatted_refs: header_value(ast, "use_formatted_ref")
                .is_some_and(crate::text_utils::lyx_bool),
        }
    }
}

/// Paragraph::getParLanguage uses the first character's font language.
pub(crate) fn paragraph_is_rtl(ctx: &RenderCtx<'_>, node: NodeId) -> bool {
    let ast = ctx.doc();
    let default = ctx.settings().rtl;
    let mut rtl = default;
    for &child in &ast.node(node).children {
        match &ast.node(child).kind {
            NodeKind::Property {
                key,
                value: Some(value),
            } if key == "lang" => {
                rtl = if value == "default" {
                    default
                } else {
                    is_rtl(value)
                };
            }
            NodeKind::Text { text } if !text.is_empty() => break,
            NodeKind::Block { tag, .. } if tag == "inset" => break,
            _ => {}
        }
    }
    rtl
}

fn is_rtl(language: &str) -> bool {
    // RTL languages in official LyX 2.5.1's lib/languages; arabic is a legacy alias.
    matches!(
        language,
        "arabic"
            | "arabic_arabi"
            | "arabic_arabtex"
            | "farsi"
            | "hebrew"
            | "nko"
            | "syriac"
            | "urdu"
            | "uyghur"
    )
}

/// Custom `\paragraph_indentation` length, if not `default`.
pub(crate) fn document_par_indent_css(ast: &Document) -> Option<&str> {
    let v = header_value(ast, "paragraph_indentation")?;
    let v = v.trim();
    if v.is_empty() || v.eq_ignore_ascii_case("default") {
        return None;
    }
    Some(v)
}

fn property_from_text(text: &str, key: &str) -> Option<String> {
    for line in text.split('\n') {
        let t = line.trim_start();
        if let Some(rest) = t.strip_prefix(key)
            && rest.starts_with(|c: char| c.is_whitespace())
        {
            let mut v = rest.trim_start();
            if let Some(stripped) = v.strip_prefix('"') {
                v = stripped;
            }
            let v = v.split('\n').next().unwrap_or(v);
            let v = v.trim_end_matches('"').trim();
            if !v.is_empty() {
                return Some(v.to_string());
            }
        }
    }
    None
}

#[allow(clippy::type_complexity)] // Deno collectBlocks skip predicate
pub(crate) fn collect_blocks(
    ast: &Document,
    root: NodeId,
    pred: impl Fn(&Document, NodeId) -> bool,
    skip: Option<&dyn Fn(&Document, NodeId) -> bool>,
) -> Vec<NodeId> {
    let mut out = Vec::new();
    collect_blocks_into(ast, root, &pred, skip, &mut out);
    out
}

#[allow(clippy::type_complexity)] // Deno collectBlocks skip predicate
fn collect_blocks_into(
    ast: &Document,
    id: NodeId,
    pred: &impl Fn(&Document, NodeId) -> bool,
    skip: Option<&dyn Fn(&Document, NodeId) -> bool>,
    out: &mut Vec<NodeId>,
) {
    for &c in &ast.node(id).children {
        if !matches!(&ast.node(c).kind, NodeKind::Block { .. }) {
            continue;
        }
        if skip.is_some_and(|s| s(ast, c)) {
            continue;
        }
        if pred(ast, c) {
            out.push(c);
        } else {
            collect_blocks_into(ast, c, pred, skip, out);
        }
    }
}

pub(crate) fn nomencl_text(ast: &Document, block: NodeId) -> String {
    let mut out = String::new();
    nomencl_walk(ast, block, &mut out);
    collapse_ws(&out)
}

fn nomencl_walk(ast: &Document, id: NodeId, out: &mut String) {
    for &c in &ast.node(id).children {
        match &ast.node(c).kind {
            NodeKind::Text { text } => {
                if is_paragraph(ast, id) {
                    out.push_str(text);
                }
            }
            NodeKind::Block { tag, .. } if tag != "inset" => nomencl_walk(ast, c, out),
            _ => {}
        }
    }
}

fn collapse_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(crate) fn argument_text(ast: &Document, block: NodeId, name: &str) -> String {
    fn find(ast: &Document, block: NodeId, name: &str) -> Option<NodeId> {
        ast.node(block).children.iter().find_map(|&id| {
            match &ast.node(id).kind {
                // Arguments in a nested inset belong to that inset. A
                // nomenclature sort key is never the heading's short title.
                NodeKind::Block { tag, args, .. } if tag == "inset" => {
                    (args.as_deref()?.trim().strip_prefix("Argument ") == Some(name)).then_some(id)
                }
                NodeKind::Block { .. } => find(ast, id, name),
                _ => None,
            }
        })
    }
    find(ast, block, name)
        .map(|id| nomencl_text(ast, id))
        .unwrap_or_default()
}
