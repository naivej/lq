//! Resolve each paragraph layout once for the master and its input files.
//! Counters, paragraph overrides and language still belong to the occurrence.
use super::{RenderCtx, mapping};
use crate::schema::{LayoutAlignment, LayoutHtml};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

pub(super) struct Styles {
    pub html: HashMap<String, LayoutHtml>,
    alignments: HashMap<String, LayoutAlignment>,
    resolved: RefCell<HashMap<String, Rc<Style>>>,
}

impl Styles {
    pub fn new(
        html: HashMap<String, LayoutHtml>,
        alignments: HashMap<String, LayoutAlignment>,
    ) -> Self {
        Self {
            html,
            alignments,
            resolved: RefCell::default(),
        }
    }
    pub fn bibliography_title(&self) -> &str {
        self.html
            .get("Bibliography")
            .and_then(|s| s.label_string.as_deref())
            .unwrap_or("References")
    }
}

pub(crate) struct Style {
    pub name: String,
    pub class: String,
    pub role: LayoutRole,
    pub in_title: bool,
    pub(super) label: Label,
    pub alignment: Option<LayoutAlignment>,
}

pub(super) enum Label {
    None,
    Enumerate,
    Static {
        format: String,
        counter: Option<String>,
    },
}

impl RenderCtx<'_> {
    pub(super) fn style(&self, name: &str) -> Rc<Style> {
        if let Some(style) = self.styles.resolved.borrow().get(name) {
            return style.clone();
        }
        let spec = layout_html_spec(name, &self.styles.html);
        let role = role_from_html(name, spec).unwrap_or_else(|| fallback_role(name));
        let label = match spec.and_then(|s| Some((s, s.label_type.as_deref()?))) {
            Some((_, kind)) if kind.eq_ignore_ascii_case("enumerate") => Label::Enumerate,
            Some((s, kind))
                if kind.eq_ignore_ascii_case("static")
                    && s.label_string.as_deref() != Some(name) =>
            {
                Label::Static {
                    format: s.label_string.clone().unwrap_or_default(),
                    counter: s.label_counter.clone(),
                }
            }
            _ => Label::None,
        };
        let style = Rc::new(Style {
            name: name.to_owned(),
            class: mapping::layout_slug(name),
            role,
            // The article fallback may have no installed layout metadata.
            alignment: self
                .styles
                .alignments
                .get(name)
                .copied()
                .or_else(|| (name == "Standard").then_some(LayoutAlignment::Block)),
            in_title: crate::counters::layout_in_title(&self.numbering, name),
            label,
        });
        self.styles
            .resolved
            .borrow_mut()
            .insert(name.to_owned(), style.clone());
        style
    }
}

pub(crate) enum LayoutRole {
    Heading { tag: String, level: i32 },
    List { tag: String, item: String },
    Group(Group),
    Title,
    Front,
    Initial,
    Omit,
    Flow,
}

pub(crate) enum Group {
    Env { tag: String, item: String },
    Abstract,
    Bibliography,
}

const PAGE_CHROME: &[&str] = &[
    "Left Header",
    "Center Header",
    "Right Header",
    "Left Footer",
    "Center Footer",
    "Right Footer",
];

fn heading_table(name: &str) -> Option<(&'static str, i32)> {
    Some(match name {
        "Part" => ("h1", -1),
        "Chapter" => ("h1", 0),
        "Section" | "Section*" => ("h2", 1),
        "Subsection" | "Subsection*" => ("h3", 2),
        "Subsubsection" | "Subsubsection*" => ("h4", 3),
        "Paragraph" => ("h5", 4),
        "Subparagraph" => ("h6", 5),
        _ => return None,
    })
}

fn heading_level_from_tag(tag: &str, name: &str) -> i32 {
    match tag {
        "h1" => {
            if name == "Part" || name == "Part*" {
                -1
            } else {
                0
            }
        }
        "h2" => 1,
        "h3" => 2,
        "h4" => 3,
        "h5" => 4,
        "h6" => 5,
        _ => 1,
    }
}

fn role_from_html(name: &str, spec: Option<&LayoutHtml>) -> Option<LayoutRole> {
    if name == "Abstract" {
        return Some(LayoutRole::Group(Group::Abstract));
    }
    if name == "Title" || spec.and_then(|s| s.html_title) == Some(true) {
        return Some(LayoutRole::Title);
    }
    if PAGE_CHROME.contains(&name)
        || spec.and_then(|s| s.category.as_deref()) == Some("Header/Footer")
    {
        return Some(LayoutRole::Omit);
    }
    if spec.and_then(|s| s.category.as_deref()) == Some("FrontMatter") {
        return Some(LayoutRole::Front);
    }
    let tag = spec
        .and_then(|s| s.html_tag.as_deref())
        .map(|t| t.to_ascii_lowercase());
    if let Some(ref tag) = tag
        && matches!(tag.as_str(), "h1" | "h2" | "h3" | "h4" | "h5" | "h6")
    {
        let level = spec
            .and_then(|s| s.toc_level)
            .unwrap_or_else(|| heading_level_from_tag(tag, name));
        return Some(LayoutRole::Heading {
            tag: tag.clone(),
            level,
        });
    }
    if let Some(ref tag) = tag
        && matches!(tag.as_str(), "ul" | "ol" | "dl")
    {
        let item = spec
            .and_then(|s| s.html_item.as_deref())
            .unwrap_or(if tag == "dl" { "dd" } else { "li" })
            .to_ascii_lowercase();
        return Some(LayoutRole::List {
            tag: tag.clone(),
            item,
        });
    }
    if let Some(ref tag) = tag
        && (tag == "blockquote" || tag == "pre")
    {
        let item = spec.and_then(|s| s.html_item.clone()).unwrap_or_else(|| {
            if tag == "pre" {
                "NONE".into()
            } else {
                "div".into()
            }
        });
        return Some(LayoutRole::Group(Group::Env {
            tag: tag.clone(),
            item,
        }));
    }
    None
}

fn fallback_role(name: &str) -> LayoutRole {
    if name == "Title" {
        return LayoutRole::Title;
    }
    if name == "Abstract" {
        return LayoutRole::Group(Group::Abstract);
    }
    if PAGE_CHROME.contains(&name) {
        return LayoutRole::Omit;
    }
    if name == "Author" || name == "Date" || name == "Subtitle" {
        return LayoutRole::Front;
    }
    if let Some((tag, level)) = heading_table(name) {
        return LayoutRole::Heading {
            tag: tag.into(),
            level,
        };
    }
    match name {
        "Initial" => LayoutRole::Initial,
        "Bibliography" => LayoutRole::Group(Group::Bibliography),
        "Itemize" => LayoutRole::List {
            tag: "ul".into(),
            item: "li".into(),
        },
        "Enumerate" | "Enumerate-Resume" => LayoutRole::List {
            tag: "ol".into(),
            item: "li".into(),
        },
        "Description" => LayoutRole::List {
            tag: "dl".into(),
            item: "dd".into(),
        },
        "Quote" | "Quotation" => LayoutRole::Group(Group::Env {
            tag: "blockquote".into(),
            item: "div".into(),
        }),
        "Verse" => LayoutRole::Group(Group::Env {
            tag: "blockquote".into(),
            item: "p".into(),
        }),
        "Verbatim" | "Verbatim*" | "LyX-Code" => LayoutRole::Group(Group::Env {
            tag: "pre".into(),
            item: "NONE".into(),
        }),
        _ => LayoutRole::Flow,
    }
}

fn layout_html_spec<'a>(
    name: &str,
    html: &'a HashMap<String, LayoutHtml>,
) -> Option<&'a LayoutHtml> {
    html.get(name)
        .or_else(|| html.get(&name.replace(' ', "_")))
        .or_else(|| html.get(&name.replace('_', " ")))
}
