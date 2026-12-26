use super::*;

fn language(rtl: bool) -> &'static str {
    if rtl { "hebrew" } else { "english" }
}

proptest! {
    #![proptest_config(crate::common::property_cases(32))]

    // DL045 and DL063. LyX 2.5.0 XHTML declares en-US for the English
    // document even when the opaque preamble contains "language hebrew".
    #[test]
    fn preamble_text_never_overrides_direction_indent_or_justification(
        rtl in any::<bool>(),
        indent in any::<bool>(),
        justify in any::<bool>(),
        length in 1..20usize,
        hidden in 1..10usize,
    ) {
        let sep = if indent { "indent" } else { "skip" };
        let other = if indent { "skip" } else { "indent" };
        let ignore = format!(
            "language {}\njustification {}\nparagraph_indentation 32pt\nparagraph_separation {other}\n",
            language(!rtl),
            !justify
        );
        let header = format!(
            "\\begin_preamble\n\\iffalse\n{}\\fi\n\\end_preamble\n\\language {}\n\\justification {justify}\n\\paragraph_separation {sep}\n\\paragraph_indentation {length}em\n",
            ignore.repeat(hidden),
            language(rtl)
        );
        let (_, response) = render(&header, &layout("Standard", "Example"));
        let tag = paragraph_opening(&response.html, "Example");
        let align = if justify {
            "justify"
        } else if rtl {
            "right"
        } else {
            "left"
        };
        prop_assert_eq!(tag.contains("direction: rtl"), rtl);
        prop_assert!(tag.contains(&format!("text-align: {align}")), "{}", tag);
        prop_assert!(
            response.html.contains(&format!("data-par-sep=\"{sep}\"")),
            "{}",
            response.html
        );
        prop_assert_eq!(
            response.html.contains(&format!("--par-indent: {length}em")),
            indent
        );
        prop_assert!(!response.html.contains("32pt"));
    }

    #[test]
    fn class_direction_tracks_the_first_character_and_explicit_alignment_is_physical(
        rtl in any::<bool>(),
        justify in any::<bool>(),
        default in prop::sample::select(vec!["left", "right", "center", "block"]),
        rows in prop::collection::vec(
            (
                prop::sample::select(vec!["default", "left", "center", "right", "block"]),
                prop::option::of(any::<bool>()),
                prop::sample::select(vec![
                    ("", ""),
                    ("single", "1"),
                    ("onehalf", "1.5"),
                    ("double", "2"),
                    ("other 1.75", "1.75"),
                ]),
                any::<bool>(),
            ),
            1..12,
        ),
    ) {
        let header = format!("\\language {}\n\\justification {justify}\n", language(rtl));
        let class = format!("Style Standard\nAlign {default}\nEnd\n");
        let mut body = String::new();
        for (i, (align, first, (space, _), noindent)) in rows.iter().enumerate() {
            let initial = first.map(language).unwrap_or("default");
            let later = language(!first.unwrap_or(rtl));
            let prop = if *noindent { "\\noindent" } else { "\\indent" };
            let spacing = if space.is_empty() {
                String::new()
            } else {
                format!("\\paragraph_spacing {space}\n")
            };
            body.push_str(&layout("Standard",&format!(
                "\\align {align}\n{prop}\n{spacing}\\lang {initial}\nStart{i}x\n\\lang {later}\nEnd"
            )));
        }
        let html = alignment_html(&header, &body, &class);
        for (i, &(align, first, (_, height), noindent)) in rows.iter().enumerate() {
            let tag = paragraph_opening(&html, &format!("Start{i}x"));
            let rtl = first.unwrap_or(rtl);
            let expected = match (align, default, rtl) {
                ("default", "left", true) => "right",
                ("default", "right", true) => "left",
                ("default", class, _) => class,
                (explicit, _, _) => explicit,
            };
            let css = match expected {
                "block" if justify => "justify",
                "block" if rtl => "right",
                "block" => "left",
                name => name,
            };
            prop_assert_eq!(tag.contains("direction: rtl"), rtl, "{}", tag);
            prop_assert!(tag.contains(&format!("text-align: {css}")), "{}", tag);
            prop_assert_eq!(
                tag.contains("text-indent: 0"),
                noindent || matches!(expected, "center" | "right")
            );
            if height.is_empty() {
                prop_assert!(!tag.contains("line-height:"), "{}", tag);
            } else {
                prop_assert!(tag.contains(&format!("line-height: {height}")), "{}", tag);
            }
        }
    }

    #[test]
    fn repeated_child_languages_are_local_and_master_justification_survives(
        master_rtl in any::<bool>(),
        justify in any::<bool>(),
        choices in prop::collection::vec(any::<bool>(), 1..10),
    ) {
        let work = WorkDir::new();
        fs::write(
            work.path().join("article.layout"),
            "Style Standard\n  Align Block\nEnd\n",
        )
        .unwrap();
        let mut body = String::new();
        let mut expected = Vec::new();
        for use_child in choices {
            if use_child {
                let child = mini_lyx(
                    &format!(
                        "\\textclass article\n\\language {}\n\\justification {}\n",
                        language(!master_rtl),
                        !justify
                    ),
                    &layout("Standard", "ChildParagraph"),
                );
                fs::write(work.path().join("child.lyx"), child).unwrap();
                body.push_str(&layout(
                    "Standard",
                    &inset(
                        "CommandInset include",
                        "LatexCommand input\nfilename \"child.lyx\"\n",
                    ),
                ));
                expected.push(!master_rtl);
            }
            body.push_str(&layout("Standard", "ParentParagraph"));
            expected.push(master_rtl);
        }
        let text = mini_lyx(
            &format!(
                "\\textclass article\n\\language {}\n\\justification {justify}\n",
                language(master_rtl)
            ),
            &body,
        );
        let path = work.path().join("main.lyx");
        fs::write(&path, &text).unwrap();
        let response = render_live_html(
            &parse(&text, false).unwrap(),
            LiveRenderOptions {
                layouts_dir: Some(work.path().into()),
                file_path: Some(path),
                ..Default::default()
            },
        )
        .unwrap();
        let re = regex::Regex::new(r"<div [^>]*>(Child|Parent)Paragraph").unwrap();
        let tags: Vec<_> = re.find_iter(&response.html).map(|m| m.as_str()).collect();
        prop_assert_eq!(tags.len(), expected.len(), "{}", response.html);
        for (tag, rtl) in tags.into_iter().zip(expected) {
            let css = if justify {
                "justify"
            } else if rtl {
                "right"
            } else {
                "left"
            };
            prop_assert_eq!(tag.contains("direction: rtl"), rtl, "{}", tag);
            prop_assert!(tag.contains(&format!("text-align: {css}")), "{}", tag);
        }
    }
}
