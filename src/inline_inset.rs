//! LyX inline inset builders shared by prose and table edits.

use crate::ast::{Document, NodeId, alloc_block, alloc_prop, alloc_text};

pub(crate) const DEFAULT_REF_CMD: &str = "ref";
pub(crate) const DEFAULT_CITE_CMD: &str = "citet";

pub(crate) const CITE_CMDS: &[&str] = &[
    "cite",
    "citet",
    "citep",
    "citeauthor",
    "citeyear",
    "citeyearpar",
    "citebyear",
    "footcite",
    "autocite",
    "citetitle",
    "fullcite",
    "footfullcite",
    "nocite",
    "keyonly",
];
pub(crate) const REF_CMDS: &[&str] = &[
    "ref",
    "eqref",
    "pageref",
    "vpageref",
    "vref",
    "nameref",
    "formatted",
    "labelonly",
];

pub(crate) fn valid_inset_key(value: &str) -> bool {
    !value.trim().is_empty() && !value.contains(['\0', '\n', '\r'])
}

pub(crate) fn quoted_param(key: &str, value: &str) -> String {
    format!(
        r#"{key} "{}""#,
        value.replace('\\', r"\\").replace('"', r#"\""#)
    )
}

pub(crate) fn unescape_param(value: &str) -> String {
    let mut chars = value.chars().peekable();
    let mut decoded = String::new();
    while let Some(ch) = chars.next() {
        if ch == '\\' && matches!(chars.peek(), Some('\\' | '"')) {
            decoded.push(chars.next().expect("peeked an escaped character"));
        } else {
            decoded.push(ch);
        }
    }
    decoded
}

pub(crate) fn build_citation(
    doc: &mut Document,
    cmd: &str,
    key: &str,
    before: Option<&str>,
    after: Option<&str>,
) -> NodeId {
    let inset = alloc_block(doc, "inset", Some("CommandInset citation"));
    let mut children = vec![
        alloc_text(doc, &format!("LatexCommand {cmd}")),
        alloc_text(doc, &quoted_param("key", key)),
    ];
    for (param, note) in [("before", before), ("after", after)] {
        if let Some(note) = note {
            children.push(alloc_text(doc, &quoted_param(param, note)));
        }
    }
    children.push(alloc_text(doc, r#"literal "false""#));
    children.push(alloc_text(doc, ""));
    doc.set_children(inset, children);
    inset
}

pub(crate) fn build_ref(doc: &mut Document, cmd: &str, reference: &str) -> NodeId {
    let inset = alloc_block(doc, "inset", Some("CommandInset ref"));
    let children = vec![
        alloc_text(doc, &format!("LatexCommand {cmd}")),
        alloc_text(doc, &quoted_param("reference", reference)),
        alloc_text(doc, r#"plural "false""#),
        alloc_text(doc, r#"caps "false""#),
        alloc_text(doc, r#"noprefix "false""#),
        alloc_text(doc, r#"nolink "false""#),
        alloc_text(doc, r#"tuple "list""#),
        alloc_text(doc, ""),
    ];
    doc.set_children(inset, children);
    inset
}

pub(crate) fn build_label(doc: &mut Document, name: &str) -> NodeId {
    let inset = alloc_block(doc, "inset", Some("CommandInset label"));
    let children = vec![
        alloc_text(doc, "LatexCommand label"),
        alloc_text(doc, &quoted_param("name", name)),
        alloc_text(doc, ""),
    ];
    doc.set_children(inset, children);
    inset
}

pub(crate) fn validate_formula(tex: &str) -> Result<&str, &'static str> {
    let tex = tex.trim();
    let framed = if let Some(rest) = tex.strip_prefix(r"\begin{") {
        rest.split_once('}').is_some_and(|(name, body)| {
            !name.is_empty()
                && !name.contains(['{', '}'])
                && !name.contains(char::is_whitespace)
                && body
                    .strip_suffix(&format!(r"\end{{{name}}}"))
                    .is_some_and(|body| math_body(body, false))
        })
    } else if let Some(body) = tex.strip_prefix("$$") {
        body.strip_suffix("$$")
            .is_some_and(|body| math_body(body, true))
    } else if let Some(body) = tex.strip_prefix('$') {
        body.strip_suffix('$')
            .is_some_and(|body| math_body(body, true))
    } else {
        tex.strip_prefix(r"\[")
            .and_then(|body| body.strip_suffix(r"\]"))
            .is_some_and(|body| math_body(body, false))
    };
    if framed
        && !tex.contains('\0')
        && !tex.lines().any(|line| {
            let line = line.trim_start();
            line.contains('\r')
                || line.starts_with(r"\begin_")
                || line.starts_with(r"\end_")
                || line.starts_with(r"\change_")
        })
    {
        Ok(tex)
    } else {
        Err(
            r"Use a non-empty Formula framed by $...$, $$...$$, \[...\], or matching \begin{...} and \end{...}.",
        )
    }
}

fn math_body(body: &str, dollar_delimited: bool) -> bool {
    if body.trim().is_empty() {
        return false;
    }
    let mut escaped = false;
    let mut in_comment = false;
    let mut braces = 0usize;
    for byte in body.bytes() {
        if in_comment {
            in_comment = byte != b'\n';
            continue;
        } else if escaped {
            escaped = false;
            continue;
        }
        match byte {
            b'\\' => escaped = true,
            b'%' => in_comment = true,
            b'{' => braces += 1,
            b'}' => braces = braces.saturating_sub(1),
            b'$' if dollar_delimited && braces == 0 => return false,
            _ => {}
        }
    }
    !escaped && !in_comment
}

pub(crate) fn build_formula(doc: &mut Document, tex: &str) -> NodeId {
    let mut lines = tex.lines();
    let args = format!("Formula {}", lines.next().unwrap_or(""));
    let inset = alloc_block(doc, "inset", Some(&args));
    let children = lines.map(|line| alloc_text(doc, line)).collect();
    doc.set_children(inset, children);
    inset
}

/// LyX stores a literal backslash in prose as its own directive.
pub(crate) fn prose_nodes(doc: &mut Document, text: &str) -> Vec<NodeId> {
    let mut nodes = Vec::new();
    for part in literal_parts(text) {
        nodes.push(if part == "\\" {
            alloc_prop(doc, "backslash", None)
        } else {
            alloc_text(doc, part)
        });
    }
    nodes
}

/// A backslash is one indivisible text run in a saved layout.
pub(crate) fn literal_parts(text: &str) -> impl Iterator<Item = &str> {
    text.split('\\').enumerate().flat_map(|(index, part)| {
        (index > 0)
            .then_some("\\")
            .into_iter()
            .chain((!part.is_empty()).then_some(part))
    })
}
