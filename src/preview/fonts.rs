//! LyX font properties change independently. HTML spans nest, so ending
//! one property can temporarily close others which are still in force.

use super::{escape_live_html, mapping};
use crate::text_utils::TraversalState;
use std::borrow::Cow;

struct Span {
    slot: &'static str,
    begin: Cow<'static, str>,
    end: &'static str,
}

#[derive(Default)]
pub(super) struct Fonts {
    active: Vec<Span>,
    // Only this prefix has been written. Delay opening the rest until
    // there is content, including after changes and definition terms.
    open: usize,
}

impl Fonts {
    pub fn inherited(state: &TraversalState) -> Self {
        let mut spans = Self::default();
        if !state.properties.is_empty() {
            let mut empty = String::new();
            for key in [
                "emph",
                "series",
                "bar",
                "uuline",
                "uwave",
                "strikeout",
                "family",
                "noun",
                "lang",
                "color",
                "size",
                "shape",
            ] {
                spans.update(key, state, &mut empty);
            }
        }
        spans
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
        slot: &'static str,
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

    pub fn update(&mut self, key: &str, state: &TraversalState, html: &mut String) {
        let value = |name: &str| {
            state
                .properties
                .get(name)
                .and_then(|v| v.as_deref())
                .unwrap_or("")
        };
        let tag = |on: bool, start| on.then_some(Cow::Borrowed(start));
        let span_end = "</span>";
        if matches!(key, "emph" | "shape") {
            let em = value("emph") == "on" || value("shape") == "italic";
            self.set(html, "em", tag(em, "<em>"), "</em>");
        }
        let (slot, begin, end) = match key {
            "series" => ("strong", tag(value(key) == "bold", "<strong>"), "</strong>"),
            "bar" => ("bar", tag(value(key) == "under", "<u>"), "</u>"),
            "uuline" => (
                "uuline",
                tag(value(key) == "on", r#"<u class="dline">"#),
                "</u>",
            ),
            "uwave" => (
                "uwave",
                tag(value(key) == "on", r#"<u class="wline">"#),
                "</u>",
            ),
            "strikeout" | "xout" => {
                let strike = value("strikeout") == "on" || value("xout") == "on";
                ("strike", tag(strike, "<s>"), "</s>")
            }
            "family" => {
                let start = match value(key) {
                    "typewriter" => Some(Cow::Borrowed(r#"<span class="typewriter">"#)),
                    "sans" => Some(Cow::Borrowed(r#"<span class="sans">"#)),
                    _ => None,
                };
                ("family", start, span_end)
            }
            "noun" => (
                "noun",
                tag(value(key) == "on", r#"<span class="noun">"#),
                span_end,
            ),
            "lang" => {
                let language = mapping::html_lang_from_lyx(value(key).trim());
                let start = (!language.is_empty())
                    .then(|| format!(r#"<span lang="{}">"#, escape_live_html(&language)).into());
                ("lang", start, span_end)
            }
            "color" => {
                let color = value(key).to_ascii_lowercase();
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
                ("color", start, span_end)
            }
            "size" => {
                let start = mapping::font_size_css(&value(key).to_ascii_lowercase())
                    .map(|css| format!(r#"<span style="font-size: {css}">"#).into());
                ("size", start, span_end)
            }
            "shape" => {
                let start = match value(key).to_ascii_lowercase().as_str() {
                    "slanted" => Some(Cow::Borrowed(r#"<span style="font-style: oblique">"#)),
                    "smallcaps" => {
                        Some(Cow::Borrowed(r#"<span style="font-variant: small-caps">"#))
                    }
                    _ => None,
                };
                ("shape", start, span_end)
            }
            _ => return,
        };
        self.set(html, slot, begin, end);
    }
}
