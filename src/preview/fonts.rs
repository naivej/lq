//! LyX font properties change independently. HTML spans nest, so ending
//! one property can temporarily close others which are still in force.

use super::{escape_live_html, mapping};
use std::borrow::Cow;

// Nested layouts inherit resolved tags in LyX's font property order,
// independently of the order in which the parent switched them on.
#[derive(Clone, Copy, PartialOrd, Ord, PartialEq, Eq)]
enum Slot {
    Emphasis,
    Bold,
    Underline,
    DoubleUnderline,
    Wave,
    Strike,
    Family,
    Noun,
    Language,
    Color,
    Size,
    Shape,
}

#[derive(Clone)]
struct Span {
    slot: Slot,
    begin: Cow<'static, str>,
    end: &'static str,
}

#[derive(Clone, Default)]
pub(super) struct Fonts<'a> {
    // These independent source properties share the same display tags.
    emphasis: bool,
    italic: bool,
    strikeout: bool,
    xout: bool,
    pub language: Option<&'a str>,
    active: Vec<Span>,
    // Only this prefix has been written. Delay opening the rest until
    // there is content, including after changes and definition terms.
    open: usize,
}

impl<'a> Fonts<'a> {
    pub fn inherited(&self) -> Self {
        let mut child = self.clone();
        child.active.sort_unstable_by_key(|span| span.slot);
        child.open = 0;
        child
    }

    pub fn open(&mut self, html: &mut String) {
        for span in &self.active[self.open..] {
            html.push_str(&span.begin);
        }
        self.open = self.active.len();
    }

    pub fn close(&mut self, html: &mut String) {
        self.close_to(html, 0);
    }

    fn close_to(&mut self, html: &mut String, depth: usize) {
        while self.open > depth {
            self.open -= 1;
            html.push_str(self.active[self.open].end);
        }
    }

    fn set(
        &mut self,
        html: &mut String,
        slot: Slot,
        begin: Option<Cow<'static, str>>,
        end: &'static str,
    ) {
        if let Some(index) = self.active.iter().position(|s| s.slot == slot) {
            if begin.as_ref() == Some(&self.active[index].begin) {
                return;
            }
            self.close_to(html, index);
            self.active.remove(index);
        }
        if let Some(begin) = begin {
            self.active.push(Span { slot, begin, end });
        }
    }

    pub fn update(&mut self, key: &str, value: Option<&'a str>, html: &mut String) {
        if key == "lang" {
            self.language = value;
        }
        let value = value.unwrap_or("");
        let tag = |on: bool, start| on.then_some(Cow::Borrowed(start));
        let span_end = "</span>";
        if matches!(key, "emph" | "shape") {
            if key == "emph" {
                self.emphasis = value == "on";
            } else {
                self.italic = value == "italic";
            }
            self.set(
                html,
                Slot::Emphasis,
                tag(self.emphasis || self.italic, "<em>"),
                "</em>",
            );
        }
        let (slot, begin, end) = match key {
            "series" => (Slot::Bold, tag(value == "bold", "<strong>"), "</strong>"),
            "bar" => (Slot::Underline, tag(value == "under", "<u>"), "</u>"),
            "uuline" => (
                Slot::DoubleUnderline,
                tag(value == "on", r#"<u class="dline">"#),
                "</u>",
            ),
            "uwave" => (
                Slot::Wave,
                tag(value == "on", r#"<u class="wline">"#),
                "</u>",
            ),
            "strikeout" | "xout" => {
                if key == "strikeout" {
                    self.strikeout = value == "on";
                } else {
                    self.xout = value == "on";
                }
                (
                    Slot::Strike,
                    tag(self.strikeout || self.xout, "<s>"),
                    "</s>",
                )
            }
            "family" => {
                let start = match value {
                    "typewriter" => Some(Cow::Borrowed(r#"<span class="typewriter">"#)),
                    "sans" => Some(Cow::Borrowed(r#"<span class="sans">"#)),
                    _ => None,
                };
                (Slot::Family, start, span_end)
            }
            "noun" => (
                Slot::Noun,
                tag(value == "on", r#"<span class="noun">"#),
                span_end,
            ),
            "lang" => {
                let language = mapping::html_lang_from_lyx(value.trim());
                let start = (!language.is_empty())
                    .then(|| format!(r#"<span lang="{}">"#, escape_live_html(&language)).into());
                (Slot::Language, start, span_end)
            }
            "color" => {
                let color = value.to_ascii_lowercase();
                let start = match color.as_str() {
                    "" | "none" | "inherit" | "default" | "ignore" => None,
                    _ => Some(
                        format!(
                            r#"<span style="color: {}">"#,
                            escape_live_html(&mapping::css_lyx_color(&color))
                        )
                        .into(),
                    ),
                };
                (Slot::Color, start, span_end)
            }
            "size" => {
                let start = mapping::font_size_css(&value.to_ascii_lowercase())
                    .map(|css| format!(r#"<span style="font-size: {css}">"#).into());
                (Slot::Size, start, span_end)
            }
            "shape" => {
                let start = match value.to_ascii_lowercase().as_str() {
                    "slanted" => Some(Cow::Borrowed(r#"<span style="font-style: oblique">"#)),
                    "smallcaps" => {
                        Some(Cow::Borrowed(r#"<span style="font-variant: small-caps">"#))
                    }
                    _ => None,
                };
                (Slot::Shape, start, span_end)
            }
            _ => return,
        };
        self.set(html, slot, begin, end);
    }
}
