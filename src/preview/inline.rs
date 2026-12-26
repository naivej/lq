//! Emit one text paragraph. Font and tracked-change markers describe
//! independent runs. Child insets start a new local change scope.

use super::fonts::Fonts;
use super::fragment::Fragment;
use super::insets::render_inset;
use super::mapping::{self, AUTHOR_COLOR_COUNT, TokenOwner, emit_token, mapping_attrs};
use super::{LiveChangeType, RenderCtx};
use crate::ast::{NodeId, Syntax};
use crate::html_escape::push_escaped;
use crate::text_utils::{
    ChangeContext, change_fields, is_change_marker_key, special_char, special_char_spans,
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

pub(crate) struct Inline<'a> {
    html: Fragment,
    pub(super) fonts: Fonts<'a>,
    pub(super) changes: ChangeContext,
    change: Option<Change>,
}

// Keep the visibility decision with the writer. A surviving inset can
// contribute an entire formula or a button without a single text node.
pub(super) struct Paragraph {
    pub html: Fragment,
    pub deleted_only: bool,
    pub standalone_wrap: bool,
}

pub(super) fn paragraph(
    layout: NodeId,
    ctx: &mut RenderCtx<'_>,
    outer: Option<&Inline<'_>>,
) -> Paragraph {
    render(layout, outer, ctx, None)
}

enum Split<'a> {
    Description(&'a mut String),
    Tie { remaining: usize, mark: char },
}

// InsetIPADeco bisects the plaintext. Count characters before escaping
// them so neither formatting nor HTML entities move the combining mark.
pub(super) fn render_tied_text(
    parent: NodeId,
    outer: Option<&Inline<'_>>,
    ctx: &mut RenderCtx<'_>,
    mark: char,
) -> String {
    let doc = ctx.doc();
    let len: usize = doc
        .children(parent)
        .iter()
        .filter_map(|&id| doc.kind(id).prose_text())
        .map(|s| s.chars().count())
        .sum();
    render(
        parent,
        outer,
        ctx,
        Some(Split::Tie {
            remaining: len / 2,
            mark,
        }),
    )
    .html
    .finish()
}

pub(super) fn render_children(
    parent: NodeId,
    outer: Option<&Inline<'_>>,
    ctx: &mut RenderCtx<'_>,
) -> String {
    render(parent, outer, ctx, None).html.finish()
}

pub(super) fn render_description(layout: NodeId, ctx: &mut RenderCtx<'_>) -> (String, String) {
    let mut term = String::new();
    let body = render(layout, None, ctx, Some(Split::Description(&mut term)));
    (term, body.html.finish())
}

fn render(
    parent: NodeId,
    outer: Option<&Inline<'_>>,
    ctx: &mut RenderCtx<'_>,
    mut split: Option<Split<'_>>,
) -> Paragraph {
    // Hold the source independently of ctx: an inset may temporarily
    // switch its active document while recursively rendering an Include.
    let child_source = ctx.foreign.as_ref().map(|f| f.source.clone());
    let doc = child_source.as_ref().map_or(ctx.ast, |s| &s.doc);
    let mut has_deletion = false;
    let mut has_content = false;
    let mut wrap_end = None;
    let mut out = Inline {
        html: Fragment::default(),
        fonts: outer
            .map(|parent| parent.fonts.inherited())
            .unwrap_or_default(),
        changes: outer.map_or(ChangeContext::CURRENT, |parent| parent.changes.enter()),
        change: None,
    };
    for &child in doc.children(parent) {
        match doc.kind(child) {
            kind if let Some(text) = kind.prose_text() => {
                has_content |= !out.changes.locally_deleted() && !text.trim().is_empty();
                out.fonts.open(&mut out.html.tail);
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
                        out.html.tail.push(*mark);
                        out.text(&text[cut..]);
                        split = None;
                    }
                } else if matches!(split, Some(Split::Description(_)))
                    && !out.changes.locally_deleted()
                    && let Some((cut, skip)) = description_boundary(text)
                    && let Some(Split::Description(term)) = split.take()
                {
                    out.text(&text[..cut]);
                    out.split_term(term, ctx);
                    if skip != 0 {
                        out.snippet(" ");
                    }
                    out.fonts.open(&mut out.html.tail);
                    out.text(&text[cut + skip..]);
                } else {
                    out.text(text);
                }
            }
            Syntax::Property { key, value } => {
                if key == "SpecialChar" {
                    has_content |= !out.changes.locally_deleted();
                    out.fonts.open(&mut out.html.tail);
                    out.special(value.unwrap_or(""));
                } else if key == "backslash" {
                    has_content |= !out.changes.locally_deleted();
                    out.fonts.open(&mut out.html.tail);
                    out.text("\\");
                } else if is_change_marker_key(key) {
                    out.change_marker(key, value, ctx);
                    has_deletion |= out.changes.locally_deleted();
                } else {
                    out.fonts.update(key, value, &mut out.html.tail);
                }
            }
            Syntax::Block { tag, args, .. } => {
                if !out.changes.locally_deleted()
                    && tag == "inset"
                    && matches!(
                        args.and_then(|s| s.split_whitespace().next()),
                        Some("Newline" | "Separator")
                    )
                    && matches!(split, Some(Split::Description(_)))
                    && let Some(Split::Description(term)) = split.take()
                {
                    out.split_term(term, ctx);
                }
                out.fonts.open(&mut out.html.tail);
                let html = render_inset(child, &out, ctx);
                // A label occupies a destination, but draws no content.
                has_content |= !out.changes.locally_deleted()
                    && !html.is_empty()
                    && args.map(str::trim) != Some("CommandInset label");
                // A standalone Wrap floats beside the next paragraph. The
                // contents of other insets never determine that placement.
                let wrap = tag == "inset"
                    && args.is_some_and(|a| a.trim().starts_with("Wrap "))
                    && out.html.is_blank()
                    && !html.is_empty();
                out.html.append(html);
                if wrap {
                    wrap_end = Some(out.html.end());
                }
                if tag == "inset"
                    && let Some(run) = &mut out.change
                {
                    run.snippet.push("[");
                    run.snippet.push(args.unwrap_or("").trim());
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
        *term = std::mem::take(&mut out.html).finish();
    }
    Paragraph {
        standalone_wrap: wrap_end.is_some_and(|end| out.html.blank_after(end)),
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

impl Inline<'_> {
    fn split_term(&mut self, term: &mut String, ctx: &RenderCtx<'_>) {
        self.fonts.close(&mut self.html.tail);
        *term = std::mem::take(&mut self.html).finish();
        if let Some(change) = &self.change {
            // Only an accepted insertion can span this boundary. Keep a
            // single token and navigation entry. Both halves share its ref.
            let entry = &ctx.changes.rows[change.index];
            debug_assert_eq!(entry.type_, LiveChangeType::Inserted);
            term.push_str("</ins>");
            self.html.tail = format!(
                r#"<ins class="change-inserted change-author-{}" data-ref="change-{}">"#,
                change.slot,
                change.index + 1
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
            push_escaped(&mut self.html.tail, &text[last..start]);
            self.special(name);
            last = end;
        }
        self.snippet(&text[last..]);
        push_escaped(&mut self.html.tail, &text[last..]);
    }

    fn special(&mut self, name: &str) {
        let glyph = special_char(name);
        self.snippet(glyph);
        self.html
            .tail
            .push_str(r#"<span class="specialchar" data-lq-text="\SpecialChar "#);
        push_escaped(&mut self.html.tail, name);
        self.html.tail.push_str("\">");
        push_escaped(&mut self.html.tail, glyph);
        self.html.tail.push_str("</span>");
    }

    fn end_change(&mut self, ctx: &mut RenderCtx<'_>, paragraph_break: Option<NodeId>) {
        self.fonts.close(&mut self.html.tail);
        let Some(run) = self.change.take() else {
            return;
        };
        // Changes includes the final mark in each text, while the work area
        // draws a pilcrow only between paragraphs (TextMetrics).
        let glyph =
            paragraph_break.is_some_and(|layout| mapping::has_following_paragraph(ctx, layout));
        let entry = &mut ctx.changes.rows[run.index];
        entry.snippet = run.snippet.text;
        entry.paragraph_break = paragraph_break.is_some();
        let (verb, end) = match entry.type_ {
            LiveChangeType::Inserted => ("Inserted", "</ins>"),
            LiveChangeType::Deleted => ("Deleted", "</del>"),
        };
        if glyph {
            self.html.tail.push_str(&format!(r#"<span class="change-paragraph-break" role="img" aria-label="{verb} paragraph break">¶</span>"#));
        }
        self.html.tail.push_str(end);
    }

    fn change_marker(&mut self, key: &str, value: Option<&str>, ctx: &mut RenderCtx<'_>) {
        self.changes.advance(key);
        let type_ = match key {
            "change_deleted" => LiveChangeType::Deleted,
            "change_inserted" => LiveChangeType::Inserted,
            _ => {
                self.end_change(ctx, None);
                return;
            }
        };
        let (author_id, ts) = change_fields(value);
        if self.change.as_ref().is_some_and(|run| {
            run.author_id == author_id && ctx.changes.rows[run.index].type_ == type_
        }) {
            return;
        }
        self.end_change(ctx, None);
        let authors = ctx
            .foreign
            .as_ref()
            .map_or(&ctx.authors, |f| f.source.authors());
        let fallback;
        let author = match authors.get(&author_id) {
            Some(name) => name,
            None => {
                fallback = format!("Author {author_id}");
                &fallback
            }
        };
        // Reserve the entry before rendering any of its nested insets.
        let (index, palette) = ctx.changes.begin(author_id, author, type_.clone(), ts);
        let slot = palette % AUTHOR_COLOR_COUNT;
        let ordinal = index as u32 + 1;
        let anchor_id = format!("change-{ordinal}");
        let (tag, class) = match type_ {
            LiveChangeType::Inserted => ("ins", "change-inserted"),
            LiveChangeType::Deleted => ("del", "change-deleted"),
        };
        self.html.tail.push_str(&format!(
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
        self.change = Some(Change {
            index,
            author_id,
            slot,
            snippet: Snippet::default(),
        });
    }
}
