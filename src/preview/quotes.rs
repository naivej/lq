//! LyX's InsetQuotes::displayString is shared by the work area, plain
//! text export and the outliner. Dynamic styles belong to the master.
use super::{RenderCtx, mapping};
use crate::ast::{Document, NodeId, NodeKind};
use crate::text_utils::header_value;

pub(super) fn document_style(doc: &Document) -> char {
    match header_value(doc, "quotes_style") {
        Some("swedish") => 's',
        Some("german") => 'g',
        Some("polish") => 'p',
        Some("swiss") => 'c',
        Some("danish") => 'a',
        Some("plain") => 'q',
        Some("british") => 'b',
        Some("swedishg") => 'w',
        Some("french") => 'f',
        Some("frenchin") => 'i',
        Some("russian") => 'r',
        Some("cjk") => 'j',
        Some("cjkangle") => 'k',
        Some("hungarian") => 'h',
        Some("hebrew") => 'd',
        _ => 'e',
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Language {
    French,
    Rtl,
    Other,
}

impl Language {
    pub fn new(name: &str) -> Self {
        if mapping::is_rtl(name) {
            Self::Rtl
        } else if matches!(name, "french" | "canadien") {
            Self::French
        } else {
            Self::Other
        }
    }
}

fn pass_thru(ctx: &RenderCtx<'_>, layout: Option<NodeId>) -> bool {
    let Some(NodeKind::Block {
        tag,
        args: Some(name),
        ..
    }) = layout.map(|id| &ctx.doc().node(id).kind)
    else {
        return false;
    };
    tag == "layout"
        && ctx
            .numbering
            .styles
            .get(name)
            .and_then(|style| style.pass_thru)
            .unwrap_or(matches!(name.as_str(), "Verbatim" | "Verbatim*"))
}

pub(super) fn display(
    ctx: &RenderCtx<'_>,
    layout: Option<NodeId>,
    code: &str,
    language: Language,
) -> String {
    // The file stores exactly three ASCII codes for style, side and
    // level. An incomplete code defaults to an opening English quote.
    let (style, closing, secondary) = match code.trim().as_bytes() {
        [kind, side, level] => (char::from(*kind), *side == b'r', *level == b's'),
        _ => ('e', false, false),
    };
    if pass_thru(ctx, layout) {
        return if secondary { "'" } else { "\"" }.to_owned();
    }
    let style = if style == 'x' { ctx.quote_style } else { style };
    let marks: [&str; 4] = match style {
        'e' => ["\u{201c}", "\u{201d}", "\u{2018}", "\u{2019}"],
        's' => ["\u{201d}", "\u{201d}", "\u{2019}", "\u{2019}"],
        'g' => ["\u{201e}", "\u{201c}", "\u{201a}", "\u{2018}"],
        'p' => ["\u{201e}", "\u{201d}", "\u{201a}", "\u{2019}"],
        'c' => ["\u{00ab}", "\u{00bb}", "\u{2039}", "\u{203a}"],
        'a' => ["\u{00bb}", "\u{00ab}", "\u{203a}", "\u{2039}"],
        'q' => ["\u{0022}", "\u{0022}", "\u{0027}", "\u{0027}"],
        'b' => ["\u{2018}", "\u{2019}", "\u{201c}", "\u{201d}"],
        'w' => ["\u{00bb}", "\u{00bb}", "\u{2019}", "\u{2019}"],
        'f' => ["\u{00ab}", "\u{00bb}", "\u{201c}", "\u{201d}"],
        'i' => ["\u{00ab}", "\u{00bb}", "\u{00ab}", "\u{00bb}"],
        'r' => ["\u{00ab}", "\u{00bb}", "\u{201e}", "\u{201c}"],
        'j' => ["\u{300c}", "\u{300d}", "\u{300e}", "\u{300f}"],
        'k' => ["\u{300a}", "\u{300b}", "\u{3008}", "\u{3009}"],
        'h' => ["\u{201e}", "\u{201d}", "\u{00bb}", "\u{00ab}"],
        'd' => ["\u{201d}", "\u{201e}", "\u{2019}", "\u{201a}"],
        _ => ["\u{201c}", "\u{201d}", "\u{2018}", "\u{2019}"],
    };
    let right = closing ^ (language == Language::Rtl);
    let glyph = marks[usize::from(secondary) * 2 + usize::from(right)];
    if language == Language::French && !secondary && matches!(style, 'c' | 'f' | 'i') {
        if closing {
            format!("\u{2009}{glyph}")
        } else {
            format!("{glyph}\u{2009}")
        }
    } else {
        glyph.to_owned()
    }
}
