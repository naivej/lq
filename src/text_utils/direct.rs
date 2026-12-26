//! A paragraph search uses the saved runs directly. The public concatenation
//! API also supports recursion and returns independently editable snapshots.

use super::{
    ChangeContext, TextRegion, TraversalState, advance_traversal_state, create_traversal_state,
    enter_traversal_state, is_change_marker_key, traversal_region,
};
use crate::ast::{Document, NodeId, NodeKind};
use crate::registry::is_inline_style_key;
use crate::traversal::TraversalIndex;
use std::borrow::Cow;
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
    doc.node(parent)
        .children
        .iter()
        .enumerate()
        .filter_map(move |(index, &child)| {
            let kind = &doc.node(child).kind;
            if let NodeKind::Property { key, .. } = kind {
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
    pub skipped_before: bool,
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
) -> Vec<TextRun<'a>> {
    let children = &doc.node(parent).children;
    // Non-paragraph text (such as inset parameters) has no index. A second
    // edit in the same paragraph may also have introduced new children.
    let saved = traversal.filter(|index| {
        matches!(&doc.node(parent).kind, NodeKind::Block {tag, ..} if tag == "layout")
            && children.iter().all(|id| index.get(id).is_some())
    });
    let mut local = saved
        .is_none()
        .then(|| Rc::new(inherited.map_or_else(create_traversal_state, enter_traversal_state)));
    let mut runs = Vec::new();
    let mut section = 0;
    let mut skipped_before = false;
    for (child_index, id) in children.iter().enumerate() {
        match &doc.node(*id).kind {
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
                    skipped_before,
                };
                skipped_before =
                    !include_deleted && traversal_region(run.state()) == TextRegion::Deleted;
                if !skipped_before {
                    runs.push(run);
                }
            }
            NodeKind::Property { key, value }
                if let Some(state) = &mut local
                    && (is_change_marker_key(key) || is_inline_style_key(key)) =>
            {
                advance_traversal_state(Rc::make_mut(state), key, value.as_deref());
            }
            NodeKind::Block { .. } => section += 1,
            _ => {}
        }
    }
    runs
}

pub(crate) fn joined_text<'a>(runs: &[TextRun<'a>]) -> Cow<'a, str> {
    match runs {
        [] => Cow::Borrowed(""),
        [run] => Cow::Borrowed(run.text),
        _ => {
            let mut text = String::with_capacity(runs.iter().map(|run| run.text.len()).sum());
            text.extend(runs.iter().map(|run| run.text));
            Cow::Owned(text)
        }
    }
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

#[derive(Default)]
struct SegmentCursor {
    index: usize,
    offset: usize,
}

impl SegmentCursor {
    fn advance(&mut self, runs: &[TextRun<'_>], byte: usize) {
        while self.offset + runs[self.index].text.len() <= byte {
            self.offset += runs[self.index].text.len();
            self.index += 1;
        }
    }
}

/// Search one owner's direct text, reporting hits interrupted by a child block.
/// A fixed-size needle advances both endpoints monotonically, even if a rejected
/// candidate overlaps the next one. Neither cursor revisits a run.
pub(crate) fn direct_text_matches<'a>(
    segments: &'a [TextRun<'a>],
    text: &'a str,
    needle: &'a str,
    mut in_scope: impl FnMut(&[TextRun<'_>]) -> bool + 'a,
) -> impl Iterator<Item = TextMatch<'a>> + 'a {
    let mut pos = 0;
    let mut first = SegmentCursor::default();
    let mut last = SegmentCursor::default();
    std::iter::from_fn(move || {
        while !needle.is_empty() {
            let start = pos + text[pos..].find(needle)?;
            let end = start + needle.len();
            first.advance(segments, start);
            last.advance(segments, end - 1);
            let runs = &segments[first.index..=last.index];
            let crossed_block = segments[first.index].section != segments[last.index].section;
            let accepted = !crossed_block && in_scope(runs);
            pos = if accepted {
                end
            } else {
                text.ceil_char_boundary(start + 1)
            };
            if accepted || crossed_block {
                return Some(TextMatch {
                    bytes: start..end,
                    runs,
                    crossed_block,
                    first_byte: first.offset,
                });
            }
        }
        None
    })
}
