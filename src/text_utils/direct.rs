//! A paragraph search uses the saved runs directly. The public concatenation
//! API also supports recursion and returns independently editable snapshots.

#[cfg(test)]
mod tests;

use super::literal::Literal;
use super::{
    ChangeContext, TextRegion, TraversalState, advance_traversal_state, create_traversal_state,
    enter_traversal_state, is_change_marker_key, traversal_region,
};
use crate::ast::{Document, NodeId, Syntax};
use crate::registry::is_inline_style_key;
use crate::traversal::TraversalIndex;
use std::borrow::Cow;
use std::collections::VecDeque;
use std::ops::Range;
use std::rc::Rc;

/// Direct value edits do not filter by style. Stream the same physical
/// runs as a search, without retaining the style history of the paragraph.
pub(crate) fn prose_runs<'a>(
    doc: &'a Document,
    parent: NodeId,
    inherited: Option<&TraversalState>,
) -> impl Iterator<Item = (usize, &'a str, TextRegion)> {
    let mut changes =
        ChangeContext::within(inherited.map_or(TextRegion::Current, traversal_region));
    doc.children(parent)
        .iter()
        .enumerate()
        .filter_map(move |(index, &child)| {
            let kind = doc.kind(child);
            if let Syntax::Property { key, .. } = kind {
                changes.advance(key);
            }
            Some((index, kind.prose_text()?, changes.region()))
        })
}

pub(crate) fn accepted_text<'a>(
    doc: &'a Document,
    parent: NodeId,
    inherited: Option<&TraversalState>,
) -> Cow<'a, str> {
    let mut runs = prose_runs(doc, parent, inherited)
        .filter_map(|(_, text, region)| (region != TextRegion::Deleted).then_some(text));
    let mut text = Cow::Borrowed(runs.next().unwrap_or(""));
    for run in runs {
        text.to_mut().push_str(run);
    }
    text
}

enum Snapshot<'a> {
    Saved(&'a TraversalState),
    Local(Rc<TraversalState>),
}

pub(crate) struct TextRun<'a> {
    pub child_index: usize,
    pub text: &'a str,
    snapshot: Snapshot<'a>,
    // Text on opposite sides of a block cannot form a single phrase.
    section: usize,
}

impl TextRun<'_> {
    pub fn state(&self) -> &TraversalState {
        match &self.snapshot {
            Snapshot::Saved(state) => state,
            Snapshot::Local(state) => state,
        }
    }
}

pub(crate) fn text_runs<'a>(
    doc: &'a Document,
    parent: NodeId,
    include_deleted: bool,
    inherited: Option<&TraversalState>,
    traversal: Option<&'a TraversalIndex>,
) -> impl Iterator<Item = TextRun<'a>> + 'a {
    let children = doc.children(parent);
    // Non-paragraph text (such as inset parameters) has no index. A second
    // edit in the same paragraph may also have introduced new children.
    let saved = traversal.filter(|index| {
        matches!(doc.kind(parent), Syntax::Block { tag: "layout", .. })
            && children.iter().all(|id| index.get(id).is_some())
    });
    let mut local = saved
        .is_none()
        .then(|| Rc::new(inherited.map_or_else(create_traversal_state, enter_traversal_state)));
    let mut section = 0;
    children
        .iter()
        .enumerate()
        .filter_map(move |(child_index, id)| {
            match doc.kind(*id) {
                kind if let Some(text) = kind.prose_text() => {
                    let snapshot = match &local {
                        Some(state) => Snapshot::Local(Rc::clone(state)),
                        None => Snapshot::Saved(
                            saved
                                .and_then(|index| index.get(id))
                                .expect("verified saved children"),
                        ),
                    };
                    let run = TextRun {
                        child_index,
                        text,
                        snapshot,
                        section,
                    };
                    if include_deleted || traversal_region(run.state()) != TextRegion::Deleted {
                        return Some(run);
                    }
                }
                Syntax::Property { key, value }
                    if let Some(state) = &mut local
                        && (is_change_marker_key(key) || is_inline_style_key(key)) =>
                {
                    advance_traversal_state(Rc::make_mut(state), key, value);
                }
                Syntax::Block { .. } => section += 1,
                _ => {}
            }
            None
        })
}

/// A literal hit retains only the runs it intersects. All offsets are byte
/// offsets in the same projected paragraph, including matches across styles.
pub(crate) struct TextMatch<'a> {
    pub bytes: Range<usize>,
    pub runs: &'a [TextRun<'a>],
    pub crossed_block: bool,
    first_byte: usize,
}

impl TextMatch<'_> {
    pub fn locate(&self, pos: usize) -> (&TextRun<'_>, usize) {
        debug_assert!(self.bytes.contains(&pos));
        let mut offset = pos - self.first_byte;
        for run in self.runs {
            if offset < run.text.len() {
                return (run, offset);
            }
            offset -= run.text.len();
        }
        unreachable!("the position is within this match")
    }
}

/// Only the runs covered by a partial match and the line being scanned
/// are needed. Discarding an out-of-scope candidate must still allow an
/// overlapping one, including when a candidate crosses an inset.
pub(crate) fn direct_text_matches<'a, T>(
    mut segments: impl Iterator<Item = TextRun<'a>> + 'a,
    needle: &'a str,
    mut select: impl FnMut(TextMatch<'_>) -> Option<T> + 'a,
) -> impl Iterator<Item = T> + 'a {
    let mut first = segments.next();
    let mut segments = segments.peekable();
    let pattern = segments.peek().is_some().then(|| Literal::new(needle));
    let mut window = VecDeque::<TextRun<'a>>::new();
    let mut start = 0;
    let mut scanned = 0;
    let mut matched = 0;
    let mut at = 0;
    std::iter::from_fn(move || {
        if needle.is_empty() {
            return None;
        }
        let Some(pattern) = &pattern else {
            // Single-line prose can be searched directly in the saved file.
            let run = first.as_ref()?;
            while let Some(delta) = run.text[at..].find(needle) {
                let begin = at + delta;
                let end = begin + needle.len();
                if let Some(hit) = select(TextMatch {
                    bytes: begin..end,
                    runs: std::slice::from_ref(run),
                    crossed_block: false,
                    first_byte: 0,
                }) {
                    at = end;
                    return Some(hit);
                }
                at = run.text.ceil_char_boundary(begin + 1);
            }
            return None;
        };
        loop {
            if window.back().is_none_or(|run| at == run.text.len()) {
                discard_before(&mut window, &mut start, scanned - matched);
                window.push_back(first.take().or_else(|| segments.next())?);
                at = 0;
            }
            let remaining = &window.back().unwrap().text.as_bytes()[at..];
            let hit = pattern.advance(remaining, &mut matched);
            let consumed = hit.unwrap_or(remaining.len());
            at += consumed;
            scanned += consumed;
            if hit.is_none() {
                continue;
            }
            let begin = scanned - needle.len();
            discard_before(&mut window, &mut start, begin);
            let runs = window.make_contiguous();
            let crossed_block = runs[0].section != runs[runs.len() - 1].section;
            if let Some(item) = select(TextMatch {
                bytes: begin..scanned,
                runs,
                crossed_block,
                first_byte: start,
            }) {
                if !crossed_block {
                    matched = 0;
                }
                return Some(item);
            }
        }
    })
}

fn discard_before(window: &mut VecDeque<TextRun<'_>>, start: &mut usize, byte: usize) {
    while let Some(run) = window.front()
        && *start + run.text.len() <= byte
    {
        *start += run.text.len();
        window.pop_front();
    }
}
