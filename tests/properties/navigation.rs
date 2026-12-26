//! Each navigation row and link must reach its own saved occurrence.
use super::*;

pub(super) fn label(key: &str) -> String {
    inset(
        "CommandInset label",
        &format!("LatexCommand label\nname \"{key}\"\n"),
    )
}

pub(super) fn reference(command: &str, key: &str, options: &str) -> String {
    inset(
        "CommandInset ref",
        &format!("LatexCommand {command}\nreference \"{key}\"\n{options}"),
    )
}

pub(super) fn links(html: &str) -> impl Iterator<Item = (&str, &str, &str)> {
    html.split("<a class=\"ref").skip(1).map(|part| {
        let (attrs, rest) = part.split_once('>').unwrap();
        let value = rest.split_once("</a>").unwrap().0;
        let id = attrs
            .split_once("href=\"#")
            .unwrap()
            .1
            .split_once('"')
            .unwrap()
            .0;
        (id, value, attrs)
    })
}

fn collisions() -> impl Strategy<Value = Vec<String>> {
    (
        "[a-z]{1,7}",
        "[A-Z]{1,6}",
        prop::collection::btree_set(0..8usize, 2..9),
    )
        .prop_map(|(prefix, tail, choose)| {
            choose
                .into_iter()
                .map(|i| {
                    format!(
                        "{prefix}{}{tail}",
                        [":", "_", "-", ".", "é", "字", "ß", "月"][i]
                    )
                })
                .collect()
        })
}

proptest! {
    #![proptest_config(crate::common::property_cases(32))]

    // Unnumbered headings can be identical or have the same slug after
    // Unicode and punctuation have been removed.
    #[test]
    fn outline_destinations_match_each_repeated_unnumbered_heading(
        names in prop::collection::vec(
            prop::sample::select(vec!["Title", "Title!", "Title?", "第", "章", "Title…"]),
            2..22,
        ),
        toc_first in any::<bool>(),
        gap in 0..5usize,
    ) {
        let toc = layout(
            "Standard",
            &inset("CommandInset toc", "LatexCommand tableofcontents\n"),
        );
        let mut body = String::new();
        for name in &names {
            body.push_str(&layout("Section*", name));
            body.push_str(&layout("Standard", "filler").repeat(gap));
        }
        if toc_first {
            body.insert_str(0, &toc);
        } else {
            body.push_str(&toc);
        }
        let (doc, r) = render("", &body);
        prop_assert_eq!(r.outline.len(), names.len());
        prop_assert_eq!(r.html.matches("data-outline-group=\"outline\"").count(), 1);
        let sections = query(&doc, "layout[Section*]").unwrap();
        prop_assert_eq!(sections.len(), names.len());
        let mut seen = HashSet::new();
        for ((title, row), &node) in names.iter().zip(&r.outline).zip(&sections) {
            prop_assert_eq!(&row.text, title);
            prop_assert!(seen.insert(&row.id), "duplicate {}", row.id);
            let marker = format!("id=\"{}\" data-ref=\"{}\"", row.id, row.id);
            prop_assert_eq!(r.html.matches(&marker).count(), 1);
            let token = r.tokens.iter().find(|t| t.id == row.id).unwrap();
            prop_assert_eq!(query(&doc, &token.bundle.selector).unwrap(), vec![node]);
        }
    }

    // Official LyX text/TeX preserves sec:a, sec-a, sec_a as distinct
    // keys. Every form of reference must follow the same complete key.
    #[test]
    fn labels_that_share_an_html_spelling_have_independent_links_and_outline_rows(
        keys in collisions(),
        first in any::<bool>(),
        command in prop::sample::select(vec![
            "ref", "pageref", "nameref", "vpageref", "cpageref", "eqref",
        ]),
    ) {
        let mut marks = String::new();
        let mut refs = String::new();
        for (i, key) in keys.iter().enumerate() {
            marks.push_str(&layout("Standard", &format!("Place{i}\n{}", label(key))));
            refs.insert_str(0, &reference(command, key, ""));
        }
        let refs = layout("Standard", &refs);
        let body = if first { refs + &marks } else { marks + &refs };
        let (doc, r) = render("", &body);
        prop_assert_eq!(r.navigate.labels.len(), keys.len());
        let mut seen = HashSet::new();
        let mut actual = links(&r.html);
        for (i, key) in keys.iter().enumerate().rev() {
            let row = r
                .navigate
                .labels
                .iter()
                .find(|l| l.name.as_ref() == Some(key))
                .unwrap();
            let (target, _, _) = actual.next().unwrap();
            prop_assert_eq!(target, &row.id);
            prop_assert!(seen.insert(target), "shared id {target}");
            let anchor = format!("id=\"{target}\"");
            prop_assert_eq!(r.html.matches(&anchor).count(), 1);
            let token = r.tokens.iter().find(|t| t.id == target).unwrap();
            let source = query(&doc, &token.bundle.selector).unwrap();
            let nodes = query(&doc, "inset[CommandInset label]").unwrap();
            prop_assert_eq!(source, vec![nodes[i]]);
        }
        prop_assert!(actual.next().is_none());
    }

    #[test]
    fn hidden_or_deleted_label_copies_cannot_claim_an_active_destination(
        name in "[a-z]{1,7}:[0-9]{1,6}",
        deleted in any::<bool>(),
        shadow_first in any::<bool>(),
    ) {
        let anchor = label(&name);
        let copy = if deleted {
            format!("\\change_deleted 1 123\n{anchor}\\change_unchanged\n")
        } else {
            plain_inset("Note Note", &anchor)
        };
        let active = format!("Active\n{anchor}");
        let places = if shadow_first {
            copy + &active
        } else {
            active + &copy
        };
        let body = layout("Standard", &(reference("pageref", &name, "") + &places));
        let (doc, r) = render("\\author 1 \"Alice\"\n", &body);
        let row = &r.navigate.labels[0];
        let (href, shown, _) = links(&r.html).next().unwrap();
        prop_assert_eq!(shown, format!("Page: {name}"));
        prop_assert_eq!(&row.id, href);
        let token = r.tokens.iter().find(|t| t.id == href).unwrap();
        let selected = query(&doc, &token.bundle.selector).unwrap();
        let candidates = query(&doc, "inset[CommandInset label]").unwrap();
        prop_assert_eq!(selected, vec![candidates[usize::from(shadow_first)]]);
    }

    #[test]
    fn page_references_and_equation_aliases_do_not_merge_distinct_keys(
        keys in collisions(),
        numbered in any::<bool>(),
        first in any::<bool>(),
    ) {
        let mut refs = String::new();
        for key in &keys {
            refs.push_str(&reference("pageref", key, ""));
        }
        let mut labels = String::new();
        for key in keys.iter().skip(1) {
            labels.push_str(&format!("\\label{{{key}}}"));
        }
        let tex = if numbered {
            format!("\\begin{{equation}}x{labels}\\end{{equation}}")
        } else {
            format!("\\[x{labels}\\]")
        };
        let targets = label(&keys[0]) + &inset(&format!("Formula {tex}"), "");
        let contents = if first {
            refs + &targets
        } else {
            targets + &refs
        };
        let (_, r) = render("", &layout("Standard", &contents));
        let mut seen = HashSet::new();
        prop_assert_eq!(r.navigate.equations.len(), usize::from(numbered));
        for (i, (href, shown, _)) in links(&r.html).enumerate() {
            prop_assert_eq!(shown, format!("Page: {}", keys[i]));
            prop_assert!(seen.insert(href), "shared {}", href);
            prop_assert_eq!(r.html.matches(&format!("id=\"{href}\"")).count(), 1);
            if i == 0 {
                prop_assert_eq!(&r.navigate.labels[0].id, href);
            }
            if i == 1 && numbered {
                prop_assert_eq!(&r.navigate.equations[0].id, href);
            }
        }
        prop_assert_eq!(seen.len(), keys.len());
    }

    #[test]
    fn broken_reference_cannot_jump_to_an_unrelated_active_label(
        keys in collisions(),
        retry in any::<bool>(),
    ) {
        let key = &keys[0];
        let missing = &keys[1];
        let mut body = label(key);
        body.push_str(&reference("pageref", missing, ""));
        let pair = if retry {
            format!("{missing},{key}")
        } else {
            format!("{key},{missing}")
        };
        body.push_str(&reference("pageref", &pair, ""));
        let (_, r) = render("", &layout("Standard", &body));
        let mut refs = links(&r.html);
        let (target, text, _) = refs.next().unwrap();
        prop_assert!(text.starts_with("BROKEN: "), "{}", text);
        prop_assert!(!r.html.contains(&format!("id=\"{target}\"")), "{}", r.html);
        let (target, text, _) = refs.next().unwrap();
        prop_assert!(text.starts_with("Page: "), "{}", text);
        prop_assert_eq!(target, &r.navigate.labels[0].id);
    }

    #[test]
    fn name_and_number_references_share_a_title_until_the_next_heading(
        titles in prop::collection::vec(("[a-zA-Zé字]{1,48}", 1..9usize), 1..9),
        forwards in any::<bool>(),
    ) {
        let mut targets = String::new();
        let mut refs = String::new();
        let mut expected = Vec::new();
        for (h, (title, count)) in titles.iter().enumerate() {
            targets.push_str(&layout("Section", title));
            for n in 0..*count {
                let key = format!("sec:{h}-{n}");
                targets.push_str(&layout("Standard", &label(&key)));
                refs.push_str(&reference("nameref", &key, ""));
                refs.push_str(&reference("ref", &key, ""));
                expected.push((title, (h + 1).to_string()));
            }
        }
        let refs = layout("Standard", &refs);
        let body = if forwards {
            refs + &targets
        } else {
            targets + &refs
        };
        let header = "\\begin_local_layout\nStyle Section\n LabelType Counter\n LabelCounter section\n TocLevel 1\nEnd\n\\end_local_layout\n";
        let (_, r) = render(header, &body);
        let mut items = links(&r.html);
        for (title, num) in expected {
            let (first, text, _) = items.next().unwrap();
            prop_assert_eq!(text, title);
            let (second, text, _) = items.next().unwrap();
            prop_assert_eq!(text, num);
            prop_assert_eq!(first, second);
        }
        prop_assert!(items.next().is_none());
    }

    // Work-area labels clip before adding the status. Formatted cpageref
    // keeps the whole saved list for each unresolved member.
    #[test]
    fn page_link_lists_distinguish_external_coverage_and_resolve_the_first_local_key(
        roles in prop::collection::vec(0..3usize, 1..7),
        command in prop::sample::select(vec!["cpageref", "pageref", "vpageref"]),
        formatted in any::<bool>(),
        list in any::<bool>(),
        star in any::<bool>(),
        prefix in "[a-zé字]{1,18}",
    ) {
        let mut body = String::new();
        let mut known = Vec::new();
        let mut foreign = Vec::new();
        let mut keys = Vec::new();
        for (i, &role) in roles.iter().enumerate() {
            let key = format!("{prefix}{i}");
            if role == 0 {
                body.push_str(&layout("Standard", &format!("Title {i}\n{}", label(&key))));
                known.push(i);
            }
            if role == 1 {
                foreign.push(format!("{key}@other {i}.lyx"));
            }
            keys.push(key);
        }
        let target = keys.join(",");
        let mut options = format!("nolink \"{star}\"\nfilenames \"{}\"\n", foreign.join(","));
        if list {
            options.push_str("tuple \"list\"\n");
        }
        body.push_str(&layout("Standard", &reference(command, &target, &options)));
        let header = format!(
            "\\crossref_package cleveref\n\\use_formatted_ref {}\n",
            u8::from(formatted)
        );
        let (_, r) = render(&header, &body);
        let (destination, text, attributes) = links(&r.html).next().unwrap();
        prop_assert!(
            attributes.contains(&format!("title=\"{target} — ")),
            "{}",
            r.html
        );
        if let Some(&index) = known.first() {
            let row = r
                .navigate
                .labels
                .iter()
                .find(|row| row.name.as_ref() == Some(&keys[index]))
                .unwrap();
            prop_assert_eq!(destination, &row.id);
        }
        let expected = if command == "cpageref" && formatted && !known.is_empty() {
            let mut parts = roles
                .iter()
                .map(|&role| {
                    if role == 0 {
                        "elsewhere"
                    } else {
                        target.as_str()
                    }
                })
                .collect::<Vec<_>>();
            match parts.len() {
                1 => parts[0].to_owned(),
                2 => parts.join(if list { " and " } else { "–" }),
                _ => {
                    let last = parts.pop().unwrap();
                    format!("{}, and {last}", parts.join(", "))
                }
            }
        } else {
            let prefix = match command {
                "pageref" => "Page",
                "cpageref" => "PrefPage",
                _ => "TextPage",
            };
            let mut label = format!("{prefix}{}: {target}", if star { "*" } else { "" });
            if label.chars().count() > 24 {
                label = label.chars().take(23).collect();
                label.push('…');
            }
            let status = if !known.is_empty() {
                ""
            } else if !foreign.is_empty() {
                "UNVERIFIED: "
            } else {
                "BROKEN: "
            };
            format!("{status}{label}")
        };
        prop_assert_eq!(text, expected, "{}", r.html);
    }

    // InsetMathHull::addToToc takes the equation cells, with the
    // label stored separately. LyX also accepts whitespace before {key}.
    #[test]
    fn equation_titles_and_annotations_exclude_only_real_row_metadata(
        keys in prop::collection::vec("[a-z]{2,6}", 1..10),
        gap in "[ \t]{0,6}",
        mode in 0..4usize,
        leading in any::<bool>(),
        inline in any::<bool>(),
    ) {
        let mut rows = String::new();
        let mut snippets = Vec::new();
        let mut labels = Vec::new();
        for (i, key) in keys.iter().enumerate() {
            let key = format!("eq:{key}{i}");
            let label = format!("\\label{gap}{{{key}}}");
            let tag = match mode {
                0 => String::new(),
                1 => format!("\\tag{{T{i}}}"),
                2 => format!("\\tag*{{T{i}}}"),
                _ => format!("\\tag{gap}{{T{i}}}"),
            };
            let expr = format!("x_{{{i}}}+\\text{{label}}+λ+\\%");
            let raw = if leading {
                format!("{label}{expr}{tag}")
            } else {
                format!("{expr}{label}{tag}")
            };
            let tex = format!("\\begin{{equation}}{raw}\\end{{equation}}");
            if inline {
                rows.push_str(&inset(&format!("Formula {tex}"), ""));
            } else {
                rows.push_str(&inset("Formula", &format!("{tex}\n")));
            }
            labels.push(key);
            snippets.push(expr);
        }
        let (_, r) = render("", &layout("Standard", &rows));
        let actual: Vec<_> = r
            .navigate
            .equations
            .iter()
            .map(|entry| entry.text.as_str())
            .collect();
        prop_assert_eq!(&actual, &snippets, "{}", rows);
        let targets: Vec<_> = r
            .navigate
            .equations
            .iter()
            .map(|entry| entry.name.as_deref().unwrap())
            .collect();
        prop_assert_eq!(targets, labels);
        let annotations: Vec<_> = r
            .html
            .split("application/x-tex\">")
            .skip(1)
            .map(|s| s.split_once("</annotation>").unwrap().0)
            .collect();
        prop_assert_eq!(annotations, snippets);
    }

    // LyX 2.5.1 InsetRef::xhtml and displayString preserve repeated keys
    // and use an en dash between the ends of a two-label vref range.
    #[test]
    fn a_reference_list_maps_to_one_inset_and_keeps_each_destination(
        labels in 2..10usize,
        keys in prop::collection::vec(0..22usize, 2..15),
        command in prop::sample::select(vec!["ref", "eqref", "vref", "nameref"]),
        zref in any::<bool>(),
        list in any::<bool>(),
        ahead in any::<bool>(),
    ) {
        let mut entries = String::new();
        for n in 1..=labels {
            entries.push_str(&layout(
                "Section",
                &format!("Heading{n}\n{}", label(&format!("topic:{n}"))),
            ));
        }
        let key_list: Vec<_> = keys
            .iter()
            .map(|k| format!("topic:{}", k % labels + 1))
            .collect();
        let package = if zref { "zref" } else { "refstyle" };
        let header = format!(
            "\\crossref_package {package}\n\\begin_local_layout\nFormat 111\nStyle Section\n LabelCounter section\n TocLevel 1\nEnd\n\\end_local_layout\n"
        );
        let options = if list { "tuple \"list\"\n" } else { "" };
        let refs = layout(
            "Standard",
            &reference(command, &key_list.join(","), options),
        );
        let source = if ahead {
            refs + &entries
        } else {
            entries + &refs
        };
        let (doc, r) = render(&header, &source);
        let mut actual = links(&r.html);
        let mut run = &r.html[r.html.find("<a class=\"ref").unwrap()..];
        for (i, k) in keys.iter().enumerate() {
            let n = k % labels + 1;
            let expected = match command {
                "eqref" => format!("({n})"),
                "nameref" => format!("Heading{n}"),
                _ => n.to_string(),
            };
            let (id, shown, _) = actual.next().unwrap();
            prop_assert_eq!(id, format!("topic_{n}"));
            prop_assert_eq!(shown, expected);
            if i > 0 {
                let sep = match keys.len() {
                    2 if command == "vref" && (!zref || !list) => "–",
                    2 => " and ",
                    len if i + 1 == len => ", and ",
                    _ => ", ",
                };
                prop_assert!(run.starts_with(&format!("{sep}<a ")), "{}", run);
            }
            run = run.split_once("</a>").unwrap().1;
        }
        prop_assert!(actual.next().is_none());
        let owners = query(&doc, "inset[CommandInset ref]").unwrap();
        let matches = r
            .tokens
            .iter()
            .filter(|t| query(&doc, &t.bundle.selector).unwrap() == owners)
            .count();
        prop_assert_eq!(matches, 1);
    }
}
