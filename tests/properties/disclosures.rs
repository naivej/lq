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

    // DL131 / DL133. A whole-inset marker wraps the button and all its
    // contents. It remains one change even if the body has several layouts.
    #[test]
    fn whole_inset_changes_keep_disclosures_bodies_and_owners_together(
        spec in prop::sample::select(vec![
            ("Foot", "foot", "1"),
            ("Note Note", "note note-note", "Note"),
            ("Note Comment", "note note-comment", "Comment"),
            ("Note Greyedout", "note note-greyedout", "Greyedout"),
            ("Marginal", "marginal", "Margin"),
            ("Box Boxed", "box boxed", "Box"),
            ("Float figure", "float float-figure", "Float: Figure"),
            ("Float table", "float float-table", "Float: Table"),
            ("Wrap figure", "wrap wrap-right wrap-figure", "Wrap: Figure"),
            ("Branch Demo", "branch", "Branch: Demo"),
            ("ERT", "ert", "ERT"),
            ("Phantom Phantom", "phantom", "Phantom"),
            ("Phantom HPhantom", "phantom", "HPhantom"),
            ("Phantom VPhantom", "phantom", "VPhantom"),
            ("Index idx", "index-marker", "Idx"),
            ("Nomenclature", "nomencl", "Nom"),
            ("Argument 1", "argument short-title", "Short Title"),
        ]),
        open in any::<bool>(),
        count in 1..4usize,
        word in prop::sample::select(vec!["Éléphant", "木", "R", "🤖"]),
    ) {
        let (kind, class, label) = spec;
        let header = "\\author 17 \"Review\"\n\\branch Demo\n\\selected 1\n\\end_branch\n";
        let mut body = if open {
            "status open\n\n"
        } else {
            "status collapsed\n\n"
        }
        .to_string();
        for i in 0..count {
            body.push_str(&layout("Plain Layout", &format!("Inside{word}{i}end")));
        }
        for (change, tag) in [("deleted", "del"), ("inserted", "ins")] {
            let source = layout(
                "Standard",
                &format!("Before\n{}After", tracked(change, &inset(kind, &body))),
            );
            let (doc, r) = render(header, &source);
            let html = &r.html;
            prop_assert_eq!(r.changes.len(), 1, "{}", html);
            prop_assert_eq!(&r.changes[0].snippet, &format!("[{kind}]"));
            prop_assert_eq!(&r.changes[0].author, "Review");
            prop_assert!(has_whole_inset_wrap(html, tag, class), "{}", html);
            let (before, after) = html.split_once(&format!("</{tag}>")).unwrap();
            prop_assert!(
                before.contains("Before")
                    && before.ends_with("</details>")
                    && after.contains("After"),
                "{}",
                html
            );
            prop_assert!(before.contains(&format!(">{label}</summary>")), "{}", html);
            for i in 0..count {
                let needle = format!("Inside{word}{i}end");
                prop_assert_eq!(before.matches(&needle).count(), 1, "{}", html);
            }
            let details = before
                .split_once("<details ")
                .unwrap()
                .1
                .split_once('>')
                .unwrap()
                .0;
            let id = details
                .split_once("data-ref=\"")
                .unwrap()
                .1
                .split_once('"')
                .unwrap()
                .0;
            let token = r.tokens.iter().find(|t| t.id == id).unwrap();
            prop_assert_eq!(
                query(&doc, &token.bundle.selector).unwrap(),
                query(&doc, &format!("inset[{kind}]")).unwrap()
            );
        }
    }

    // DL048. GraphicBoxes show controls at normal size in the work area.
    #[test]
    fn graphic_boxes_expose_named_arguments_without_transforming_the_contents(
        spec in prop::sample::select(vec![
            ("Rotatebox", ["Origin", "Angle"]),
            ("Scalebox", ["H-Factor", "V-Factor"]),
            ("Resizebox", ["Width", "Height"]),
            ("Reflectbox", ["", ""]),
        ]),
        reverse in any::<bool>(),
        opened in any::<bool>(),
        arg in 1..360usize,
    ) {
        let (kind, names) = spec;
        let mut body = String::new();
        let mut expected = vec![kind];
        for slot in if reverse { [1, 0] } else { [0, 1] } {
            if names[slot].is_empty() {
                continue;
            }
            let value = match (kind, slot) {
                ("Rotatebox", 0) => "origin=c".into(),
                ("Resizebox", _) => format!("{}pt", arg + slot),
                _ => (arg + slot).to_string(),
            };
            let inset = plain_inset(&format!("Argument {}", slot + 1), &value);
            expected.push(names[slot]);
            body.push_str(&inset);
        }
        body.push_str("OriginalText");
        let graphic = plain_inset(&format!("Flex {kind}"), &body);
        let source = if opened {
            graphic.replace("status collapsed", "status open")
        } else {
            graphic
        };
        let (doc, r) = render("", &layout("Standard", &source));
        let html = r.html.as_str();
        prop_assert_eq!(marks(html, "disclose-summary"), expected);
        prop_assert_eq!(html.matches("OriginalText").count(), 1);
        for excluded in [
            "transform:",
            "rotate(",
            "scale(",
            "scaleX(",
            "Short Title",
            "height:",
            "width:",
        ] {
            prop_assert!(!html.contains(excluded), "{}", html);
        }
        for token in &r.tokens {
            let owners = query(&doc, &token.bundle.selector).unwrap();
            prop_assert_eq!(owners.len(), 1, "{}", token.bundle.selector);
        }
    }

    #[test]
    fn horizontal_spaces_keep_their_own_lyx_marks_and_normal_spaces_stay_plain(
        kinds in prop::collection::vec(
            prop::sample::select(vec![
                ("~", "space-mark protected latex baseline"),
                ("\\space{}", "space-mark normal special baseline"),
                (
                    "\\textvisiblespace{}",
                    "space-mark visible foreground baseline",
                ),
                ("\\thinspace{}", "space-mark thin latex deep"),
                ("\\negthinspace{}", "space-mark thin latex deep"),
                ("\\medspace{}", "space-mark med latex deep"),
                ("\\negmedspace{}", "space-mark med latex deep"),
                ("\\thickspace{}", "space-mark thick latex deep"),
                ("\\negthickspace{}", "space-mark thick latex deep"),
                ("\\quad{}", "space-mark quad special deep"),
                ("\\qquad{}", "space-mark qquad special deep"),
                ("\\enskip{}", "space-mark enskip special deep"),
                ("\\enspace{}", "space-mark enspace latex deep"),
                ("\\dotfill{}", "hfill dotfill"),
                ("\\hrulefill{}", "hfill hrulefill"),
                ("\\hfill{}", "hfill"),
                ("\\leftarrowfill{}", "hfill leftarrowfill"),
                ("\\rightarrowfill{}", "hfill rightarrowfill"),
                ("\\hspace*{\\fill}", "hfill hfill-protected"),
            ]),
            1..25,
        ),
        protected in any::<bool>(),
        negative in any::<bool>(),
        length in 1..32usize,
        unit in prop::sample::select(vec!["pt", "em", "mm", "cm"]),
    ) {
        let mut text = String::from("Ordinary spaces\n");
        let mut expected = String::from("Ordinary spaces");
        for (name, classes) in kinds {
            text.push_str(&inset(&format!("space {name}"), ""));
            expected.push_str(&format!(
                r#"<span class="{classes}" aria-hidden="true"></span>"#
            ));
        }
        let sign = if negative { "-" } else { "" };
        let name = if protected {
            "space \\hspace*{}"
        } else {
            "space \\hspace{}"
        };
        let color = if protected { "latex" } else { "special" };
        let mark = if negative { "arrow" } else { "deep" };
        text.push_str(&inset(name, &format!("\\length {sign}{length}{unit}\n")));
        text.push_str("And more");
        expected.push_str(&format!(r#"<span class="space-mark custom {color} {mark}" style="width: {length}{unit}" aria-hidden="true"></span>And more"#));
        let (_, r) = render("", &layout("Standard", &text));
        prop_assert!(r.html.contains(&expected), "{}", r.html);
    }

    // LyX 2.5.1 XHTML keeps the Standard paragraph around a footnote,
    // greyed-out note or box even when its text contains "word wrap".
    #[test]
    fn only_a_standalone_wrap_can_replace_the_parent_paragraph(
        kind in prop::sample::select(vec![
            "Note Note",
            "Note Greyedout",
            "Foot",
            "Marginal",
            "Box Frameless",
            "Float figure",
        ]),
        start in "[A-Za-z]{1,16}",
        ending in prop::sample::select(vec!["wrap", "wrapping", "wrapped", "wrapper"]),
        reverse in any::<bool>(),
    ) {
        let text = format!("{start} {ending}");
        let ordinary = plain_inset(kind, &text);
        let wrap = plain_inset("Wrap figure", "Wrapped figure");
        let pair = if reverse {
            format!("{ordinary}{wrap}")
        } else {
            format!("{wrap}{ordinary}")
        };
        let source =
            layout("Standard", &ordinary) + &layout("Standard", &wrap) + &layout("Standard", &pair);
        let (_, response) = render("", &source);
        let owners = response
            .tokens
            .iter()
            .map(|token| token.bundle.selector.as_str())
            .filter(|s| s.starts_with("layout[Standard]"))
            .collect::<Vec<_>>();
        prop_assert_eq!(
            owners,
            vec![
                "layout[Standard]:nth-match(1)",
                "layout[Standard]:nth-match(3)"
            ]
        );
        prop_assert_eq!(response.html.matches("class=\"standard\"").count(), 2);
        // "e wrap" can also occur inside class="disclose wrap".
        let visible = response
            .html
            .split('>')
            .filter_map(|tail| tail.split_once('<'))
            .filter(|(content, _)| content.trim() == text)
            .count();
        prop_assert_eq!(visible, 2, "{}", response.html);
    }

    // The same paragraph may cross several output batches. Its size must
    // not affect any surrounding styles, sibling text, counters or owners.
    #[test]
    fn large_nested_bodies_preserve_sibling_text_and_owner_order(
        kinds in prop::collection::vec(
            prop::sample::select(vec![
                "Box Frameless",
                "Note Note",
                "Note Greyedout",
                "Box Boxed",
                "Marginal",
                "Foot",
                "Phantom Phantom",
            ]),
            1..7,
        ),
        size in prop_oneof![1..350000usize, Just(16384), Just(65536)],
        before in prop_oneof![0usize..120, 65500usize..66000],
        styled in any::<bool>(),
        siblings in any::<bool>(),
    ) {
        let mut body = if styled {
            "\\emph on\nReplaceHere\n\\emph default\n".to_string()
        } else {
            "ReplaceHere\n".to_string()
        };
        for (i, kind) in kinds.iter().enumerate() {
            let inner = plain_inset(kind, &body);
            body = if siblings {
                format!("Before{i}\n{inner}After{i}\n")
            } else {
                inner
            };
        }
        // Exercise both a fresh paragraph and reused space after a large
        // one. An empty paragraph inside a note must never show old text.
        let mut source = layout("Standard", &"a".repeat(before));
        for kind in &kinds {
            source += &layout("Standard", &plain_inset(kind, "Prelude"));
        }
        source += &layout("Standard", &body);
        for kind in kinds.iter().rev() {
            let note = inset(
                kind,
                &(layout("Plain Layout", "  ") + &layout("Plain Layout", "Tail")),
            );
            source += &layout("Standard", &note);
        }
        source += &layout("Standard", "End");
        let value = "x".repeat(size) + "🌿 <字> &";
        let escaped = "x".repeat(size) + "🌿 &lt;字&gt; &amp;";
        let (_, small) = render("", &source);
        let (_, large) = render("", &source.replace("ReplaceHere", &value));
        prop_assert_eq!(small.html.matches("ReplaceHere").count(), 1);
        prop_assert_eq!(large.html.matches("Prelude").count(), kinds.len());
        prop_assert_eq!(large.html.matches("Tail").count(), kinds.len());
        prop_assert!(
            small.html.replace("ReplaceHere", &escaped) == large.html,
            "size = {}, kinds = {:?}",
            size,
            kinds
        );
        prop_assert_eq!(
            serde_json::to_value(small.tokens).unwrap(),
            serde_json::to_value(large.tokens).unwrap()
        );
    }

    #[test]
    fn neighboring_disclosures_escape_each_label_once_and_keep_their_own_content(
        rows in prop::collection::vec((0..5usize, 1..6usize), 2..10),
        name in prop::sample::select(vec!["A & B", "<tag>", "字's", "1 > 0", "A &amp; B"]),
        change in prop::sample::select(vec!["inserted", "deleted"]),
    ) {
        let header =
            format!("\\author 17 \"Review\"\n\\branch {name}\n\\selected 1\n\\end_branch\n");
        let mut source = String::new();
        let mut expected = Vec::new();
        for (i, (kind, n)) in rows.into_iter().enumerate() {
            let (tag, label) = match kind {
                0 => ("Note Note".to_owned(), "Note".to_owned()),
                1 => ("Note Comment".to_owned(), "Comment".to_owned()),
                2 => ("Marginal".to_owned(), "Margin".to_owned()),
                3 => ("Note Greyedout".to_owned(), "Greyedout".to_owned()),
                _ => (format!("Branch {name}"), format!("Branch: {name}")),
            };
            let contents = format!("Body{i}.{}", name.repeat(n));
            let nested = plain_inset(&tag, &contents);
            source.push_str(&format!("left{i}\n{}right{i}\n", tracked(change, &nested)));
            expected.push((label, contents));
        }
        let (_, r) = render(&header, &layout("Standard", &source));
        let escape = |s: &str| {
            s.replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
                .replace('\'', "&#39;")
                .replace('"', "&quot;")
        };
        let mut html = r.html.as_str();
        for (i, (label, contents)) in expected.iter().enumerate() {
            let (left, rest) = html.split_once("</details>").unwrap();
            let (summary, body) = left.split_once("</summary>").unwrap();
            prop_assert!(summary.contains(&format!("left{i}")), "{}", summary);
            prop_assert!(
                summary.ends_with(&format!(">{}", escape(label))),
                "{}",
                summary
            );
            prop_assert_eq!(body.matches(&escape(contents)).count(), 1, "{}", body);
            let (_, tail) = rest.split_once(&format!("right{i}")).unwrap();
            html = tail;
        }
        prop_assert_eq!(r.changes.len(), expected.len());
        prop_assert!(!html.contains("<details"));
    }

    // The work area marks each inset with its enclosing change. Preview
    // must give the webview the same answer as finding the nearest live
    // <ins> or <del>, including after an inner change ends.
    #[test]
    fn disclosures_follow_the_nearest_open_change_and_restore_the_outer_mark(
        outer in prop::sample::select(vec!["", "inserted", "deleted"]),
        rows in prop::collection::vec(
            (
                prop::sample::select(vec!["", "inserted", "deleted"]),
                prop::sample::select(vec!["Foot", "Note Note", "Box Boxed", "Phantom Phantom"]),
            ),
            1..12,
        ),
        description in any::<bool>(),
    ) {
        let wrap = |kind: &str, body: String| {
            if kind.is_empty() {
                body
            } else {
                tracked(kind, &body)
            }
        };
        let mut expected = vec![outer];
        let mut body = String::new();
        for (kind, inset) in rows {
            let inner = plain_inset(inset, &plain_inset("Note Note", "Inner"));
            body.push_str(&wrap(kind, inner));
            let nearest = if kind.is_empty() { outer } else { kind };
            expected.extend([nearest, nearest]);
            body.push_str(&plain_inset("Foot", "After"));
            expected.push(outer);
        }
        let name = if description { "Description" } else { "Standard" };
        let block = "Term definition\n".to_owned() + &plain_inset("Box Boxed", &body);
        let paragraph = wrap(outer, block) + &plain_inset("Note Note", "Outside");
        expected.push("");
        let (_, r) = render("\\author 17 \"Reviewer\"\n", &layout(name, &paragraph));
        let actual = r
            .html
            .split("<details ")
            .skip(1)
            .map(|tail| {
                let (attrs, _) = tail.split_once('>').unwrap();
                if attrs.contains("data-change-kind=\"ins\"") {
                    "inserted"
                } else if attrs.contains("data-change-kind=\"del\"") {
                    "deleted"
                } else {
                    ""
                }
            })
            .collect::<Vec<_>>();
        prop_assert_eq!(actual, expected);
    }
}
