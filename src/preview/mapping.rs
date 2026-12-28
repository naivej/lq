//! Query-order mapping tokens (DL135).

use super::quotes::Language;
use super::tokens::OwnerId;
use super::{FlowItem, ForeignInclude, RenderCtx, escape_live_html};
use crate::address::{QueryIndex, Selector};
use crate::ast::{Document, NodeId, Syntax};
use crate::text_utils::header_value;
use std::borrow::Cow;

pub(crate) fn inset_kind(ast: &Document, block: NodeId) -> String {
    crate::text_utils::inset_args(ast, block)
        .unwrap_or("")
        .to_owned()
}

pub(super) fn active_query_index<'a>(ctx: &'a RenderCtx<'_>) -> &'a QueryIndex {
    match &ctx.foreign {
        Some(ForeignInclude { source, .. }) => source.addresses(),
        None => &ctx.query_index,
    }
}

/// A deeper block changes indentation within one text. Each inset starts
/// its own text, so its last paragraph cannot join the enclosing one.
pub(super) fn has_following_paragraph(ctx: &RenderCtx<'_>, layout: NodeId) -> bool {
    fn last_layout(doc: &Document, container: NodeId) -> Option<NodeId> {
        doc.children(container)
            .iter()
            .rev()
            .find_map(|&id| match doc.kind(id) {
                Syntax::Block { tag: "layout", .. } => Some(id),
                Syntax::Block { tag: "deeper", .. } => last_layout(doc, id),
                _ => None,
            })
    }
    let doc = ctx.doc();
    active_query_index(ctx)
        .ancestors(layout)
        .find(|&id| !matches!(doc.kind(id), Syntax::Block { tag: "deeper", .. }))
        .and_then(|container| last_layout(doc, container))
        .is_some_and(|last| last != layout)
}

#[derive(Clone)]
pub(crate) struct TokenOwner {
    pub selector: Selector,
    pub node: Option<NodeId>,
}

impl TokenOwner {
    pub(crate) fn fallback(selector: &str) -> Self {
        Self {
            selector: Selector::literal(selector),
            node: None,
        }
    }

    /// A table cell and its first paragraph share this address even
    /// though they have separate elements and IDs.
    pub(super) fn with_layout<T>(
        &self,
        ctx: &mut RenderCtx<'_>,
        item: &FlowItem,
        f: impl FnOnce(&mut RenderCtx<'_>, &TokenOwner) -> T,
    ) -> T {
        debug_assert_eq!(self.node, Some(item.node));
        let previous = ctx.current_layout.replace(self.clone());
        let previous_title = ctx.in_title;
        ctx.in_title |= item.style.in_title;
        let out = f(ctx, self);
        ctx.in_title = previous_title;
        ctx.current_layout = previous;
        out
    }

    /// Assign the DOM identity and publish its saved location together.
    /// An occupied heading slug falls back to the ordinary token sequence.
    pub(super) fn claim(&self, ctx: &mut RenderCtx<'_>, preferred: Option<&str>) -> OwnerId {
        let id = take_owner_id(ctx, preferred);
        self.record(ctx, &id);
        id
    }

    pub(super) fn record(&self, ctx: &mut RenderCtx<'_>, id: &OwnerId) {
        let line = self.node.and_then(|node| ctx.source_line(node));
        ctx.tokens.push(
            id.clone(),
            self.selector.clone(),
            line,
            ctx.foreign.as_ref().map(|f| f.origin.clone()),
        );
    }
}

pub(crate) fn token_owner(ctx: &mut RenderCtx<'_>, node: NodeId) -> TokenOwner {
    let (doc, index) = match &ctx.foreign {
        Some(file) => (&file.source.doc, file.source.addresses()),
        None => (ctx.ast, &ctx.query_index),
    };
    TokenOwner {
        selector: ctx.addresses.address(doc, node, index),
        node: Some(node),
    }
}

pub(super) fn take_owner_id(ctx: &mut RenderCtx<'_>, existing: Option<&str>) -> OwnerId {
    // Explicit IDs come from xml_id (no hyphens), sec-* or eq-*.
    // Monotone tok-* and change-* sequences cannot collide with them.
    if let Some(existing) = existing
        && ctx.named_ids.insert(existing.to_owned())
    {
        return OwnerId::Named(existing.into());
    }
    ctx.tok_seq += 1;
    OwnerId::Token(ctx.tok_seq)
}

impl OwnerId {
    pub(super) fn attrs(&self) -> impl std::fmt::Display + '_ {
        Attributes(self, false)
    }

    /// In an owners-1 page a Standard paragraph or a numbered change
    /// already carries its exact mapping in the generated DOM id.
    pub(super) fn paragraph_attrs(&self, compact: bool) -> impl std::fmt::Display + '_ {
        Attributes(self, compact)
    }
}

struct Attributes<'a>(&'a OwnerId, bool);

impl std::fmt::Display for Attributes<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.0 {
            OwnerId::Named(name) => {
                let escaped = escape_live_html(name);
                write!(out, r#" id="{escaped}" data-ref="{escaped}""#)
            }
            id if self.1 => write!(out, r#" id="{id}""#),
            id => write!(out, r#" id="{id}" data-ref="{id}""#),
        }
    }
}

pub(crate) fn with_layout<T>(
    ctx: &mut RenderCtx<'_>,
    item: &FlowItem,
    f: impl FnOnce(&mut RenderCtx<'_>, &TokenOwner) -> T,
) -> T {
    let owner = token_owner(ctx, item.node);
    owner.with_layout(ctx, item, f)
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
    matches!(ast.kind(id), Syntax::Block { tag: "layout", .. })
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

// The spelling in a saved file is usually already the normalized value.
// Let nested font runs refer to that spelling for their entire lifetime.
fn lowercase(s: &str) -> Cow<'_, str> {
    if s.as_bytes().iter().any(u8::is_ascii_uppercase) {
        s.to_ascii_lowercase().into()
    } else {
        s.into()
    }
}

pub(crate) fn css_lyx_color(name: &str) -> Cow<'_, str> {
    let name = name.trim();
    let lower = lowercase(match name.split_once(':') {
        Some((palette, key))
            if palette.eq_ignore_ascii_case("svg") || palette.eq_ignore_ascii_case("dvips") =>
        {
            key
        }
        _ => name,
    });
    match lower.as_ref() {
        "grey" => "gray".into(),
        "darkgray" => "#404040".into(),
        "lightgray" => "#c0c0c0".into(),
        "darkred" => "#8b0000".into(),
        "darkgreen" => "#008000".into(),
        "darkblue" => "#00008b".into(),
        _ => lower,
    }
}

pub(crate) fn html_lang_from_lyx(name: &str) -> Cow<'_, str> {
    let key = lowercase(name.trim());
    match key.as_ref() {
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
    // The webview defines LyX's screen scale. Keep CSS keyword fallbacks
    // for readers of the HTML fragment and earlier Preview releases.
    Some(match lowercase(size).as_ref() {
        "tiny" => "var(--lyx-size-tiny, x-small)",
        "scriptsize" => "var(--lyx-size-scriptsize, x-small)",
        "footnotesize" => "var(--lyx-size-footnotesize, x-small)",
        "small" => "var(--lyx-size-small, small)",
        "normal" => "var(--lyx-size-normal, medium)",
        "large" => "var(--lyx-size-large, large)",
        "larger" => "var(--lyx-size-larger, x-large)",
        "largest" => "var(--lyx-size-largest, x-large)",
        "huge" => "var(--lyx-size-huge, xx-large)",
        "giant" | "huger" => "var(--lyx-size-giant, xxx-large)",
        "increase" => "larger",
        "decrease" => "smaller",
        _ => return None,
    })
}

pub(crate) const AUTHOR_COLOR_COUNT: u32 = 8;

// The renderer may switch to a child document during an inset. Copy the
// parameter before doing so, and never search layouts for a missing setting.
pub(crate) fn find_property(ast: &Document, block: NodeId, key: &str) -> Option<String> {
    crate::text_utils::inset_param(ast, block, key).map(str::to_owned)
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
    language: Language,
    pub formatted_refs: bool,
}

impl FileSettings {
    pub fn language(self, local: Option<&str>) -> Language {
        local
            .filter(|&l| l != "default")
            .map_or(self.language, Language::new)
    }

    pub fn read(ast: &Document) -> Self {
        Self {
            language: Language::new(header_value(ast, "language").unwrap_or("english")),
            formatted_refs: header_value(ast, "use_formatted_ref")
                .is_some_and(crate::text_utils::lyx_bool),
        }
    }
}

pub(super) fn is_rtl(language: &str) -> bool {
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
    for &c in ast.children(id) {
        if !matches!(ast.kind(c), Syntax::Block { .. }) {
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
    for &c in ast.children(id) {
        match ast.kind(c) {
            Syntax::Text(text) => {
                if is_paragraph(ast, id) {
                    out.push_str(text);
                }
            }
            Syntax::Block { tag, .. } if tag != "inset" => nomencl_walk(ast, c, out),
            _ => {}
        }
    }
}

fn collapse_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(crate) fn argument_text(ast: &Document, block: NodeId, name: &str) -> String {
    fn find(ast: &Document, block: NodeId, name: &str) -> Option<NodeId> {
        ast.children(block).iter().find_map(|&id| {
            match ast.kind(id) {
                // Arguments in a nested inset belong to that inset. A
                // nomenclature sort key is never the heading's short title.
                Syntax::Block {
                    tag: "inset", args, ..
                } => (args?.trim().strip_prefix("Argument ") == Some(name)).then_some(id),
                Syntax::Block { .. } => find(ast, id, name),
                _ => None,
            }
        })
    }
    find(ast, block, name)
        .map(|id| nomencl_text(ast, id))
        .unwrap_or_default()
}
