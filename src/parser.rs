//! Line CST parser (Deno `parser.ts`).

pub(crate) mod stream;

use crate::ast::{Document, NodeId, SourceBuilder, Syntax};
use std::fmt;
use std::sync::Arc;

// Rendering, editing and undo walk nested blocks recursively. Reject a
// deeper tree in the shared scanner, before a command can report partial
// results or write an edit that it cannot later undo.
pub(crate) const MAX_BLOCK_DEPTH: usize = 256;

fn check_opener(depth: usize, line: usize) -> Result<(), ParseError> {
    if depth >= MAX_BLOCK_DEPTH {
        return Err(ParseError {
            message: format!(
                "More than {MAX_BLOCK_DEPTH} nested blocks at line {line}. Reduce the nesting in LyX or check for missing end markers."
            ),
        });
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    pub message: String,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ParseError {}

fn is_ident_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// After a command prefix, take `[a-zA-Z0-9_]+` and optional `\s+(.*)` args.
/// `None` args when there is no whitespace after the ident (Deno `undefined`).
fn ident_and_args(rest: &str) -> Option<(&str, Option<&str>)> {
    let ident_len = rest.find(|c: char| !is_ident_char(c)).unwrap_or(rest.len());
    if ident_len == 0 {
        return None;
    }
    let ident = &rest[..ident_len];
    let after = &rest[ident_len..];
    if after.is_empty() {
        Some((ident, None))
    } else if after.starts_with(char::is_whitespace) {
        Some((ident, Some(after.trim_start())))
    } else {
        None
    }
}

fn parse_begin(line: &str) -> Option<(&str, Option<&str>)> {
    let rest = line.strip_prefix("\\begin_")?;
    ident_and_args(rest)
}

fn parse_end(line: &str) -> Option<&str> {
    let rest = line.strip_prefix("\\end_")?;
    if rest.is_empty() || !rest.chars().all(is_ident_char) {
        return None;
    }
    Some(rest)
}

fn parse_prop(line: &str) -> Option<(&str, Option<&str>)> {
    let rest = line.strip_prefix('\\')?;
    ident_and_args(rest)
}

/// `is_snippet == true` skips the `#` header guard (Deno `parse(text, isSnippet)`).
pub fn parse(text: &str, is_snippet: bool) -> Result<Document, ParseError> {
    parse_tree(
        text,
        if is_snippet {
            Mode::Snippet
        } else {
            Mode::Document
        },
    )
    .map(|parsed| parsed.document)
}

/// CLI inputs can share the complete saved text with the resulting CST.
/// Try the strict parser first so Preview retains all valid trailing lines.
pub(crate) fn parse_saved(text: Arc<String>, recover: bool) -> Result<RecoveredParse, ParseError> {
    let build = |mode| {
        if u32::try_from(text.len()).is_err() {
            return parse_tree(&text, mode);
        }
        let mut tree = SourceBuilder::new(Arc::clone(&text));
        let notes = scan(&text, mode, &mut |depth, line, kind| {
            tree.push(depth, line, kind)
        })?;
        Ok(RecoveredParse {
            document: tree.finish(),
            notes,
        })
    };
    build(Mode::Document).or_else(|error| {
        if recover {
            build(Mode::Recover)
        } else {
            Err(error)
        }
    })
}

/// Notes recorded while recovering a tree LyX would still open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveredParse {
    pub document: Document,
    pub notes: Vec<String>,
}

impl RecoveredParse {
    pub fn structure_recovered(&self) -> bool {
        !self.notes.is_empty()
    }
}

fn first_real_line(text: &str) -> Option<&str> {
    text.split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l).trim())
        .find(|l| !l.is_empty() && !l.starts_with('#'))
}

fn first_real_token_is_lyxformat(text: &str) -> bool {
    first_real_line(text)
        .is_some_and(|line| parse_prop(line).is_some_and(|(key, _)| key == "lyxformat"))
}

/// Preview-only parse: follow the LyX window. Auto-close missing ends when
/// `\end_document` is reached; skip solitary `\end_layout` / `\end_body` /
/// `\end_deeper`. Refuse files LyX would refuse (no `\end_document`, stray
/// `\end_inset` at body level, or no `\lyxformat` when the `#` header is absent).
pub fn parse_recovering(text: &str) -> Result<RecoveredParse, ParseError> {
    parse_tree(text, Mode::Recover)
}

#[derive(PartialEq)]
enum Mode {
    Document,
    Snippet,
    Recover,
}

/// Assemble either the full editable document or one selected subtree
/// from the same scanner events. Depth is relative to the first node.
pub(crate) struct TreeBuilder {
    pub doc: Document,
    parents: Vec<NodeId>,
}

impl TreeBuilder {
    pub fn new() -> Self {
        let doc = Document::new();
        let parents = vec![doc.root()];
        Self { doc, parents }
    }

    pub fn push(&mut self, depth: usize, line: u32, node: Syntax<'_>) -> NodeId {
        let id = self.doc.alloc_at(node.into_owned(), line);
        self.doc.push_child(self.parents[depth], id);
        if self.doc.record_block(depth, node) {
            self.parents.truncate(depth + 1);
            self.parents.push(id);
        }
        id
    }

    pub fn clear(&mut self) {
        self.doc.clear_parsed_nodes();
        self.parents.truncate(1);
    }
}

fn parse_tree(text: &str, mode: Mode) -> Result<RecoveredParse, ParseError> {
    let mut tree = TreeBuilder::new();
    let notes = scan(text, mode, &mut |depth, line, node| {
        tree.push(depth, line, node);
    })?;
    Ok(RecoveredParse {
        document: tree.doc,
        notes,
    })
}

/// Follow only the first direct header or body in the first document,
/// just as get_header and find_body do for an editable tree.
#[derive(Default)]
pub(crate) enum DocumentSection {
    #[default]
    Before,
    Document,
    Inside,
    Done,
}

impl DocumentSection {
    /// Includes the opening block itself and all descendants.
    pub(crate) fn visit(&mut self, depth: usize, node: Syntax<'_>, name: &str) -> bool {
        match (&self, depth) {
            (Self::Before, 0)
                if matches!(
                    node,
                    Syntax::Block {
                        tag: "document",
                        ..
                    }
                ) =>
            {
                *self = Self::Document
            }
            (Self::Document, 0) | (Self::Inside, 0..=1) => *self = Self::Done,
            (Self::Document, 1) if matches!(node, Syntax::Block { tag, .. } if tag == name) => {
                *self = Self::Inside
            }
            _ => {}
        }
        matches!(self, Self::Inside)
    }
}

/// Visit each node in document order. Consumers must finish validation before
/// publishing any results, including when they omit entire subtrees.
pub(crate) fn visit_document<'a>(
    text: &'a str,
    mut visit: impl FnMut(usize, u32, Syntax<'a>),
) -> Result<(), ParseError> {
    scan(text, Mode::Document, &mut visit).map(|_| ())
}

fn missing_header() -> ParseError {
    ParseError {
        message: "Invalid LyX file format. Expected '#' comment header.".into(),
    }
}

fn scan<'a>(
    text: &'a str,
    mode: Mode,
    visit: &mut dyn FnMut(usize, u32, Syntax<'a>),
) -> Result<Vec<String>, ParseError> {
    if !text.trim_start().starts_with('#') {
        match mode {
            Mode::Document => return Err(missing_header()),
            Mode::Recover if !first_real_token_is_lyxformat(text) => {
                return Err(ParseError {
                    message: "This file is not a readable LyX document (missing \\lyxformat)."
                        .into(),
                });
            }
            _ => {}
        }
    }
    let mut scanner = Scanner::default();
    let mut notes = Vec::new();
    let recover = mode == Mode::Recover;
    let complete = scanner.feed(text.split('\n'), recover, &mut notes, visit)?;
    if complete {
        return Ok(notes);
    }
    if recover {
        return Err(ParseError {
            message: "Document ended unexpectedly, which means it is probably corrupted."
                .to_string(),
        });
    }
    scanner.finish()?;
    Ok(notes)
}

/// The end of a batch of complete physical lines is not necessarily EOF.
/// Strict files and Preview recovery use the same stack and opaque rules.
#[derive(Clone, Default)]
struct Scanner<'a> {
    stack: Vec<(&'a str, u32)>,
    opaque_end: Option<&'static str>,
    lines: usize,
}

impl<'a> Scanner<'a> {
    /// True only at the explicit end of a recovered Preview document.
    fn feed<'s: 'a>(
        &mut self,
        lines: impl Iterator<Item = &'s str>,
        recover: bool,
        notes: &mut Vec<String>,
        visit: &mut dyn FnMut(usize, u32, Syntax<'s>),
    ) -> Result<bool, ParseError> {
        let stack = &mut self.stack;
        for line in lines {
            let line = line.strip_suffix('\r').unwrap_or(line);
            if self.lines == u32::MAX as usize {
                return Err(ParseError {
                    message: format!(
                        "The file exceeds {} lines. Split it into smaller LyX documents and retry.",
                        u32::MAX
                    ),
                });
            }
            self.lines += 1;
            let line_number = self.lines;
            let source_line = line_number as u32;
            let depth = stack.len();
            if let Some(closer) = self.opaque_end {
                if line == closer {
                    self.opaque_end = None;
                    stack.pop();
                } else {
                    visit(depth, source_line, Syntax::Text(line));
                }
                continue;
            }

            if let Some((tag, args)) = parse_begin(line) {
                check_opener(depth, line_number)?;
                self.opaque_end = match (tag, args.map(str::trim)) {
                    ("preamble", _) => Some(r"\end_preamble"),
                    ("inset", Some("Formula" | "ERT")) => Some(r"\end_inset"),
                    _ => None,
                };
                visit(
                    depth,
                    source_line,
                    Syntax::Block {
                        tag,
                        args,
                        is_begin_variant: true,
                    },
                );
                stack.push((tag, source_line));
                continue;
            }

            if let Some(tag) = parse_end(line) {
                let expected = stack.last().map(|&(tag, _)| tag);
                if expected == Some(tag) {
                    stack.pop();
                } else if recover {
                    // A document terminator also ends a Preview with no open document.
                    let ancestor = stack.iter().rposition(|&(name, _)| name == tag);
                    if ancestor.is_some() || tag == "document" {
                        let keep = ancestor.map_or(0, |index| index + 1);
                        for (name, opened) in stack.drain(keep..).rev() {
                            notes.push(format!("unclosed {name} (opened at line {opened})"));
                        }
                        stack.pop();
                    } else if tag != "inset" {
                        notes.push(format!("skipped extra \\end_{tag} at line {line_number}"));
                    } else {
                        return Err(mismatched_end(expected, tag, line_number));
                    }
                } else {
                    return Err(mismatched_end(expected, tag, line_number));
                }
                if recover && tag == "document" {
                    return Ok(true);
                }
                continue;
            }

            if let Some((key, value)) = parse_prop(line) {
                if key == "index" || key == "branch" || key == "modules" {
                    check_opener(depth, line_number)?;
                    visit(
                        depth,
                        source_line,
                        Syntax::Block {
                            tag: key,
                            args: value,
                            is_begin_variant: false,
                        },
                    );
                    stack.push((key, source_line));
                } else {
                    visit(depth, source_line, Syntax::Property { key, value });
                }
            } else {
                visit(depth, source_line, Syntax::Text(line));
            }
        }

        Ok(false)
    }

    fn finish(self) -> Result<(), ParseError> {
        if let Some(&(tag, opened)) = self.stack.last() {
            return Err(ParseError {
                message: format!("Unclosed tag: {tag} (opened at line {opened})"),
            });
        }
        Ok(())
    }
}

fn mismatched_end(expected: Option<&str>, tag: &str, line: usize) -> ParseError {
    let message = match expected {
        Some(open) => format!("Mismatched end tag: expected {open}, got {tag} at line {line}"),
        None => format!("Unexpected \\end_{tag} at line {line}: no block is open."),
    };
    ParseError { message }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_missing_hash_header() {
        let err = parse("\\begin_document\n\\end_document", false).unwrap_err();
        assert_eq!(
            err.message,
            "Invalid LyX file format. Expected '#' comment header."
        );
    }

    #[test]
    fn snippet_skips_header_guard() {
        parse("\\begin_layout Standard\n\\end_layout", true).unwrap();
    }

    #[test]
    fn mismatched_end_tag() {
        let src = "#x\n\\begin_layout Standard\n\\end_document";
        let err = parse(src, false).unwrap_err();
        assert_eq!(
            err.message,
            "Mismatched end tag: expected layout, got document at line 3"
        );
    }

    #[test]
    fn mismatched_end_with_empty_stack() {
        let src = "#x\n\\end_layout";
        let err = parse(src, false).unwrap_err();
        assert_eq!(
            err.message,
            "Unexpected \\end_layout at line 2: no block is open."
        );
    }

    #[test]
    fn unclosed_tag() {
        let src = "#x\n\\begin_layout Standard";
        let err = parse(src, false).unwrap_err();
        assert_eq!(err.message, "Unclosed tag: layout (opened at line 2)");
    }

    fn mini(body: &str) -> String {
        format!(
            "#LyX\n\\lyxformat 643\n\\begin_document\n\\begin_header\n\\textclass article\n\\end_header\n\\begin_body\n{body}\\end_body\n\\end_document\n"
        )
    }

    #[test]
    fn recovering_unclosed_layout_with_end_document() {
        let src = mini("\\begin_layout Standard\nHello\n");
        parse(&src, false).unwrap_err();
        let recovered = parse_recovering(&src).expect("LyX would open this");
        assert!(recovered.structure_recovered());
        assert!(
            recovered
                .notes
                .iter()
                .any(|n| n == "unclosed layout (opened at line 8)"),
            "notes: {:?}",
            recovered.notes
        );
    }

    #[test]
    fn recovering_missing_end_body() {
        let src = "#LyX\n\\lyxformat 643\n\\begin_document\n\\begin_header\n\\textclass article\n\\end_header\n\\begin_body\n\\begin_layout Standard\nHi\n\\end_layout\n\\end_document\n";
        parse(src, false).unwrap_err();
        let recovered = parse_recovering(src).expect("LyX ignores end_body");
        assert!(recovered.structure_recovered());
    }

    #[test]
    fn recovering_extra_end_layout() {
        let src = mini("\\begin_layout Standard\nHi\n\\end_layout\n\\end_layout\n");
        parse(&src, false).unwrap_err();
        let recovered = parse_recovering(&src).expect("LyX skips extra end_layout");
        assert!(
            recovered
                .notes
                .iter()
                .any(|n| n == "skipped extra \\end_layout at line 11"),
            "notes: {:?}",
            recovered.notes
        );
    }

    #[test]
    fn recovering_refuses_no_end_document() {
        let src = "#LyX\n\\lyxformat 643\n\\begin_document\n\\begin_layout Standard\nHi";
        let err = parse_recovering(src).unwrap_err();
        assert!(
            err.message.contains("ended unexpectedly"),
            "{}",
            err.message
        );
    }

    #[test]
    fn recovering_refuses_stray_end_inset() {
        let src = mini("\\end_inset\n\\begin_layout Standard\nHi\n\\end_layout\n");
        let err = parse_recovering(&src).unwrap_err();
        assert!(err.message.contains("inset"), "{}", err.message);
    }

    #[test]
    fn recovering_lyxformat_without_hash_header() {
        let src = "\\lyxformat 643\n\\begin_document\n\\begin_header\n\\textclass article\n\\end_header\n\\begin_body\n\\begin_layout Standard\nHi\n\\end_layout\n\\end_body\n\\end_document\n";
        parse(src, false).unwrap_err();
        let recovered = parse_recovering(src).expect("LyX opens lyxformat without #");
        assert!(!recovered.structure_recovered());
    }

    #[test]
    fn recovering_refuses_no_lyxformat_without_hash() {
        let err = parse_recovering("\\begin_document\n\\end_document\n").unwrap_err();
        assert!(err.message.contains("lyxformat"), "{}", err.message);
    }
}
