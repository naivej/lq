//! LyX font properties change independently. HTML spans nest, so ending
//! one property can temporarily close others which are still in force.

use super::mapping;
use crate::html_escape::push_escaped;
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

// Hold the resolved attribute until its span actually opens. A change
// boundary or nested inset can reuse it without copying an HTML tag.
#[derive(Clone, PartialEq, Eq)]
enum Opening<'a> {
    Tag(&'static str),
    Language(Cow<'a, str>),
    Color(Cow<'a, str>),
    Size(&'static str),
}

impl Opening<'_> {
    fn write(&self, html: &mut String) {
        let (prefix, value) = match self {
            Self::Tag(tag) => return html.push_str(tag),
            Self::Language(lang) => (r#"<span lang=""#, lang.as_ref()),
            Self::Color(color) => (r#"<span style="color: "#, color.as_ref()),
            Self::Size(size) => (r#"<span style="font-size: "#, *size),
        };
        html.push_str(prefix);
        push_escaped(html, value);
        html.push_str(r#"">"#);
    }
}

#[derive(Clone)]
struct Span<'a> {
    slot: Slot,
    begin: Opening<'a>,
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
    active: Vec<Span<'a>>,
    // Only this prefix has been written. Delay opening the rest until
    // there is content, including after changes and definition terms.
    open: usize,
}

impl<'a> Fonts<'a> {
    pub fn inherited(&self, inherit_size: bool) -> Self {
        let mut child = self.clone();
        if !inherit_size {
            child.active.retain(|span| span.slot != Slot::Size);
        }
        child.active.sort_unstable_by_key(|span| span.slot);
        child.open = 0;
        child
    }

    pub fn open(&mut self, html: &mut String) {
        for span in &self.active[self.open..] {
            span.begin.write(html);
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
        begin: Option<Opening<'a>>,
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
        let tag = |on: bool, start| on.then_some(Opening::Tag(start));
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
                    "typewriter" => Some(Opening::Tag(r#"<span class="typewriter">"#)),
                    "sans" => Some(Opening::Tag(r#"<span class="sans">"#)),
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
                let language = mapping::html_lang_from_lyx(value);
                let start = (!language.is_empty()).then_some(Opening::Language(language));
                (Slot::Language, start, span_end)
            }
            "color" => {
                let reset = value.is_empty()
                    || ["none", "inherit", "default", "ignore"]
                        .iter()
                        .any(|name| value.eq_ignore_ascii_case(name));
                let start = (!reset).then(|| Opening::Color(mapping::css_lyx_color(value)));
                (Slot::Color, start, span_end)
            }
            "size" => (
                Slot::Size,
                mapping::font_size_css(value).map(Opening::Size),
                span_end,
            ),
            "shape" => {
                let start = if value.eq_ignore_ascii_case("slanted") {
                    Some(Opening::Tag(r#"<span style="font-style: oblique">"#))
                } else if value.eq_ignore_ascii_case("smallcaps") {
                    Some(Opening::Tag(r#"<span style="font-variant: small-caps">"#))
                } else {
                    None
                };
                (Slot::Shape, start, span_end)
            }
            _ => return,
        };
        self.set(html, slot, begin, end);
    }
}
