//! A saved reference owns one selection token. Ordinary references can
//! navigate to several different anchors. Page references use LyX's
//! single work-area chip and its first available destination.
use super::labels::Style;
use super::mapping::find_property;
use super::{RenderCtx, escape_live_html};
use crate::ast::NodeId;
use crate::html_escape::push_escaped;
use crate::text_utils::{external_references, inset_param, split_keys};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Package {
    Refstyle,
    Prettyref,
    Zref,
    Other,
}

impl Package {
    pub fn read(ast: &crate::Document) -> Self {
        match crate::text_utils::header_value(ast, "crossref_package") {
            None | Some("refstyle") => Self::Refstyle,
            Some("zref") => Self::Zref,
            Some(pkg) if pkg.starts_with("prettyref") => Self::Prettyref,
            _ => Self::Other,
        }
    }

    fn range(self, command: &str, list: bool) -> bool {
        match command {
            "vref" => self != Self::Zref || !list,
            "formatted" => self != Self::Prettyref && !list,
            _ => false,
        }
    }
}

pub(super) fn render(
    ctx: &RenderCtx<'_>,
    block: NodeId,
    command: &str,
    subtype: &str,
    target: &str,
    attrs: &str,
) -> String {
    if let Some((class, destination, text)) = page_reference(ctx, block, command, target)
        .or_else(|| page_reference(ctx, block, subtype, target))
    {
        return format!(
            r##"<a class="{class}"{attrs} href="#{}" title="{} — Page number available in the typeset document">{}</a>"##,
            escape_live_html(&ctx.labels.href(destination)),
            escape_live_html(target),
            escape_live_html(&text)
        );
    }
    let named = command == "nameref" || subtype == "nameref";
    let mut style = if named { Style::Name } else { Style::Number };
    if command == "formatted" || subtype == "formatted" {
        let flag =
            |name| inset_param(ctx.doc(), block, name).is_some_and(crate::text_utils::lyx_bool);
        let plural = match ctx.crossrefs {
            Package::Refstyle => flag("plural"),
            Package::Prettyref => false,
            _ => target.contains(','),
        };
        style = Style::Formatted {
            caps: ctx.crossrefs != Package::Prettyref && flag("caps"),
            plural,
        };
    }
    let equation = command == "eqref" || subtype == "eqref";
    let mut html = String::new();
    let mut link = |html: &mut String, key: &str, attrs: &str| {
        html.push_str(r#"<a class="ref""#);
        html.push_str(attrs);
        html.push_str(" href=\"#");
        push_escaped(html, &ctx.labels.href(key));
        html.push_str("\">");
        let text = ctx.labels.text(key, style, &ctx.numbers);
        if !named {
            style = Style::Number;
        }
        if equation {
            html.push('(');
        }
        push_escaped(html, if text.is_empty() { key } else { &text });
        if equation {
            html.push(')');
        }
        html.push_str("</a>");
    };
    let mut keys = split_keys(target);
    let first = keys.next().unwrap_or(target);
    let Some(second) = keys.next() else {
        link(&mut html, first, attrs);
        return html;
    };
    html.push_str("<span");
    html.push_str(attrs);
    html.push('>');
    link(&mut html, first, "");
    let mut rest = keys.peekable();
    if rest.peek().is_none() {
        let list = inset_param(ctx.doc(), block, "tuple") == Some("list");
        html.push_str(if ctx.crossrefs.range(command, list) {
            "–"
        } else {
            " and "
        });
        link(&mut html, second, "");
    } else {
        html.push_str(", ");
        link(&mut html, second, "");
        while let Some(key) = rest.next() {
            html.push_str(if rest.peek().is_none() {
                ", and "
            } else {
                ", "
            });
            link(&mut html, key, "");
        }
    }
    html.push_str("</span>");
    html
}

fn page_reference<'a>(
    ctx: &RenderCtx<'_>,
    block: NodeId,
    command: &str,
    target: &'a str,
) -> Option<(&'static str, &'a str, String)> {
    let prefix = match command {
        "pageref" => "Page",
        "vpageref" => "TextPage",
        "cpageref" => "PrefPage",
        _ => return None,
    };
    // InsetRef::addToToc treats a list as one reference and uses the first
    // available label. An external file is outside Preview's label index.
    let external =
        external_references(inset_param(ctx.doc(), block, "filenames").unwrap_or_default());
    let known = |key: &str| !external.contains_key(key) && ctx.labels.contains(key);
    let resolved = split_keys(target).find(|key| known(key));
    let (class, status) = if resolved.is_some() {
        ("ref pageref", "")
    } else if ctx.labels.incomplete
        || split_keys(target).any(|key| external.contains_key(key) || ctx.labels.ert.contains(key))
    {
        ("ref pageref unverified", "UNVERIFIED: ")
    } else {
        ("ref pageref broken", "BROKEN: ")
    };
    let key = resolved
        .or_else(|| split_keys(target).next())
        .unwrap_or(target);
    if resolved.is_some() && command == "cpageref" && ctx.settings().formatted_refs {
        // InsetRef::displayString substitutes the original reference text
        // for each unresolved member of a partially resolved reference.
        let parts: Vec<_> = split_keys(target)
            .map(|label| if known(label) { "elsewhere" } else { target })
            .collect();
        let text = match parts.as_slice() {
            [one] => (*one).to_owned(),
            [a, b] if find_property(ctx.doc(), block, "tuple").as_deref() != Some("list") => {
                format!("{a}–{b}")
            }
            [a, b] => format!("{a} and {b}"),
            [rest @ .., last] => format!("{}, and {last}", rest.join(", ")),
            [] => unreachable!("resolved references have a label"),
        };
        return Some((class, key, text));
    }
    let star = if find_property(ctx.doc(), block, "nolink").as_deref() == Some("true") {
        "*"
    } else {
        ""
    };
    let mut text = format!("{prefix}{star}: {target}");
    // LyX truncates the work-area label before adding the broken marker.
    if text.chars().nth(24).is_some() {
        text = text.chars().take(23).chain(['…']).collect();
    }
    Some((class, key, format!("{status}{text}")))
}
