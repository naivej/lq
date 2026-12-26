//! Resolve each paragraph layout once for the master and its input files.
//! Counters, paragraph overrides and language still belong to the occurrence.
use super::{RenderCtx, mapping, quotes::Language};
use crate::ast::{NodeId, NodeKind};
use crate::schema::{LayoutAlignment, LayoutHtml};
use std::borrow::Cow;
use std::cell::{OnceCell, RefCell};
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
    alignment: Option<LayoutAlignment>,
    defaults: [OnceCell<String>; 2],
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
            defaults: Default::default(),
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

#[derive(Default)]
struct Overrides<'a> {
    alignment: Option<&'a str>,
    noindent: bool,
    leftindent: Option<&'a str>,
    spacing: Option<&'a str>,
}

impl Style {
    /// The same style can appear in two directions, even in one document.
    /// Resolve the first character's language while reading the local overrides.
    pub(super) fn attributes(&self, ctx: &RenderCtx<'_>, node: NodeId) -> Cow<'_, str> {
        let doc = ctx.doc();
        let mut local = Overrides::default();
        let mut language = None;
        let mut started = false;
        for &id in &doc.node(node).children {
            match &doc.node(id).kind {
                NodeKind::Text { text } if !text.is_empty() => started = true,
                NodeKind::Block { tag, .. } if tag == "inset" => started = true,
                NodeKind::Property { key, value } => match key.as_str() {
                    "lang" if !started && value.is_some() => language = value.as_deref(),
                    "align" if value.is_some() => local.alignment = value.as_deref(),
                    "noindent" => local.noindent = true,
                    "indent" => local.noindent = false,
                    "leftindent" => local.leftindent = value.as_deref(),
                    "paragraph_spacing" => local.spacing = value.as_deref(),
                    _ => {}
                },
                _ => {}
            }
        }
        let rtl = ctx.settings().language(language) == Language::Rtl;
        let explicit = local
            .alignment
            .and_then(LayoutAlignment::parse)
            .filter(|a| *a != LayoutAlignment::Layout);
        let css = || local.attributes(ctx, self.alignment, explicit, rtl);
        if explicit.is_none()
            && !local.noindent
            && local.leftindent.is_none()
            && local.spacing.is_none()
        {
            Cow::Borrowed(self.defaults[usize::from(rtl)].get_or_init(css))
        } else {
            Cow::Owned(css())
        }
    }
}

impl Overrides<'_> {
    fn attributes(
        &self,
        ctx: &RenderCtx<'_>,
        default: Option<LayoutAlignment>,
        explicit: Option<LayoutAlignment>,
        rtl: bool,
    ) -> String {
        let mut styles = Vec::new();
        let effective = explicit.or(default).map(|a| {
            if explicit.is_none() && rtl {
                match a {
                    LayoutAlignment::Left => LayoutAlignment::Right,
                    LayoutAlignment::Right => LayoutAlignment::Left,
                    other => other,
                }
            } else {
                a
            }
        });
        let css_alignment = match effective {
            Some(LayoutAlignment::Block) if ctx.justify => Some("justify"),
            Some(LayoutAlignment::Block) if rtl => Some("right"),
            Some(LayoutAlignment::Block | LayoutAlignment::Left) => Some("left"),
            Some(LayoutAlignment::Right) => Some("right"),
            Some(LayoutAlignment::Center) => Some("center"),
            _ => None,
        };
        if let Some(value) = css_alignment {
            styles.push(format!("text-align: {value}"));
        }
        if rtl {
            styles.push("direction: rtl".into());
        }
        let center_or_right = matches!(
            effective,
            Some(LayoutAlignment::Center | LayoutAlignment::Right)
        );
        if self.noindent || (ctx.par_indent && center_or_right) {
            styles.push("text-indent: 0".into());
        }
        if let Some(len) = self.leftindent.map(str::trim).filter(|s| !s.is_empty()) {
            styles.push(format!("padding-left: {len}"));
        }
        if let Some(line_height) = spacing_line_height(self.spacing) {
            styles.push(format!("line-height: {line_height}"));
        }
        if styles.is_empty() {
            String::new()
        } else {
            format!(r#" style="{}""#, styles.join("; "))
        }
    }
}

fn spacing_line_height(value: Option<&str>) -> Option<String> {
    let raw = value?.trim();
    let mut parts = raw.split_whitespace();
    let kind = parts.next()?.to_ascii_lowercase();
    match kind.as_str() {
        "single" => Some("1".into()),
        "onehalf" => Some("1.5".into()),
        "double" => Some("2".into()),
        "other" => {
            let n = parts.next()?.trim();
            if n.is_empty() {
                None
            } else {
                Some(n.to_string())
            }
        }
        _ => None,
    }
}
