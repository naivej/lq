//! LyX can put a special character on its own line or immediately
//! after ordinary text. Titles and labels use the same display glyphs
//! as inline text regardless of that line break.

use crate::ast::Syntax;

pub(crate) fn special_char_spans(text: &str) -> impl Iterator<Item = (usize, usize, &str)> {
    let needle = "\\SpecialChar";
    let mut i = 0;
    std::iter::from_fn(move || {
        loop {
            let start = i + text[i..].find(needle)?;
            let after = start + needle.len();
            if !text[after..].chars().next()?.is_whitespace() {
                i = after;
                continue;
            }
            let rest = text[after..].trim_start();
            let len = rest.find(char::is_whitespace).unwrap_or(rest.len());
            i = text.len() - rest.len() + len;
            return Some((start, i, &rest[..len]));
        }
    })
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

fn push_special_text(out: &mut String, text: &str) {
    let mut last = 0;
    for (start, end, name) in special_char_spans(text) {
        out.push_str(&text[last..start]);
        out.push_str(special_char(name));
        last = end;
    }
    out.push_str(&text[last..]);
}

pub(crate) fn push_display(out: &mut String, kind: Syntax<'_>) {
    match kind {
        Syntax::Text(text) => push_special_text(out, text),
        Syntax::Property {
            key: "SpecialChar",
            value,
        } => out.push_str(special_char(value.unwrap_or(""))),
        _ if let Some(text) = kind.prose_text() => out.push_str(text),
        _ => {}
    }
}
