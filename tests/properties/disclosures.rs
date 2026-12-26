//! Disclosures, change boundaries and the counters inside them.
use super::*;

fn marks(html: &str, class: &str) -> Vec<String> {
    html.split(&format!("<summary class=\"{class}\">"))
        .skip(1)
        .map(|s| s.split_once("</summary>").unwrap().0.to_string())
        .collect()
}

fn tracked(kind: &str, body: &str) -> String {
    format!("\\change_{kind} 17 1715311902\n{body}\\change_unchanged\n")
}

fn display(name: &str) -> String {
    inset(
        &format!("Formula \\begin{{equation}}{name}\\end{{equation}}"),
        "",
    )
}

proptest! {
    #![proptest_config(crate::common::property_cases(32))]

    // LyX 2.5.0 article XHTML and support/counter_reps.cpp. The tenth
    // footnote in a title uses "?", and an abstract starts ordinary notes.
    #[test]
    fn title_symbols_ignore_deleted_notes_and_do_not_grow_past_the_ninth(
        deleted in prop::collection::vec(any::<bool>(), 1..24),
        layout_name in prop::sample::select(vec!["Title", "Author", "Date"]),
        wrapped in any::<bool>(),
        abstract_count in 1..5usize,
    ) {
        let symbols = ["*", "†", "‡", "§", "¶", "‖", "**", "††", "‡‡"];
        let mut active = 0;
        let mut expected = Vec::new();
        let mut title = String::from("Front\n");
        for (i, gone) in deleted.into_iter().chain([false; 10]).enumerate() {
            let foot = plain_inset("Foot", &format!("TitleNote{i}end"));
            let whole = if wrapped {
                plain_inset("Box Boxed", &foot)
            } else {
                foot
            };
            title.push_str(&tracked(if gone { "deleted" } else { "inserted" }, &whole));
            title.push_str("Next\n");
            expected.push(*symbols.get(active).unwrap_or(&"?"));
            if !gone {
                active += 1;
            }
        }
        let mut source = layout(layout_name, &title);
        source.push_str(&layout(
            "Abstract",
            &plain_inset("Foot", "Summary").repeat(abstract_count),
        ));
        source.push_str(&layout("Standard", &plain_inset("Foot", "Body")));
        let (_, r) = render("\\author 17 \"Review\"\n", &source);
        prop_assert_eq!(marks(&r.html, "foot_intitle_label"), expected);
        prop_assert_eq!(
            marks(&r.html, "foot_label"),
            (1..=abstract_count + 1)
                .map(|n| n.to_string())
                .collect::<Vec<_>>()
        );
    }

    // InsetText::updateBuffer saves, resets and restores counters around
    // non-output insets. Each nested note has independent local counters.
    #[test]
    fn private_note_counters_cannot_advance_ordinary_notes_or_claim_equations(
        private in prop::sample::select(vec!["Note Note", "Note Comment"]),
        first in 1..4usize,
        inner in 1..5usize,
        depth in 1..5usize,
        review in any::<bool>(),
    ) {
        let section = |label: &str| plain_inset("Foot", label) + &display(label);
        let mut hidden = String::new();
        let mut expected: Vec<String> = (1..=first).map(|i| i.to_string()).collect();
        for _ in 0..depth {
            hidden = plain_inset(private, &(section("hidden").repeat(inner) + &hidden));
            expected.extend((1..=inner).map(|i| i.to_string()));
        }
        let mut source = section("before").repeat(first);
        source.push_str(&hidden);
        if review {
            source.push_str(&tracked("deleted", &plain_inset("Foot", "deleted")));
            expected.push((first + 1).to_string());
        }
        source.push_str(&section("after"));
        expected.push((first + 1).to_string());
        let (_, r) = render("\\author 17 \"Review\"\n", &layout("Standard", &source));
        prop_assert_eq!(marks(&r.html, "foot_label"), expected);
        prop_assert!(r.html.matches(">hidden</").count() >= inner * depth);
        prop_assert_eq!(r.navigate.equations.len(), first + 1);
        for (i, e) in r.navigate.equations.iter().enumerate() {
            prop_assert_eq!(&e.number, &(i + 1).to_string());
            prop_assert!(!e.text.contains("hidden"));
            prop_assert_eq!(&e.id, &format!("eq-{}", i + 1));
        }
    }

    // InsetFoot::updateBuffer uses theCounter, like the reference in
    // Synthetic/outline_audit/counters.lyx. The XHTML superscript itself
    // instead uses HTMLLabel (only the local part of the number).
    #[test]
    fn chapter_resets_footnote_labels_and_matches_the_work_area_counter(
        chapters in prop::collection::vec(prop::collection::vec(any::<bool>(), 1..8), 2..6),
        shadow in any::<bool>(),
    ) {
        let mut source = String::new();
        let mut expected = Vec::new();
        for (i, flags) in chapters.into_iter().enumerate() {
            source.push_str(&layout("Chapter", &format!("Chapter{i}")));
            let mut n = 1;
            for gone in flags.into_iter().chain([false]) {
                let foot = plain_inset("Foot", "Inner");
                let body = if shadow {
                    plain_inset("Flex Emph", &foot)
                } else {
                    foot
                };
                source.push_str(&layout(
                    "Standard",
                    &tracked(if gone { "deleted" } else { "inserted" }, &body),
                ));
                expected.push(format!("{}.{}", i + 1, n));
                if !gone {
                    n += 1;
                }
            }
        }
        let header = "\\author 17 \"Review\"\n\\begin_local_layout\nStyle Chapter\n TocLevel 0\n LabelCounter chapter\nEnd\n\\end_local_layout\n";
        let (_, r) = render(header, &source);
        prop_assert_eq!(marks(&r.html, "foot_label"), expected);
    }

    #[test]
    fn local_layouts_choose_title_or_body_notes_independently_of_the_html_tag(
        title in any::<bool>(),
        count in 1..10usize,
        name in prop::sample::select(vec!["Title", "Acknowledgment", "Standard"]),
    ) {
        let active = if title { 1 } else { 0 };
        let header = format!(
            "\\begin_local_layout\nStyle {name}\n InTitle {active}\nEnd\n\\end_local_layout\n"
        );
        let (_, r) = render(
            &header,
            &layout(name, &plain_inset("Foot", "Words").repeat(count)),
        );
        let class = if title {
            "foot_intitle_label"
        } else {
            "foot_label"
        };
        let labels = marks(&r.html, class);
        prop_assert_eq!(labels.len(), count, "{}", r.html);
        prop_assert_eq!(&labels[0], if title { "*" } else { "1" });
    }
}
