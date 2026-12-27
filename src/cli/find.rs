//! `lq find` searches accepted prose in document order.

mod scan;

use super::common::{
    CliError, ParsedArgs, print_json, read_lyx_source, scoped_nodes, visit_lyx_windows,
};
use crate::address::{QueryIndex, build_query_index, node_selector};
use crate::annotated::Sequence;
use crate::ast::{Document, NodeId, Syntax};
use crate::prose::{ErtLines, Prose, search_text};
use crate::query::{ScanPlan, ScopedNodes};
use crate::text_utils::{ChangeContext, NonOutputIndex, find_body, inset_args, literal::Literal};
use regex::{Regex, RegexBuilder};
use serde::{Serialize, Serializer, ser::SerializeSeq};
use serde_json::json;
use std::borrow::Cow;
use std::ops::Range;

enum Pattern<'a> {
    Literal(Box<Literal<'a>>),
    Regex(Regex),
}

impl<'a> Pattern<'a> {
    fn from_flags(flags: &'a ParsedArgs) -> Result<Self, CliError> {
        Self::new(
            &flags.positional[1],
            flags.bool("regex"),
            flags.bool("ignore-case"),
        )
    }

    fn new(pattern: &'a str, regex: bool, ignore_case: bool) -> Result<Self, CliError> {
        if pattern.is_empty() {
            return Err(CliError::new(
                "INVALID_PATTERN",
                "Enter a non-empty search pattern.",
            ));
        }
        if !regex && !ignore_case {
            return Ok(Self::Literal(Box::new(Literal::new(pattern))));
        }
        let expression = if regex {
            std::borrow::Cow::Borrowed(pattern)
        } else {
            std::borrow::Cow::Owned(regex::escape(pattern))
        };
        RegexBuilder::new(&expression)
            .case_insensitive(ignore_case)
            .build()
            .map(Self::Regex)
            .map_err(|error| {
                let hint = if regex {
                    " Omit '--regex' to search for literal text."
                } else {
                    " Try a shorter pattern or search with case sensitivity."
                };
                CliError::new("INVALID_PATTERN", format!("{error}{hint}"))
            })
    }

    fn matches<'b>(
        &'b self,
        text: &'b str,
        word: bool,
    ) -> impl Iterator<Item = Range<usize>> + Clone + 'b {
        let mut cursor = Some(0);
        std::iter::from_fn(move || {
            while let Some(from) = cursor {
                let span = match self {
                    Self::Literal(literal) => literal.find(text, from)?,
                    Self::Regex(regex) => regex.find_at(text, from)?.range(),
                };
                if !span.is_empty() && (!word || has_word_boundaries(text, &span)) {
                    cursor = Some(span.end);
                    return Some(span);
                }
                // Search from the next scalar even when this candidate overlaps a later word.
                cursor = text[span.start..]
                    .chars()
                    .next()
                    .map(|ch| span.start + ch.len_utf8());
            }
            None
        })
    }
}

fn has_word_boundaries(text: &str, span: &Range<usize>) -> bool {
    text[..span.start]
        .char_indices()
        .next_back()
        .is_none_or(|(index, _)| is_lyx_word_separator(text, index))
        && is_lyx_word_separator(text, span.end)
}

fn is_lyx_word_separator(text: &str, index: usize) -> bool {
    let Some(ch) = text[index..].chars().next() else {
        return true;
    };
    if matches!(ch, '-' | '\'') {
        let prev = text[..index].chars().next_back();
        let next = text[index + ch.len_utf8()..].chars().next();
        return prev.is_none_or(char::is_whitespace) && next.is_none_or(char::is_whitespace);
    }
    !ch.is_alphabetic() && !ch.is_ascii_digit()
}

/// Count matching owners without producing markers, Unicode offsets, source
/// slices or hits. Only join pieces that are part of the same searchable run.
#[derive(Default)]
struct Search<'a> {
    run: Cow<'a, str>,
    prefix: usize,
    ert: Option<ErtLines>,
    matched: bool,
}

impl<'a> Search<'a> {
    fn new(ert: bool) -> Self {
        Self {
            ert: ert.then(ErtLines::default),
            ..Self::default()
        }
    }

    fn push(&mut self, text: &'a str, pattern: &Pattern<'_>, word: bool) {
        if !word && let Pattern::Literal(literal) = pattern {
            self.matched |= literal.advance(text.as_bytes(), &mut self.prefix).is_some();
        } else if self.run.is_empty() {
            self.run = Cow::Borrowed(text);
        } else if !text.is_empty() {
            self.run.to_mut().push_str(text);
        }
    }

    fn node(&mut self, kind: Syntax<'a>, accepted: bool, pattern: &Pattern<'_>, word: bool) {
        if self.matched {
            return;
        }
        if let Some(lines) = &mut self.ert {
            if let Syntax::Text(text) = kind
                && let Some(part) = lines.next(text)
            {
                self.push(part, pattern, word);
            }
        } else if search_text(kind, accepted, |text| self.push(text, pattern, word)).is_some() {
            self.finish(pattern, word);
        }
    }

    /// Regex anchors and LyX word separators need the complete run.
    /// Plain literals carry just the matched prefix across reads.
    fn save(self) -> Search<'static> {
        Search {
            run: Cow::Owned(self.run.into_owned()),
            prefix: self.prefix,
            ert: self.ert,
            matched: self.matched,
        }
    }

    fn finish(&mut self, pattern: &Pattern<'_>, word: bool) -> bool {
        self.matched |= !self.run.is_empty() && pattern.matches(&self.run, word).next().is_some();
        self.run = Cow::default();
        self.prefix = 0;
        self.matched
    }
}

fn matches_owner(doc: &Document, node: NodeId, pattern: &Pattern<'_>, word: bool) -> bool {
    let mut search = Search::new(inset_args(doc, node) == Some("ERT"));
    let mut state = ChangeContext::CURRENT;
    for &child in doc.children(node) {
        let kind = doc.kind(child);
        search.node(kind, !state.deleted(), pattern, word);
        if search.matched {
            return true;
        }
        if let Syntax::Property { key, .. } = kind {
            state.advance(key);
        }
    }
    search.finish(pattern, word)
}

/// Yield each accepted layout or raw TeX block before its nested owners.
fn owners<'a>(
    doc: &'a Document,
    body: &'a [NodeId],
    visibility: &'a NonOutputIndex,
    selected: Option<&'a ScopedNodes>,
) -> impl Iterator<Item = NodeId> + 'a {
    let mut pending = vec![(body.iter(), ChangeContext::CURRENT)];
    std::iter::from_fn(move || {
        loop {
            let (nodes, state) = pending.last_mut()?;
            let Some(&node) = nodes.next() else {
                pending.pop();
                continue;
            };
            match doc.kind(node) {
                Syntax::Property { key, .. } => state.advance(key),
                Syntax::Block { tag, .. }
                    if !state.deleted() && !matches!(tag, "header" | "preamble") =>
                {
                    let ert = inset_args(doc, node) == Some("ERT");
                    let eligible = (tag == "layout" || ert)
                        && selected
                            .map_or_else(|| visibility.is_visible(node), |set| set.contains(node));
                    if !ert {
                        let child_state = state.enter();
                        pending.push((doc.children(node).iter(), child_state));
                    }
                    if eligible {
                        return Some(node);
                    }
                }
                _ => {}
            }
        }
    })
}

#[derive(Clone, Serialize)]
struct Hit<'a> {
    #[serde(rename = "match")]
    text: &'a str,
    start: usize,
    end: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    line: Option<u32>,
}

struct Query<'a> {
    pattern: &'a Pattern<'a>,
    word: bool,
    source_lines: bool,
}

impl Query<'_> {
    fn hits<'a>(
        &'a self,
        text: &'a str,
        mut cursor_char: usize,
        line: impl Fn(usize) -> Option<u32> + Clone + 'a,
    ) -> impl Iterator<Item = Hit<'a>> + Clone + 'a {
        let mut cursor_byte = 0;
        self.pattern.matches(text, self.word).map(move |span| {
            let found = &text[span.clone()];
            let start = cursor_char + text[cursor_byte..span.start].chars().count();
            let end = start + found.chars().count();
            cursor_byte = span.end;
            cursor_char = end;
            Hit {
                text: found,
                start,
                end,
                line: if self.source_lines { line(start) } else { None },
            }
        })
    }

    fn plain<S: SerializeSeq>(
        &self,
        paragraphs: &mut S,
        at: String,
        text: &str,
        owner: u32,
        line: u32,
    ) -> Result<(), S::Error> {
        paragraphs.serialize_element(&Paragraph {
            at,
            text,
            matches: Sequence(|| self.hits(text, 0, |_| Some(line))),
            line: self.source_lines.then_some(owner),
        })
    }

    fn paragraph<S: SerializeSeq>(
        &self,
        paragraphs: &mut S,
        doc: &Document,
        prose: &Prose<'_>,
        node: NodeId,
        address: impl FnOnce() -> String,
    ) -> Result<(), S::Error> {
        let projection = prose.accepted(node);
        // A pasted paragraph can have millions of hits. Keep one lookahead
        // to omit nonmatching owners, then write the rest directly to JSON.
        let mut matches = projection
            .runs
            .iter()
            .flat_map(|run| {
                self.hits(
                    &projection.text[run.bytes.clone()],
                    run.chars.start,
                    move |start| {
                        let slice = run
                            .sources
                            .partition_point(|slice| slice.chars.end <= start);
                        doc.line(run.sources.get(slice)?.node)
                    },
                )
            })
            .peekable();
        if matches.peek().is_some() {
            paragraphs.serialize_element(&Paragraph {
                at: address(),
                text: &projection.text,
                matches: Sequence(|| matches.clone()),
                line: self.source_lines.then(|| doc.line(node)).flatten(),
            })?;
        }
        Ok(())
    }
}

#[derive(Serialize)]
struct Paragraph<'a, M> {
    at: String,
    text: &'a str,
    matches: M,
    #[serde(skip_serializing_if = "Option::is_none")]
    line: Option<u32>,
}

#[derive(Serialize)]
struct Output<T> {
    paragraphs: T,
}

struct Paragraphs<'a> {
    doc: &'a Document,
    index: &'a QueryIndex,
    selected: Option<&'a ScopedNodes>,
    query: Query<'a>,
}

impl Serialize for Paragraphs<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut paragraphs = serializer.serialize_seq(None)?;
        let prose = Prose::new(self.doc);
        let body = find_body(self.doc);
        for node in owners(self.doc, &body, &self.index.visibility, self.selected) {
            self.query
                .paragraph(&mut paragraphs, self.doc, &prose, node, || {
                    node_selector(self.doc, node, self.index)
                })?;
        }
        paragraphs.end()
    }
}

fn print_hits<T: Serialize>(
    count: bool,
    total: usize,
    excerpts: impl FnOnce() -> Result<T, crate::parser::ParseError>,
) -> Result<(), CliError> {
    if count {
        print_json(json!({ "count": total }));
    } else if total == 0 {
        print_json(json!({ "paragraphs": [] }));
    } else {
        let paragraphs = excerpts().map_err(|e| CliError::new("PARSE_ERROR", e.message))?;
        print_json(Output { paragraphs });
    }
    Ok(())
}

pub(super) fn run_find(
    file_path: &str,
    flags: &ParsedArgs,
    source_lines: bool,
) -> Result<(), CliError> {
    let error = |e: crate::parser::ParseError| CliError::new("PARSE_ERROR", e.message);
    let count = flags.bool("count");
    let word = flags.bool("word");
    let scope = flags.str("scope");
    let blocks = scope.and_then(|raw| ScanPlan::parse(raw, true));
    let streamable = scope.is_none() || blocks.is_some();
    let pattern = Pattern::from_flags(flags);
    if streamable && let Ok(pattern) = &pattern {
        let mut capture = scan::Capture::default();
        if let Some(mut search) = scan::WindowSearch::new(
            pattern,
            word,
            blocks.as_ref(),
            (!count).then_some(&mut capture),
        ) && visit_lyx_windows(file_path, true, |window| search.visit(window))?
            && let Some(total) = search.finish()
        {
            let query = Query {
                pattern,
                word,
                source_lines,
            };
            return print_hits(count, total, || capture.excerpts(query));
        }
    }
    let source = read_lyx_source(file_path)?;
    let mut hits = Vec::new();
    if streamable
        && let Ok(pattern) = &pattern
        && let Some((total, hidden)) = scan::search(
            &source,
            pattern,
            word,
            blocks.as_ref(),
            (!count).then_some(&mut hits),
        )
        .map_err(error)?
    {
        let query = Query {
            pattern,
            word,
            source_lines,
        };
        return print_hits(count, total, || {
            scan::excerpts(&source, &mut hits, query, hidden)
        });
    }
    // Arbitrary scopes and fragments require the general query engine.
    // Keep parse errors ahead of invalid patterns for broken documents.
    let doc = crate::parser::parse_saved(source.into(), false)
        .map_err(error)?
        .document;
    let pattern = pattern?;
    let index = (!count).then(|| build_query_index(&doc, doc.root()));
    let visibility = match &index {
        Some(index) => &index.visibility,
        None => &NonOutputIndex::new(&doc, doc.root()),
    };
    let selected = scope
        .map(|selector| scoped_nodes(&doc, selector, visibility))
        .transpose()?;
    if let Some(index) = &index {
        print_json(Output {
            paragraphs: Paragraphs {
                doc: &doc,
                index,
                selected: selected.as_ref(),
                query: Query {
                    pattern: &pattern,
                    word,
                    source_lines,
                },
            },
        });
    } else {
        let body = find_body(&doc);
        let count = owners(&doc, &body, visibility, selected.as_ref())
            .filter(|&node| matches_owner(&doc, node, &pattern, word))
            .count();
        print_json(json!({ "count": count }));
    }
    Ok(())
}
