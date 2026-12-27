//! TeX-to-MathML for Preview formula insets (Deno `latex_math.ts`).

mod commands;

use crate::html_escape::{escape_live_html, push_escaped};
use crate::math_alphanum::{MathAlphanumVariant, math_alphanum};
use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt::Write;

const MAX_MACRO_EXPANSION_DEPTH: usize = 64;
// Count all nested atoms, including commands that parse their arguments
// separately. Leave enough stack for the terminal command of a macro chain.
const MAX_MATH_NESTING: usize = 64;
const MAX_MACRO_ARGS: usize = 9;

include!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/src/generated/latex_syms.rs"
));

fn math_color(name: &str) -> String {
    lookup_math_color(&name.to_ascii_lowercase())
        .unwrap_or(name)
        .to_string()
}

fn fence_mo(delim: &str) -> String {
    if delim.is_empty() {
        String::new()
    } else {
        format!("<mo>{}</mo>", escape_live_html(delim))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MathFamily {
    Normal,
    Script,
    Fraktur,
    DoubleStruck,
    Sans,
    Mono,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MathSeries {
    Medium,
    Bold,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MathShape {
    Italic,
    Up,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct MathFontState {
    family: MathFamily,
    series: MathSeries,
    shape: MathShape,
}

const DEFAULT_MATH_FONT: MathFontState = MathFontState {
    family: MathFamily::Normal,
    series: MathSeries::Medium,
    shape: MathShape::Italic,
};

#[derive(Clone, Copy, Default)]
struct FontPatch {
    family: Option<MathFamily>,
    series: Option<MathSeries>,
    shape: Option<MathShape>,
}

fn math_font_cmd(name: &str) -> Option<FontPatch> {
    Some(match name {
        "mathbf" => FontPatch {
            series: Some(MathSeries::Bold),
            shape: Some(MathShape::Up),
            ..FontPatch::default()
        },
        "boldsymbol" => FontPatch {
            series: Some(MathSeries::Bold),
            shape: Some(MathShape::Italic),
            ..FontPatch::default()
        },
        "mathit" => FontPatch {
            shape: Some(MathShape::Italic),
            ..FontPatch::default()
        },
        "mathsf" => FontPatch {
            family: Some(MathFamily::Sans),
            shape: Some(MathShape::Up),
            ..FontPatch::default()
        },
        "mathtt" => FontPatch {
            family: Some(MathFamily::Mono),
            shape: Some(MathShape::Up),
            ..FontPatch::default()
        },
        "mathbb" | "mathds" => FontPatch {
            family: Some(MathFamily::DoubleStruck),
            shape: Some(MathShape::Up),
            ..FontPatch::default()
        },
        "mathfrak" => FontPatch {
            family: Some(MathFamily::Fraktur),
            shape: Some(MathShape::Up),
            ..FontPatch::default()
        },
        "mathcal" | "mathscr" => FontPatch {
            family: Some(MathFamily::Script),
            shape: Some(MathShape::Up),
            ..FontPatch::default()
        },
        "mathrm" => FontPatch {
            family: Some(MathFamily::Normal),
            series: Some(MathSeries::Medium),
            shape: Some(MathShape::Up),
        },
        "mathnormal" => FontPatch {
            family: Some(MathFamily::Normal),
            series: Some(MathSeries::Medium),
            shape: Some(MathShape::Italic),
        },
        _ => return None,
    })
}

fn text_font_style(name: &str) -> Option<&'static str> {
    match name {
        "textbf" => Some("font-weight:bold"),
        "textit" | "textsl" => Some("font-style:italic"),
        "textsf" => Some("font-family:sans-serif"),
        "texttt" => Some("font-family:monospace"),
        "textsc" => Some("font-variant:small-caps"),
        _ => None,
    }
}

fn is_text_plain(name: &str) -> bool {
    matches!(
        name,
        "text" | "textrm" | "textnormal" | "textup" | "textmd" | "operatorname"
    )
}

fn is_default_font(font: MathFontState) -> bool {
    font.family == MathFamily::Normal
        && font.series == MathSeries::Medium
        && font.shape == MathShape::Italic
}

fn needs_upright_mi(font: MathFontState) -> bool {
    font.family == MathFamily::Normal
        && font.series == MathSeries::Medium
        && font.shape == MathShape::Up
}

fn styled_alphanum(ch: &str, font: MathFontState) -> &str {
    let Some(row) = math_alphanum(ch) else {
        return ch;
    };
    let pick = |keys: &[MathAlphanumVariant]| keys.iter().find_map(|k| row.get(*k));
    match font.family {
        MathFamily::DoubleStruck => pick(&[MathAlphanumVariant::DoubleStruck]),
        MathFamily::Script => {
            if font.series == MathSeries::Bold {
                pick(&[MathAlphanumVariant::BoldScript, MathAlphanumVariant::Script])
            } else {
                pick(&[MathAlphanumVariant::Script])
            }
        }
        MathFamily::Fraktur => {
            if font.series == MathSeries::Bold {
                pick(&[
                    MathAlphanumVariant::BoldFraktur,
                    MathAlphanumVariant::Fraktur,
                ])
            } else {
                pick(&[MathAlphanumVariant::Fraktur])
            }
        }
        MathFamily::Sans => {
            if font.series == MathSeries::Bold && font.shape == MathShape::Italic {
                pick(&[
                    MathAlphanumVariant::BoldItalicSans,
                    MathAlphanumVariant::BoldSans,
                    MathAlphanumVariant::ItalicSans,
                    MathAlphanumVariant::Sans,
                ])
            } else if font.series == MathSeries::Bold {
                pick(&[MathAlphanumVariant::BoldSans, MathAlphanumVariant::Sans])
            } else if font.shape == MathShape::Italic {
                pick(&[MathAlphanumVariant::ItalicSans, MathAlphanumVariant::Sans])
            } else {
                pick(&[MathAlphanumVariant::Sans, MathAlphanumVariant::BoldSans])
            }
        }
        MathFamily::Mono => pick(&[MathAlphanumVariant::Monospace]),
        MathFamily::Normal => {
            if font.shape == MathShape::Up {
                if font.series == MathSeries::Bold {
                    pick(&[MathAlphanumVariant::Bold])
                } else {
                    None
                }
            } else if font.series == MathSeries::Bold {
                pick(&[MathAlphanumVariant::BoldItalic, MathAlphanumVariant::Bold])
            } else {
                pick(&[MathAlphanumVariant::Italic])
            }
        }
    }
    .unwrap_or(ch)
}

fn is_formula_env(env: &str) -> bool {
    matches!(
        env,
        "equation"
            | "equation*"
            | "align"
            | "align*"
            | "alignat"
            | "alignat*"
            | "xalignat"
            | "xalignat*"
            | "xxalignat"
            | "flalign"
            | "flalign*"
            | "displaymath"
            | "multline"
            | "multline*"
            | "gather"
            | "gather*"
            | "eqnarray"
            | "eqnarray*"
    )
}

fn is_numbered_env(env: &str) -> bool {
    matches!(
        env,
        "equation"
            | "align"
            | "alignat"
            | "xalignat"
            | "xxalignat"
            | "flalign"
            | "multline"
            | "gather"
            | "eqnarray"
    )
}

fn is_multi_line_env(env: &str) -> bool {
    matches!(
        env,
        "align"
            | "align*"
            | "alignat"
            | "alignat*"
            | "xalignat"
            | "xalignat*"
            | "xxalignat"
            | "flalign"
            | "flalign*"
            | "gather"
            | "gather*"
            | "multline"
            | "multline*"
            | "eqnarray"
            | "eqnarray*"
    )
}

fn matrix_fences(env: &str) -> Option<(&'static str, &'static str)> {
    Some(match env {
        "matrix" | "smallmatrix" => ("", ""),
        "pmatrix" => ("(", ")"),
        "bmatrix" => ("[", "]"),
        "Bmatrix" => ("{", "}"),
        "vmatrix" => ("|", "|"),
        "Vmatrix" => ("∥", "∥"),
        "cases" => ("{", ""),
        "array" | "aligned" | "alignedat" | "gathered" | "split" | "subarray" => ("", ""),
        _ => return None,
    })
}

fn largeop_char(name: &str) -> Option<&'static str> {
    Some(match name {
        "sum" => "∑",
        "prod" => "∏",
        "int" => "∫",
        "oint" => "∮",
        "iint" => "∬",
        "iiint" => "∭",
        "iiiint" => "⨌",
        "bigcap" => "⋂",
        "bigcup" => "⋃",
        "bigvee" => "⋁",
        "bigwedge" => "⋀",
        "bigodot" => "⨀",
        "bigoplus" => "⨁",
        "bigotimes" => "⨂",
        "bigsqcup" => "⨆",
        "biguplus" => "⨄",
        "coprod" => "∐",
        "oiint" => "∯",
        "sqint" | "sqiint" => "∰",
        "fint" => "⨏",
        "dotsint" => "∫⋯",
        "ointclockwise" => "∲",
        "ointctrclockwise" => "∳",
        "landupint" | "landdownint" => "∫",
        _ => return None,
    })
}

fn is_opname(name: &str) -> bool {
    matches!(
        name,
        "sin"
            | "cos"
            | "tan"
            | "cot"
            | "sec"
            | "csc"
            | "arcsin"
            | "arccos"
            | "arctan"
            | "sinh"
            | "cosh"
            | "tanh"
            | "ln"
            | "log"
            | "lg"
            | "exp"
            | "lim"
            | "limsup"
            | "liminf"
            | "max"
            | "min"
            | "sup"
            | "inf"
            | "det"
            | "dim"
            | "ker"
            | "hom"
            | "arg"
            | "deg"
            | "gcd"
            | "Pr"
            | "mod"
            | "bmod"
            | "sgn"
    )
}

fn is_skip_next(name: &str) -> bool {
    matches!(
        name,
        "limits" | "nolimits" | "nonumber" | "notag" | "mathop"
    )
}

fn is_skip_group(name: &str) -> bool {
    matches!(
        name,
        "tag" | "label" | "hspace" | "vspace" | "rule" | "leftroot" | "uproot" | "adjustlimits"
    )
}

fn is_big_cmd(name: &str) -> bool {
    if name == "middle" {
        return true;
    }
    let b = name.as_bytes();
    if b.len() < 3 {
        return false;
    }
    if b[0] != b'b' && b[0] != b'B' {
        return false;
    }
    if b[1] != b'i' {
        return false;
    }
    let mut i = 2;
    if i >= b.len() || b[i] != b'g' {
        return false;
    }
    while i < b.len() && b[i] == b'g' {
        i += 1;
    }
    if i == b.len() {
        return true;
    }
    i == b.len() - 1 && matches!(b[i], b'l' | b'r' | b'm')
}

#[derive(Clone, Debug)]
pub struct MathMacro {
    pub nargs: usize,
    pub optional_default: Option<String>,
    pub body: String,
}

pub type MathMacroMap = HashMap<String, MathMacro>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnwrappedLatex {
    pub display: bool,
    pub numbered: bool,
    pub env: String,
    pub body: String,
}

#[derive(Clone, Debug)]
pub(crate) struct FormulaLine<'a> {
    pub tex: &'a str,
    body: Cow<'a, str>,
    pub offset: usize,
    pub consumes_number: bool,
    pub labels: Vec<String>,
    pub tag: Option<FormulaTag>,
}

#[derive(Clone, Debug)]
pub(crate) struct FormulaTag {
    pub star: bool,
    pub text: String,
}

#[derive(Clone, Debug)]
pub(crate) struct FormulaLinePlan<'a> {
    pub display: bool,
    lines: FormulaRows<'a>,
}

// The overwhelmingly common inline or single display needs no row
// allocation. The same view feeds numbering, labels, audit and MathML.
#[derive(Clone, Debug)]
enum FormulaRows<'a> {
    Single(FormulaLine<'a>),
    Multiple(Vec<FormulaLine<'a>>),
}

impl<'a> FormulaLinePlan<'a> {
    pub(crate) fn lines(&self) -> &[FormulaLine<'a>] {
        match &self.lines {
            FormulaRows::Single(line) => std::slice::from_ref(line),
            FormulaRows::Multiple(lines) => lines,
        }
    }
}

struct Peeled<'a> {
    display: bool,
    numbered: bool,
    env: &'a str,
    raw_body: &'a str,
}

fn peel_latex_source(source: &str) -> Peeled<'_> {
    let s = source.trim();
    if let Some((env_name, body)) = match_display_env(s) {
        return Peeled {
            display: true,
            numbered: is_numbered_env(env_name),
            env: env_name,
            raw_body: body.trim(),
        };
    }
    if let Some(rest) = s.strip_prefix("$$")
        && (rest.is_empty() || rest.ends_with("$$"))
    {
        return Peeled {
            display: true,
            numbered: false,
            env: "$$",
            // LyX also reads a lone double dollar as an empty display formula.
            raw_body: rest.strip_suffix("$$").unwrap_or(rest).trim(),
        };
    }
    if s.starts_with("\\[") && s.ends_with("\\]") {
        return Peeled {
            display: true,
            numbered: false,
            env: "[",
            raw_body: s[2..s.len() - 2].trim(),
        };
    }
    if s.starts_with('$') && s.ends_with('$') && s.len() >= 2 {
        return Peeled {
            display: false,
            numbered: false,
            env: "$",
            raw_body: s[1..s.len() - 1].trim(),
        };
    }
    Peeled {
        display: false,
        numbered: false,
        env: "",
        raw_body: s,
    }
}

fn match_display_env(s: &str) -> Option<(&str, &str)> {
    let rest = s.strip_prefix("\\begin{")?;
    let close = rest.find('}')?;
    let env = &rest[..close];
    if !is_formula_env(env) {
        return None;
    }
    let mut after = &rest[close + 1..];
    if matches!(
        env,
        "alignat" | "alignat*" | "xalignat" | "xalignat*" | "xxalignat"
    ) && let Some((columns, body)) = after
        .trim_start()
        .strip_prefix('{')
        .and_then(|value| value.split_once('}'))
        && columns.trim().parse::<usize>().is_ok()
    {
        after = body;
    }
    let end_tag = format!("\\end{{{env}}}");
    let body = after.strip_suffix(&end_tag)?;
    Some((env, body))
}

/// Omit the control sequences consumed by a caller. Typical formulas
/// need only one slice, even when they end with a label or a tag.
fn without_controls<'a>(
    text: &'a str,
    mut consume: impl FnMut(&str, &'a str) -> Option<&'a str>,
) -> Cow<'a, str> {
    let mut kept = Cow::Borrowed("");
    let mut append = |piece: &'a str| {
        if kept.is_empty() {
            kept = Cow::Borrowed(piece);
        } else if !piece.is_empty() {
            kept.to_mut().push_str(piece);
        }
    };
    let mut start = 0;
    for (index, name, after) in tex_controls(text) {
        if index >= start
            && let Some(rest) = consume(name, after)
        {
            append(&text[start..index]);
            start = text.len() - rest.len();
        }
    }
    append(&text[start..]);
    kept
}

fn command_argument(after: &str) -> Option<(Cow<'_, str>, &str)> {
    let mut after = after.trim_start();
    while let Some(comment) = after.strip_prefix('%') {
        after = comment.split_once('\n')?.1.trim_start();
    }
    braced_argument(after)
}

pub fn unwrap_latex_source(source: &str) -> UnwrappedLatex {
    let peeled = peel_latex_source(source);
    UnwrappedLatex {
        display: peeled.display,
        numbered: peeled.numbered,
        env: peeled.env.to_owned(),
        body: without_controls(peeled.raw_body, |name, after| {
            if name != "label" {
                return None;
            }
            Some(command_argument(after)?.1)
        })
        .trim()
        .to_string(),
    }
}

fn split_top_level<'a>(s: &'a str, sep: &str) -> Vec<&'a str> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut brace = 0i32;
    let mut env_depth = 0i32;
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let ch = bytes[i] as char;
        if ch == '%' {
            i = s[i..].find('\n').map_or(bytes.len(), |end| i + end + 1);
            continue;
        } else if ch == '{' {
            brace += 1;
        } else if ch == '}' && brace > 0 {
            brace -= 1;
        } else if ch == '\\' {
            if brace == 0 && s[i..].starts_with("\\begin{") {
                env_depth += 1;
            } else if brace == 0 && s[i..].starts_with("\\end{") {
                env_depth = (env_depth - 1).max(0);
            } else if sep == "\\\\"
                && brace == 0
                && env_depth == 0
                && i + 1 < bytes.len()
                && bytes[i + 1] == b'\\'
            {
                parts.push(s[start..i].trim());
                i += 1;
                if i + 1 < bytes.len() && bytes[i + 1] == b'*' {
                    i += 1;
                }
                if i + 1 < bytes.len()
                    && bytes[i + 1] == b'['
                    && let Some(rel) = s[i + 2..].find(']')
                {
                    i = i + 2 + rel;
                }
                start = i + 1;
            } else if bytes
                .get(i + 1)
                .is_some_and(|b| matches!(b, b'\\' | b'%' | b'{' | b'}' | b'&'))
            {
                i += 1;
            }
        } else if matches!((sep, ch), ("&", '&') | (",", ',')) && brace == 0 && env_depth == 0 {
            parts.push(s[start..i].trim());
            start = i + 1;
        }
        i += 1;
    }
    parts.push(s[start..].trim());
    if sep != "&" {
        parts.retain(|p| !p.is_empty());
    }
    parts
}

fn tex_controls(source: &str) -> impl Iterator<Item = (usize, &str, &str)> {
    let mut cursor = 0;
    std::iter::from_fn(move || {
        loop {
            let offset = cursor + source[cursor..].find(['\\', '%'])?;
            let after = &source[offset + 1..];
            if source.as_bytes()[offset] == b'%' {
                cursor = offset + 1 + after.find('\n').unwrap_or(after.len());
                continue;
            }
            let len = after
                .find(|ch: char| !ch.is_ascii_alphabetic())
                .unwrap_or(after.len());
            if len == 0 {
                cursor = offset + 1 + after.chars().next().map_or(0, char::len_utf8);
                continue;
            }
            cursor = offset + 1 + len;
            return Some((offset, &after[..len], &after[len..]));
        }
    })
}

pub(crate) struct LiteralCommand<'a> {
    pub offset: usize,
    pub name: &'a str,
    argument: Cow<'a, str>,
}

fn literal_key(key: &str) -> bool {
    !key.is_empty() && !key.contains(['{', '}', '#', '\\', '%'])
}

impl LiteralCommand<'_> {
    pub(crate) fn keys(&self) -> impl Iterator<Item = &str> {
        let keys = if matches!(self.name, "cref" | "Cref") {
            split_top_level(&self.argument, ",")
        } else {
            vec![self.argument.as_ref()]
        };
        keys.into_iter()
            .map(str::trim)
            .filter(|key| literal_key(key))
    }
}

pub(crate) fn literal_commands(source: &str) -> impl Iterator<Item = LiteralCommand<'_>> {
    tex_controls(source).filter_map(|(offset, name, after)| {
        if !matches!(
            name,
            "label"
                | "ref"
                | "eqref"
                | "pageref"
                | "vref"
                | "vpageref"
                | "nameref"
                | "autoref"
                | "cref"
                | "Cref"
        ) {
            return None;
        }
        Some(LiteralCommand {
            offset,
            name,
            argument: command_argument(after)?.0,
        })
    })
}

/// Borrow one delimited argument. A backslash protects the next scalar,
/// including a literal brace. An unfinished group extends to end of input.
fn take_group<'a>(text: &'a str, cursor: &mut usize, open: char, close: char) -> Option<&'a str> {
    let tail = text[*cursor..].strip_prefix(open)?;
    let start = text.len() - tail.len();
    let mut chars = tail.char_indices();
    let mut depth = 0;
    while let Some((at, ch)) = chars.next() {
        if ch == '\\' {
            chars.next();
        } else if ch == open {
            depth += 1;
        } else if ch == close {
            if depth == 0 {
                *cursor = start + at + ch.len_utf8();
                return Some(&tail[..at]);
            }
            depth -= 1;
        }
    }
    *cursor = text.len();
    Some(tail)
}

fn take_scalar<'a>(text: &'a str, cursor: &mut usize) -> &'a str {
    let tail = &text[*cursor..];
    let len = tail.chars().next().map_or(0, char::len_utf8);
    *cursor += len;
    &tail[..len]
}

/// Return one balanced TeX argument and the unconsumed tail. Escaped
/// delimiters and braces inside comments cannot open or close a group.
fn braced_argument(after: &str) -> Option<(Cow<'_, str>, &str)> {
    let text = after.strip_prefix('{')?;
    let mut cursor = 0;
    let mut piece = 0;
    let mut depth = 0usize;
    let mut argument = String::new();
    while let Some(next) = text[cursor..].find(['{', '}', '%', '\\']) {
        let at = cursor + next;
        cursor = at + 1;
        match text.as_bytes()[at] {
            b'{' => depth += 1,
            b'}' if depth == 0 => {
                if piece == 0 {
                    return Some((Cow::Borrowed(&text[..at]), &text[cursor..]));
                }
                argument.push_str(&text[piece..at]);
                return Some((Cow::Owned(argument), &text[cursor..]));
            }
            b'}' => depth -= 1,
            b'%' => {
                argument.push_str(&text[piece..at]);
                let following = text[cursor..]
                    .split_once('\n')?
                    .1
                    .trim_start_matches([' ', '\t', '\r']);
                cursor = text.len() - following.len();
                piece = cursor;
            }
            b'\\' => cursor += text[cursor..].chars().next()?.len_utf8(),
            _ => unreachable!(),
        }
    }
    None
}

impl<'a> FormulaLine<'a> {
    fn parse(tex: &'a str, offset: usize, mut consumes_number: bool) -> Self {
        let mut labels = Vec::new();
        let mut tag = None;
        let body = without_controls(tex, |name, after| match name {
            "label" => {
                let (argument, rest) = command_argument(after)?;
                let key = argument.trim();
                if literal_key(key) {
                    labels.push(key.to_owned());
                }
                Some(rest)
            }
            "tag" => {
                let star = after.starts_with('*');
                let (text, rest) = command_argument(after.strip_prefix('*').unwrap_or(after))?;
                // Complex tags stay in the TeX body for the math parser.
                if text.contains(['{', '}']) {
                    return None;
                }
                if tag.is_none() {
                    tag = Some(FormulaTag {
                        star,
                        text: text.into_owned(),
                    });
                }
                Some(rest)
            }
            "nonumber" | "notag" => {
                consumes_number = false;
                Some(after)
            }
            _ => None,
        });
        Self {
            tex,
            body,
            offset,
            consumes_number,
            labels,
            tag,
        }
    }

    pub(crate) fn body(&self) -> &str {
        self.body.trim()
    }
}

pub(crate) fn plan_formula_lines<'a>(source: &'a str) -> FormulaLinePlan<'a> {
    let peeled = peel_latex_source(source);
    let parse = |tex: &'a str, last: bool| {
        let numbered = peeled.numbered && (peeled.env != "multline" || last);
        FormulaLine::parse(tex, tex.as_ptr().addr() - source.as_ptr().addr(), numbered)
    };
    let lines = if is_multi_line_env(peeled.env) {
        let chunks = split_top_level(peeled.raw_body, "\\\\");
        match chunks.as_slice() {
            [] => FormulaRows::Single(parse(&peeled.raw_body[..0], true)),
            [one] => FormulaRows::Single(parse(one, true)),
            many => FormulaRows::Multiple(
                many.iter()
                    .enumerate()
                    .map(|(i, line)| parse(line, i + 1 == many.len()))
                    .collect(),
            ),
        }
    } else {
        FormulaRows::Single(parse(peeled.raw_body, true))
    };
    FormulaLinePlan {
        display: peeled.display,
        lines,
    }
}

fn write_math_html(
    out: &mut String,
    body: &str,
    display: bool,
    multiline: bool,
    macros: Option<&MathMacroMap>,
) {
    out.push_str("<math xmlns=\"http://www.w3.org/1998/Math/MathML\"");
    if display {
        out.push_str(" display=\"block\"");
    }
    out.push_str("><semantics>");
    if multiline && body.contains('&') {
        out.push_str("<mtable><mtr>");
        for cell in split_top_level(body, "&") {
            out.push_str("<mtd>");
            write_mathml(out, cell, macros, 0);
            out.push_str("</mtd>");
        }
        out.push_str("</mtr></mtable>");
    } else {
        write_mathml(out, body, macros, 0);
    }
    out.push_str("<annotation encoding=\"application/x-tex\">");
    crate::html_escape::push_escaped(out, body);
    out.push_str("</annotation></semantics></math>");
}

pub fn render_formula_html(
    source: &str,
    equation_no: &[Option<&str>],
    macros: Option<&MathMacroMap>,
) -> String {
    let plan = plan_formula_lines(source);
    let mut out = String::new();
    plan.write_rows(&mut out, |i, line, out| {
        out.push('>');
        plan.write_content(
            out,
            line,
            equation_no.get(i).copied().flatten(),
            macros,
            None,
        );
    });
    out
}

/// Per Preview, and therefore per preamble. Repeated notation reuses only
/// the MathML and its annotation. Every occurrence gets its own anchors,
/// equation number, reference targets and selector.
#[derive(Default)]
pub(crate) struct MathCache {
    inline: HashMap<String, String>,
    display: HashMap<String, String>,
    bytes: usize,
}

impl MathCache {
    fn append(
        &mut self,
        out: &mut String,
        tex: &str,
        display: bool,
        macros: Option<&MathMacroMap>,
    ) {
        let cache = if display {
            &mut self.display
        } else {
            &mut self.inline
        };
        if let Some(html) = cache.get(tex) {
            out.push_str(html);
            return;
        }
        let start = out.len();
        write_math_html(out, tex, display, false, macros);
        let html = &out[start..];
        // Limit both entry overhead and payloads on documents full of
        // unique expressions. Large aligned displays bypass the cache.
        let size = tex.len() + html.len();
        if cache.len() < 256 && self.bytes + size <= 256 * 1024 {
            self.bytes += size;
            cache.insert(tex.to_owned(), html.to_owned());
        }
    }
}

impl FormulaLinePlan<'_> {
    /// The caller supplies each row's attributes and content together.
    /// This keeps the ID, aliases and number with the row that owns them.
    pub(crate) fn write_rows(
        &self,
        out: &mut String,
        mut row: impl FnMut(usize, &FormulaLine<'_>, &mut String),
    ) {
        let multiline = self.lines().len() > 1;
        if multiline {
            out.push_str(r#"<span class="formula">"#);
        }
        for (i, line) in self.lines().iter().enumerate() {
            out.push_str(if multiline {
                r#"<span class="formula-row""#
            } else {
                r#"<span class="formula""#
            });
            row(i, line, out);
            out.push_str("</span>");
        }
        if multiline {
            out.push_str("</span>");
        }
    }

    pub(crate) fn write_content(
        &self,
        out: &mut String,
        line: &FormulaLine<'_>,
        no: Option<&str>,
        macros: Option<&MathMacroMap>,
        cache: Option<&mut MathCache>,
    ) {
        let multiline = self.lines().len() > 1;
        if !multiline && let Some(cache) = cache {
            cache.append(out, line.body(), self.display, macros);
        } else {
            write_math_html(out, line.body(), self.display, multiline, macros);
        }
        if let Some(tag) = &line.tag {
            out.push_str(r#"<span class="eqno">"#);
            if !tag.star {
                out.push('(');
            }
            push_escaped(out, &tag.text);
            if !tag.star {
                out.push(')');
            }
            out.push_str("</span>");
        } else if line.consumes_number
            && let Some(no) = no
        {
            write!(out, r#"<span class="eqno">({no})</span>"#).unwrap();
        }
    }
}

/// MathML needs a row only for two or more atoms. The first atom goes
/// directly into its destination. Insert the wrapper when the second
/// starts, and remember the last atom's boundary for infix operators.
struct MathRow<'a> {
    html: &'a mut String,
    start: usize,
    last: Option<usize>,
    wrapped: bool,
}

impl<'a> MathRow<'a> {
    fn new(html: &'a mut String) -> Self {
        Self {
            start: html.len(),
            html,
            last: None,
            wrapped: false,
        }
    }

    fn next(&mut self) -> &mut String {
        if self.last.is_some() && !self.wrapped {
            self.html.insert_str(self.start, "<mrow>");
            self.wrapped = true;
        }
        self.last = Some(self.html.len());
        self.html
    }

    fn last(&self) -> Option<&str> {
        self.last.map(|at| &self.html[at..])
    }

    fn take_last(&mut self) -> Option<String> {
        self.last.take().map(|at| self.html.split_off(at))
    }

    fn finish(self) {
        if self.wrapped {
            self.html.push_str("</mrow>");
        }
    }
}

// Charge the whole expansion tree. A depth limit alone does not bound
// branching definitions or the size of a substituted argument. The floor
// accommodates ordinary preambles even when the invocation is very short.
struct MathWork {
    depth: usize,
    too_deep: bool,
    remaining: Option<usize>,
    active: Vec<String>,
}

impl MathWork {
    fn new(source: &str) -> Self {
        Self {
            depth: 0,
            too_deep: false,
            remaining: Some((64 * 1024).max(source.len().saturating_mul(16))),
            active: Vec::new(),
        }
    }

    fn charge(&mut self, bytes: usize) -> Option<()> {
        self.remaining = self.remaining?.checked_sub(bytes);
        self.remaining.map(|_| ())
    }

    // Read the definition once. Inserting an argument must not reinterpret
    // its #1 as another parameter or strip an escaped TeX delimiter.
    fn substitute<'a>(&mut self, body: &'a str, args: &[Cow<'_, str>]) -> Option<Cow<'a, str>> {
        self.charge(body.len())?;
        if !body.contains('$') && (args.is_empty() || !body.contains('#')) {
            return Some(Cow::Borrowed(body));
        }
        let mut result = String::new();
        let mut chars = body.char_indices().peekable();
        let mut start = 0;
        while let Some((at, ch)) = chars.next() {
            match ch {
                '\\' => {
                    chars.next();
                }
                '$' => {
                    result.push_str(&body[start..at]);
                    start = at + 1;
                }
                '#' if let Some(&(_, digit @ '1'..='9')) = chars.peek()
                    && let Some(value) = args.get(digit as usize - '1' as usize) =>
                {
                    self.charge(value.len())?;
                    result.push_str(&body[start..at]);
                    result.push_str(value);
                    chars.next();
                    start = at + 2;
                }
                _ => {}
            }
        }
        result.push_str(&body[start..]);
        Some(Cow::Owned(result))
    }
}

pub fn latex_to_mathml(source: &str, macros: Option<&MathMacroMap>, macro_depth: usize) -> String {
    let mut out = String::new();
    write_mathml(&mut out, source, macros, macro_depth);
    out
}

fn write_mathml(out: &mut String, source: &str, macros: Option<&MathMacroMap>, macro_depth: usize) {
    let mut work = MathWork::new(source);
    write_subexpression(out, source, macros, macro_depth, &mut work);
    if work.too_deep {
        // Only the outermost call preserves the complete formula.
        write_literal(out, source);
    }
}

fn write_literal(out: &mut String, source: &str) {
    out.push_str("<mtext>");
    push_escaped(out, source);
    out.push_str("</mtext>");
}

fn mathml_with_work(
    source: &str,
    macros: Option<&MathMacroMap>,
    macro_depth: usize,
    work: &mut MathWork,
) -> String {
    let mut out = String::new();
    write_subexpression(&mut out, source, macros, macro_depth, work);
    out
}

fn write_subexpression(
    out: &mut String,
    source: &str,
    macros: Option<&MathMacroMap>,
    macro_depth: usize,
    work: &mut MathWork,
) {
    let start = out.len();
    Parser::new(source, macros, macro_depth, work).write_expr(out);
    if work.too_deep {
        out.truncate(start);
    } else if out.len() == start {
        write_literal(out, source);
    }
}

pub fn parse_newcommands(preamble: &str) -> MathMacroMap {
    let mut out = MathMacroMap::new();
    let mut rest = preamble;
    while let Some((_, _, after)) = tex_controls(rest).find(|(_, cmd, _)| *cmd == "newcommand") {
        rest = after.strip_prefix('*').unwrap_or(after).trim_start();
        let Some(r) = rest.strip_prefix("{\\") else {
            continue;
        };
        let Some((name, tail)) = r.split_once('}') else {
            break;
        };
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphabetic()) {
            continue;
        }
        rest = tail.trim_start();
        let mut nargs = 0;
        let mut optional_default = None;
        if let Some((arity, after)) = rest.strip_prefix('[').and_then(|s| s.split_once(']')) {
            rest = after.trim_start();
            let Ok(count @ 0..=MAX_MACRO_ARGS) = arity.trim().parse::<usize>() else {
                continue;
            };
            nargs = count;
            if let Some((default, after)) = rest.strip_prefix('[').and_then(|s| s.split_once(']')) {
                optional_default = Some(default.to_string());
                rest = after.trim_start();
            }
        }
        if !rest.starts_with('{') {
            continue;
        }
        let Some((body, after)) = braced_argument(rest) else {
            // Preview may run while the last definition is still being typed.
            break;
        };
        rest = after;
        out.insert(
            name.to_string(),
            MathMacro {
                nargs,
                optional_default,
                body: body.into_owned(),
            },
        );
    }
    out
}

include!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/src/generated/latex_parser.rs"
));
