//! Local inset declarations, stock module styles and fallback rendering.
use super::*;

proptest! {
    #![proptest_config(crate::common::property_cases(32))]

    // DL130 and the later restriction on local-layout HTMLTag.
    #[test]
    fn local_style_names_and_html_class_preserve_unicode_across_prefix_checks(
        before in 0..20usize,
        letter in prop::sample::select(vec!["æ", "字", "λ", "🚀", "ü"]),
        after in "[a-z]{1,10}",
        shape in prop::sample::select(vec![
            ("slanted", "font-style:oblique"),
            ("italic", "font-style:italic"),
            ("smallcaps", "font-variant:small-caps"),
        ]),
        tag in prop::sample::select(vec!["mark", "em", "div", "strong", "kbd", "samp", "cite"]),
    ) {
        let name = format!("{}{}{}", "Z".repeat(before), letter, after);
        let header = format!(
            "\\begin_local_layout\nFormat 111\nInsetLayout Flex:{name}\nLyxType charstyle\nHTMLTag {tag}\nHTMLClass \"special-{letter}\"\nFont\n Color orange\n Shape {}\n Series bold\nEndFont\nEnd\n\\end_local_layout\n",
            shape.0
        );
        let (doc, r) = render(
            &header,
            &layout("Standard", &plain_inset(&format!("Flex {name}"), "Text<&>")),
        );
        let html = r.html.as_str();
        prop_assert!(
            html.contains(&format!("<{tag} class=\"special-{letter}\"")),
            "{}",
            html
        );
        for wanted in [
            "Text&lt;&amp;&gt;",
            shape.1,
            "color:orange",
            "font-weight:bold",
        ] {
            prop_assert!(html.contains(wanted), "{} in {}", wanted, html);
        }
        prop_assert!(!html.contains("unknown-inset"));
        for t in &r.tokens {
            prop_assert_eq!(query(&doc, &t.bundle.selector).unwrap().len(), 1);
        }
    }

    #[test]
    fn unsupported_local_tags_retain_escaped_text_in_an_ordinary_wrapper(
        suffix in "[a-z]{1,9}",
        name in prop::sample::select(vec![
            "style", "link", "object", "svg", "template", "iframe", "form", "input", "script",
            "img", "meta", "audio", "video",
        ]),
        upper in any::<bool>(),
        text in "[a-z]{1,12}",
    ) {
        let tag = if upper {
            name.to_ascii_uppercase()
        } else {
            name.to_owned()
        };
        let header = format!(
            "\\begin_local_layout\nInsetLayout Flex:Probe{suffix}\nLyxType charstyle\nHTMLTag {tag}\nHTMLClass \"from-layout\"\nEnd\n\\end_local_layout\n"
        );
        let body = plain_inset(&format!("Flex Probe{suffix}"), &format!("<{text}>&"));
        let (_, r) = render(&header, &layout("Standard", &body));
        prop_assert!(
            !r.html.to_ascii_lowercase().contains(&format!("<{name}")),
            "{}",
            r.html
        );
        prop_assert!(!r.html.contains("from-layout"));
        prop_assert!(
            r.html.contains(&format!("class=\"flex probe{suffix}\"")),
            "{}",
            r.html
        );
        prop_assert!(
            r.html.contains(&format!("&lt;{text}&gt;&amp;")),
            "{}",
            r.html
        );
    }

    // 34e73d5, 1e32919, 40139bb and cd339df. Mix module styles in a
    // paragraph so a longer name cannot silently take a shorter one's wrapper.
    #[test]
    fn module_styles_keep_their_own_wrapper_and_their_own_text(
        choices in prop::sample::subsequence(
            vec![
                ("Noun", "class=\"noun\""),
                ("Code", "class=\"flex_code\""),
                ("Emph", "class=\"flex_emph\""),
                ("Strong", "class=\"flex_strong\""),
                ("Sidenote", "class=\"sidenote marginal\""),
                ("Marginnote", "class=\"marginnote marginal\""),
                ("SmallCaps", "font-variant: small-caps"),
                ("AllCaps", "text-transform: uppercase"),
                ("Structure", "class=\"structure\" style=\"color: #0000aa\""),
                ("Structure Tree", "class=\"structure-tree\""),
                ("Alert", "class=\"alert\" style=\"color: #cc0000\""),
                ("Color Box", "class=\"color-box\""),
                ("Alternative", "class=\"flex alternative overlay\""),
                ("LilyPond", "class=\"lilypond\""),
                ("Bold", "class=\"flex bold\""),
                ("Braillebox", "class=\"flex braillebox\""),
                ("Country", "data-field=\"Country\""),
                ("Department", "data-field=\"Department\""),
                ("Column", "class=\"flex column\""),
                ("ChessBoard", "class=\"chessboard\""),
                (
                    "GroupGlossedWords",
                    "class=\"flex gloss groupglossedwords\"",
                ),
                ("CheckBox", "class=\"pdf-form checkbox\""),
                ("Chunk", "class=\"chunk\""),
                ("Highlight", "class=\"flex highlight\""),
                ("Only", "class=\"only\""),
            ],
            2..12,
        ),
        open in any::<bool>(),
    ) {
        let mut body = String::new();
        for (i, (name, _)) in choices.iter().enumerate() {
            let marker = format!("Piece{i}End");
            let item = plain_inset(&format!("Flex {name}"), &marker);
            body.push_str(&item);
        }
        if open {
            body = body.replace("status collapsed", "status open");
        }
        let (_, r) = render("", &layout("Standard", &body));
        let mut rest = r.html.as_str();
        for (i, (_, wrapper)) in choices.iter().enumerate() {
            let marker = format!("Piece{i}End");
            prop_assert_eq!(r.html.matches(&marker).count(), 1, "{}", r.html);
            let (before, after) = rest.split_once(&marker).unwrap();
            prop_assert!(
                before.contains(wrapper),
                "missing {} in {}",
                wrapper,
                before
            );
            if before.contains("module-source") {
                let start = before
                    .split_once("module-source")
                    .unwrap()
                    .1
                    .split('>')
                    .next()
                    .unwrap();
                prop_assert_eq!(start.ends_with(" open"), open);
            }
            rest = after;
        }
        prop_assert!(!r.html.contains("unknown-inset"));
    }

    #[test]
    fn builtin_style_classes_cannot_break_quoted_attributes(
        style in prop::sample::select(vec![
            "Code",
            "Emph",
            "Strong",
            "Minipage",
            "Multiple",
            "Rotatebox",
        ]),
        suffix in "[a-z]{1,10}",
        symbol in prop::sample::select(vec![
            ("\"", "&quot;"),
            ("&", "&amp;"),
            ("<", "&lt;"),
            (">", "&gt;"),
        ]),
    ) {
        let name = format!("Flex {style} {suffix}{}end", symbol.0);
        let (_, r) = render("", &layout("Standard", &plain_inset(&name, "Sample")));
        let wanted = format!(
            "class=\"flex_{}_{suffix}{}end\"",
            style.to_lowercase(),
            symbol.1
        );
        prop_assert!(r.html.contains(&wanted), "{} in {}", wanted, r.html);
        prop_assert_eq!(r.html.matches("Sample").count(), 1);
    }

    #[test]
    fn unrecognized_element_names_in_comparison_markup_do_not_drop_content(
        name in "[字éα🚀]{1,5}",
        word in "[A-Za-z]{2,12}",
    ) {
        let markup = format!("<{name}>{word}</{name}>");
        let native = normalize_reader_html(&markup, None);
        let expected = normalize_reader_html(&format!("<span>{word}</span>"), None);
        prop_assert!(
            semantic_equal(&native, &expected),
            "{}",
            format_sem(&native, 0)
        );
    }
}
