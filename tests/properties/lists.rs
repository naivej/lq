use super::*;

#[derive(Debug, Clone)]
struct List {
    style: usize,
    entries: Vec<(usize, Option<List>)>,
}

fn lists() -> impl Strategy<Value = List> {
    let form = |nested| {
        (0..3usize, prop::collection::vec((0..5usize, nested), 1..5))
            .prop_map(|(style, entries)| List { style, entries })
    };
    form(Just(None).boxed())
        .prop_recursive(4, 32, 4, move |list| form(prop::option::of(list).boxed()))
}

// Generate LyX and the expected list tree together. In particular, a jump
// into a nested list belongs to the preceding item, including a definition.
fn write_list(list: &List, depth: usize, source: &mut String, expected: &mut String) {
    let (name, tag) = [
        ("Itemize", "ul"),
        ("Enumerate", "ol"),
        ("Description", "dl"),
    ][list.style];
    let start = if tag == "ol" {
        format!(
            "<ol class=\"enum{}\">",
            ["i", "ii", "iii", "iv"][depth.min(3)]
        )
    } else {
        format!("<{tag}>")
    };
    expected.push_str(&start);
    for (index, (gap, child)) in list.entries.iter().enumerate() {
        source.push_str(&layout(name, "Term text"));
        let end = if tag == "dl" {
            expected.push_str("<dt>Term</dt><dd>text");
            "</dd>"
        } else {
            expected.push_str("<li>Term text");
            "</li>"
        };
        if child.is_some() {
            source.push_str("\\begin_deeper\n");
        }
        match gap {
            0 => {}
            1 => source.push_str(&layout("Standard", "")),
            i => source.push_str(&layout(
                "Standard",
                &inset(
                    ["Newpage newpage", "Separator plain", "VSpace smallskip"][*i - 2],
                    "",
                ),
            )),
        }
        if let Some(child) = child {
            write_list(child, depth + usize::from(tag == "ol"), source, expected);
            source.push_str("\\end_deeper\n");
        }
        expected.push_str(end);
        // LyX's User Guide §3.4.6 splits a list with a Standard separator.
        // The 2.5.0 XHTML exporter closes the current level on all four gaps.
        if *gap != 0 && child.is_none() && index + 1 < list.entries.len() {
            expected.push_str(&format!("</{tag}>{start}"));
        }
    }
    expected.push_str(&format!("</{tag}>"));
}

proptest! {
    #![proptest_config(crate::common::property_cases(32))]

    #[test]
    fn list_tree_survives_breaks_and_restarts_at_visible_paragraphs(
        sections in prop::collection::vec(lists(), 1..4),
    ) {
        let mut body = String::new();
        let mut expected = String::from("<article>");
        for list in &sections {
            write_list(list, 0, &mut body, &mut expected);
            body.push_str(&layout("Standard", "Stop"));
            expected.push_str("<div>Stop</div>");
        }
        expected.push_str("</article>");
        let (_, response) = render("", &body);
        let attrs = regex::Regex::new(r"<(article|li|div|dl|dt|dd) [^>]*>").unwrap();
        let actual = attrs.replace_all(&response.html, "<$1>");
        prop_assert_eq!(actual, expected);
    }

    // A Standard paragraph cannot increase the maximum nesting depth.
    // LyX 2.5.0 XHTML starts a fresh top-level list for B followed by C.
    #[test]
    fn standard_followed_by_an_extra_deeper_recovers_at_the_same_level(
        style in prop::sample::select(vec!["Itemize", "Enumerate"]),
        gap in prop::sample::select(vec![String::new(), inset("Newpage newpage", "")]),
        count in 1..8usize,
    ) {
        let body = layout(style, "A")
            + &layout("Standard", &gap)
            + "\\begin_deeper\n"
            + &layout(style, "B").repeat(count)
            + "\\end_deeper\n"
            + &layout(style, "C");
        let (_, response) = render("", &body);
        let list = if style == "Itemize" { "ul" } else { "ol" };
        prop_assert_eq!(
            response.html.matches(&format!("<{list}")).count(),
            2,
            "{}",
            response.html
        );
        prop_assert_eq!(response.html.matches("<li ").count(), count + 2);
        prop_assert!(
            response.html.contains(&format!(">A</li></{list}><{list}")),
            "{}",
            response.html
        );
        prop_assert!(!response.html.contains("enumii"));
    }

    #[test]
    fn nested_list_boundaries_advance_each_counter_only_once(
        levels in prop::collection::vec((0..3usize, any::<bool>()), 1..5),
    ) {
        let mut body = layout(
            "Standard",
            &inset(
                "Float figure",
                &layout(
                    "Plain Layout",
                    &plain_inset("Caption Standard", "EndCaption"),
                ),
            ),
        );
        for (i, &(style, deleted)) in levels.iter().enumerate().rev() {
            let head = layout(["Itemize", "Enumerate", "Description"][style], "Term text");
            let kind = if deleted { "deleted" } else { "inserted" };
            let content = format!(
                "\\change_{kind} 33 {i}\nEdit{i}\n\\change_unchanged\n{}{}{}",
                plain_inset("Foot", &format!("Note{i}")),
                inset(
                    "Formula",
                    &format!("\\begin{{equation}}\nx\\label{{eq{i}}}\n\\end{{equation}}\n")
                ),
                inset("Box Boxed", &format!("status collapsed\n\n{body}")),
            );
            body = head + &layout("Standard", &content);
        }
        let (_, response) = render("\\author 33 \"Reader\"\n", &body);
        prop_assert_eq!(response.navigate.figures.len(), 1);
        prop_assert_eq!(response.html.matches("EndCaption").count(), 1);
        prop_assert_eq!(response.navigate.equations.len(), levels.len());
        prop_assert_eq!(response.changes.len(), levels.len());
        for (i, row) in response.navigate.equations.iter().enumerate() {
            prop_assert_eq!(&row.number, &(i + 1).to_string());
            prop_assert_eq!(&row.name, &Some(format!("eq{i}")));
            prop_assert_eq!(&response.changes[i].snippet, &format!("Edit{i}"));
            prop_assert_eq!(response.html.matches(&format!("Note{i}")).count(), 1);
            prop_assert_eq!(
                response
                    .html
                    .matches(&format!("foot_label\">{}<", i + 1))
                    .count(),
                1,
                "{}",
                response.html
            );
        }
    }
}
