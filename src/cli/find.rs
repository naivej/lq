//! `lq find` searches accepted prose in document order.

use super::common::{CliError, ParsedArgs, assert_no_selector_mistakes, print_json};
use crate::address::{build_query_index, node_selector};
use crate::ast::{Document, NodeId, NodeKind};
use crate::prose::{Prose, ProseProjection};
use crate::query::{group_non_output_scope, parse_selector, query_groups};
use crate::text_utils::{
    NonOutputIndex, NonOutputScope, TextRegion, TraversalState, advance_traversal_state,
    create_traversal_state, enter_traversal_state, find_body, inset_args, traversal_region,
};
use regex::{Regex, RegexBuilder};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::ops::Range;

enum Pattern<'a> {
    Literal(&'a str),
    Regex(Regex),
}

impl<'a> Pattern<'a> {
    fn new(pattern: &'a str, regex: bool, ignore_case: bool) -> Result<Self, CliError> {
        if pattern.is_empty() {
            return Err(CliError::new(
                "INVALID_PATTERN",
                "Enter a non-empty search pattern.",
            ));
        }
        if !regex && !ignore_case {
            return Ok(Self::Literal(pattern));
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

    fn matches<'b>(&'b self, text: &'b str, word: bool) -> impl Iterator<Item = Range<usize>> + 'b {
        let mut cursor = Some(0);
        std::iter::from_fn(move || {
            while let Some(from) = cursor {
                let span = match self {
                    Self::Literal(needle) => {
                        let start = from + text[from..].find(needle)?;
                        start..start + needle.len()
                    }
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

fn scoped_nodes(
    doc: &Document,
    selector: &str,
    visibility: &NonOutputIndex,
) -> Result<HashSet<NodeId>, CliError> {
    fn collect(
        doc: &Document,
        node: NodeId,
        visibility: &NonOutputIndex,
        scope: &NonOutputScope<'_>,
        visited: &mut HashSet<NodeId>,
    ) {
        if scope.permits(doc, visibility, node) && visited.insert(node) {
            for &child in &doc.node(node).children {
                collect(doc, child, visibility, scope, visited);
            }
        }
    }

    assert_no_selector_mistakes(Some(selector))?;
    let invalid_selector =
        |e: crate::query::QueryError| CliError::new("INVALID_SELECTOR", e.message);
    let groups = parse_selector(selector).map_err(invalid_selector)?;
    let roots = query_groups(doc, &groups, visibility, false).map_err(invalid_selector)?;
    let mut selected = HashSet::new();
    for (group, roots) in groups.iter().zip(roots) {
        let scope = group_non_output_scope(group);
        let mut visited = HashSet::new();
        for root in roots {
            collect(doc, root, visibility, &scope, &mut visited);
        }
        selected.extend(visited);
    }
    Ok(selected)
}

fn visit_owners(
    doc: &Document,
    nodes: &[NodeId],
    inherited: &TraversalState,
    visit: &mut impl FnMut(NodeId, &TraversalState),
) {
    let mut state = enter_traversal_state(inherited);
    for &node in nodes {
        match &doc.node(node).kind {
            NodeKind::Property { key, value } => {
                advance_traversal_state(&mut state, key, value.as_deref());
            }
            NodeKind::Block { tag, .. }
                if traversal_region(&state) != TextRegion::Deleted
                    && !matches!(tag.as_str(), "header" | "preamble") =>
            {
                let ert = inset_args(doc, node) == Some("ERT");
                if tag == "layout" || ert {
                    visit(node, &state);
                }
                if !ert {
                    visit_owners(doc, &doc.node(node).children, &state, visit);
                }
            }
            _ => {}
        }
    }
}

fn match_values(projection: &ProseProjection, pattern: &Pattern<'_>, word: bool) -> Vec<Value> {
    let mut matches = Vec::new();
    for run in &projection.runs {
        let text = &projection.text[run.bytes.clone()];
        let mut cursor_byte = 0;
        let mut cursor_char = run.chars.start;
        for span in pattern.matches(text, word) {
            let found = &text[span.clone()];
            let start = cursor_char + text[cursor_byte..span.start].chars().count();
            let end = start + found.chars().count();
            matches.push(json!({ "match": found, "start": start, "end": end }));
            cursor_byte = span.end;
            cursor_char = end;
        }
    }
    matches
}

pub(super) fn run_find(doc: &Document, flags: &ParsedArgs) -> Result<(), CliError> {
    let pattern = Pattern::new(
        &flags.positional[1],
        flags.bool("regex"),
        flags.bool("ignore-case"),
    )?;
    let word = flags.bool("word");
    let count_only = flags.bool("count");
    let index = build_query_index(doc, doc.root());
    let selected = flags
        .str("scope")
        .map(|scope| scoped_nodes(doc, scope, &index.visibility))
        .transpose()?;
    let prose = Prose::new(doc);
    let mut paragraphs = Vec::new();
    let mut count = 0;
    visit_owners(
        doc,
        &find_body(doc),
        &create_traversal_state(),
        &mut |node, state| {
            let eligible = selected.as_ref().map_or_else(
                || index.visibility.is_visible(node),
                |set| set.contains(&node),
            );
            if !eligible {
                return;
            }
            let projection = prose.project(node, state);
            if count_only {
                if projection.runs.iter().any(|run| {
                    pattern
                        .matches(&projection.text[run.bytes.clone()], word)
                        .next()
                        .is_some()
                }) {
                    count += 1;
                }
            } else {
                let matches = match_values(&projection, &pattern, word);
                if !matches.is_empty() {
                    paragraphs.push(json!({
                        "at": node_selector(doc, node, &index),
                        "text": projection.text,
                        "matches": matches,
                    }));
                }
            }
        },
    );
    if count_only {
        print_json(json!({ "count": count }));
    } else {
        print_json(json!({ "paragraphs": paragraphs }));
    }
    Ok(())
}
