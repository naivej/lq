//! Emit one text paragraph. Font and tracked-change markers describe
//! independent runs. Child insets start a new local change scope.

use super::fonts::Fonts;
use super::insets::render_inset;
use super::mapping::{
    self, AUTHOR_COLOR_COUNT, SKIP_LAYOUT_PROPS, TokenOwner, emit_token, mapping_attrs,
};
use super::{LiveChangeEntry, LiveChangeType, RenderCtx};
use crate::ast::{NodeId, NodeKind};
use crate::html_escape::push_escaped;
use crate::text_utils::{
    TraversalState, advance_traversal_state, create_traversal_state, enter_traversal_state,
    is_change_marker_key, special_char, special_char_spans,
};

/// Keep the first 80 characters after collapsing whitespace, even when
/// a single change spans thousands of runs or contains an entire paste.
#[derive(Default)]
struct Snippet {
    text: String,
    len: usize,
    space: bool,
}

impl Snippet {
    fn push(&mut self, text: &str) {
        for ch in text.chars() {
            if self.len == 80 {
                break;
            }
            if ch.is_whitespace() {
                self.space = self.len != 0;
                continue;
            }
            if self.space {
                self.text.push(' ');
                self.len += 1;
                self.space = false;
                if self.len == 80 {
                    break;
                }
            }
            self.text.push(ch);
            self.len += 1;
        }
    }
}

struct Change {
    index: usize,
    author_id: i32,
    slot: u32,
    snippet: Snippet,
}

struct Inline {
    html: String,
    fonts: Fonts,
    change: Option<Change>,
}

// Keep the visibility decision with the writer. A surviving inset can
// contribute an entire formula or a button without a single text node.
pub(super) struct Paragraph {
    pub html: String,
    pub deleted_only: bool,
}

pub(super) fn paragraph(
    layout: NodeId,
    ctx: &mut RenderCtx<'_>,
    outer: Option<&TraversalState>,
) -> Paragraph {
    let mut state = outer
        .map(enter_traversal_state)
        .unwrap_or_else(create_traversal_state);
    render(layout, &mut state, ctx, None)
}

enum Split<'a> {
    Description(&'a mut String),
    Tie { remaining: usize, mark: char },
}

// InsetIPADeco bisects the plaintext. Count characters before escaping
// them so neither formatting nor HTML entities move the combining mark.
pub(super) fn render_tied_text(
    parent: NodeId,
    state: &mut TraversalState,
    ctx: &mut RenderCtx<'_>,
    mark: char,
) -> String {
    let doc = ctx.doc();
    let len: usize = doc
        .node(parent)
        .children
        .iter()
        .filter_map(|&id| doc.node(id).kind.prose_text())
        .map(|s| s.chars().count())
        .sum();
    render(
        parent,
        state,
        ctx,
        Some(Split::Tie {
            remaining: len / 2,
            mark,
        }),
    )
    .html
}

pub(super) fn render_children(
    parent: NodeId,
    state: &mut TraversalState,
    ctx: &mut RenderCtx<'_>,
) -> String {
    render(parent, state, ctx, None).html
}

pub(super) fn render_description(layout: NodeId, ctx: &mut RenderCtx<'_>) -> (String, String) {
    let mut term = String::new();
    let body = render(
        layout,
        &mut create_traversal_state(),
        ctx,
        Some(Split::Description(&mut term)),
    );
    (term, body.html)
}

fn render(
    parent: NodeId,
    state: &mut TraversalState,
    ctx: &mut RenderCtx<'_>,
    mut split: Option<Split<'_>>,
) -> Paragraph {
    // Hold the source independently of ctx: an inset may temporarily
    // switch its active document while recursively rendering an Include.
    let child_source = ctx.foreign.as_ref().map(|f| f.source.clone());
    let doc = child_source.as_ref().map_or(ctx.ast, |s| &s.doc);
    let mut has_deletion = false;
    let mut has_content = false;
    let mut out = Inline {
        html: String::new(),
        fonts: Fonts::inherited(state),
        change: None,
    };
    for &child in &doc.node(parent).children {
        match &doc.node(child).kind {
            kind if let Some(text) = kind.prose_text() => {
                has_content |= state.deleted_depth == 0 && !text.trim().is_empty();
                out.fonts.open(&mut out.html);
                if let Some(Split::Tie { remaining, mark }) = &mut split {
                    let length = text.chars().count();
                    if *remaining > length {
                        *remaining -= length;
                        out.text(text);
                    } else {
                        let cut = text
                            .char_indices()
                            .nth(*remaining)
                            .map_or(text.len(), |(i, _)| i);
                        out.text(&text[..cut]);
                        out.html.push(*mark);
                        out.text(&text[cut..]);
                        split = None;
                    }
                } else if matches!(split, Some(Split::Description(_)))
                    && state.deleted_depth == 0
                    && let Some((cut, skip)) = description_boundary(text)
                    && let Some(Split::Description(term)) = split.take()
                {
                    out.text(&text[..cut]);
                    out.split_term(term, ctx);
                    if skip != 0 {
                        out.snippet(" ");
                    }
                    out.fonts.open(&mut out.html);
                    out.text(&text[cut + skip..]);
                } else {
                    out.text(text);
                }
            }
            NodeKind::Property { key, value } => {
                if SKIP_LAYOUT_PROPS.contains(&key.as_str()) {
                    continue;
                }
                let value = value.as_deref();
                if key == "SpecialChar" {
                    has_content |= state.deleted_depth == 0;
                    out.fonts.open(&mut out.html);
                    out.special(value.unwrap_or(""));
                } else if key == "backslash" {
                    has_content |= state.deleted_depth == 0;
                    out.fonts.open(&mut out.html);
                    out.text("\\");
                } else {
                    advance_traversal_state(state, key, value);
                    if is_change_marker_key(key) {
                        has_deletion |= state.deleted_depth > 0;
                        out.change_marker(state, ctx);
                    } else {
                        out.fonts.update(key, state, &mut out.html);
                    }
                }
            }
            NodeKind::Block { tag, args, .. } => {
                if state.deleted_depth == 0
                    && tag == "inset"
                    && matches!(
                        args.as_deref().and_then(|s| s.split_whitespace().next()),
                        Some("Newline" | "Separator")
                    )
                    && matches!(split, Some(Split::Description(_)))
                    && let Some(Split::Description(term)) = split.take()
                {
                    out.split_term(term, ctx);
                }
                out.fonts.open(&mut out.html);
                let html = render_inset(child, state, ctx);
                // A label occupies a destination, but draws no content.
                has_content |= state.deleted_depth == 0
                    && !html.is_empty()
                    && args.as_deref().map(str::trim) != Some("CommandInset label");
                out.html.push_str(&html);
                if tag == "inset"
                    && let Some(run) = &mut out.change
                {
                    run.snippet.push("[");
                    run.snippet.push(args.as_deref().unwrap_or("").trim());
                    run.snippet.push("]");
                }
            }
            _ => {}
        }
    }
    let paragraph_break = (out.change.is_some()
        && crate::tracked_changes::paragraph_break_change(doc, parent).is_some())
    .then_some(parent);
    out.end_change(ctx, paragraph_break);
    if let Some(Split::Description(term)) = split {
        *term = std::mem::take(&mut out.html);
    }
    Paragraph {
        html: out.html,
        deleted_only: has_deletion && !has_content,
    }
}

// Paragraph::setBeginOfBody uses the first accepted separator. Spaces
// inside a LyX directive like "\SpecialChar ldots" are not separators.
fn description_boundary(text: &str) -> Option<(usize, usize)> {
    let mut cursor = 0;
    for (start, end, _) in
        special_char_spans(text).chain(std::iter::once((text.len(), text.len(), "")))
    {
        if let Some(offset) = text[cursor..start].find([' ', '\t', '\u{2028}', '\u{2029}']) {
            let cut = cursor + offset;
            let skip = usize::from(text.as_bytes()[cut].is_ascii());
            return Some((cut, skip));
        }
        cursor = end;
    }
    None
}

impl Inline {
    fn split_term(&mut self, term: &mut String, ctx: &RenderCtx<'_>) {
        self.fonts.close(&mut self.html);
        *term = std::mem::take(&mut self.html);
        if let Some(change) = &self.change {
            // Only an accepted insertion can span this boundary. Keep a
            // single token and navigation entry. Both halves share its ref.
            let entry = &ctx.changes[change.index];
            debug_assert_eq!(entry.type_, LiveChangeType::Inserted);
            term.push_str("</ins>");
            self.html = format!(
                r#"<ins class="change-inserted change-author-{}" data-ref="{}">"#,
                change.slot, entry.anchor_id
            );
        }
    }

    fn snippet(&mut self, text: &str) {
        if let Some(run) = &mut self.change {
            run.snippet.push(text);
        }
    }

    fn text(&mut self, text: &str) {
        let mut last = 0;
        for (start, end, name) in special_char_spans(text) {
            self.snippet(&text[last..start]);
            push_escaped(&mut self.html, &text[last..start]);
            self.special(name);
            last = end;
        }
        self.snippet(&text[last..]);
        push_escaped(&mut self.html, &text[last..]);
    }

    fn special(&mut self, name: &str) {
        let glyph = special_char(name);
        self.snippet(glyph);
        self.html
            .push_str(r#"<span class="specialchar" data-lq-text="\SpecialChar "#);
        push_escaped(&mut self.html, name);
        self.html.push_str("\">");
        push_escaped(&mut self.html, glyph);
        self.html.push_str("</span>");
    }

    fn end_change(&mut self, ctx: &mut RenderCtx<'_>, paragraph_break: Option<NodeId>) {
        self.fonts.close(&mut self.html);
        let Some(run) = self.change.take() else {
            return;
        };
        // Changes includes the final mark in each text, while the work area
        // draws a pilcrow only between paragraphs (TextMetrics).
        let glyph =
            paragraph_break.is_some_and(|layout| mapping::has_following_paragraph(ctx, layout));
        let entry = &mut ctx.changes[run.index];
        entry.snippet = run.snippet.text;
        entry.paragraph_break = paragraph_break.is_some();
        let (verb, end) = match entry.type_ {
            LiveChangeType::Inserted => ("Inserted", "</ins>"),
            LiveChangeType::Deleted => ("Deleted", "</del>"),
        };
        if glyph {
            self.html.push_str(&format!(r#"<span class="change-paragraph-break" role="img" aria-label="{verb} paragraph break">¶</span>"#));
        }
        self.html.push_str(end);
    }

    fn change_marker(&mut self, state: &TraversalState, ctx: &mut RenderCtx<'_>) {
        let (type_, author_id, ts) = if state.deleted_depth > 0 {
            (
                LiveChangeType::Deleted,
                state.deleted_author,
                &state.deleted_ts,
            )
        } else if state.inserted_depth > 0 {
            (
                LiveChangeType::Inserted,
                state.inserted_author,
                &state.inserted_ts,
            )
        } else {
            self.end_change(ctx, None);
            return;
        };
        if self
            .change
            .as_ref()
            .is_some_and(|run| run.author_id == author_id && ctx.changes[run.index].type_ == type_)
        {
            return;
        }
        self.end_change(ctx, None);
        let authors = ctx
            .foreign
            .as_ref()
            .map_or(&ctx.authors, |f| f.source.authors());
        let author = authors
            .get(&author_id)
            .cloned()
            .unwrap_or_else(|| format!("Author {author_id}"));
        let next = ctx.author_slots.len() as u32 % AUTHOR_COLOR_COUNT;
        let slot = *ctx
            .author_slots
            .entry((author_id, author.clone()))
            .or_insert(next);
        // Reserve the entry when opening the run, ahead of nested insets.
        // Closing only fills its snippet and paragraph-break flag.
        let index = ctx.changes.len();
        let ordinal = index as u32 + 1;
        let anchor_id = format!("change-{ordinal}");
        let (tag, class) = match type_ {
            LiveChangeType::Inserted => ("ins", "change-inserted"),
            LiveChangeType::Deleted => ("del", "change-deleted"),
        };
        self.html.push_str(&format!(
            r#"<{tag} class="{class} change-author-{slot}"{}>"#,
            mapping_attrs(&anchor_id)
        ));
        let owner = ctx
            .current_layout
            .as_ref()
            .or(ctx.current_inset.as_ref())
            .cloned()
            .unwrap_or_else(|| TokenOwner::fallback("layout:nth-match(1)"));
        emit_token(ctx, &anchor_id, &owner);
        ctx.changes.push(LiveChangeEntry {
            ordinal,
            type_,
            author,
            ts: if ts.is_empty() {
                "0".into()
            } else {
                ts.clone()
            },
            anchor_id,
            snippet: String::new(),
            paragraph_break: false,
        });
        self.change = Some(Change {
            index,
            author_id,
            slot,
            snippet: Snippet::default(),
        });
    }
}
