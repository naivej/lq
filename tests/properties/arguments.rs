//! Argument numbers and labels come from the containing LyX layout.
use super::*;

fn argument(slot: usize, text: &str) -> String {
    plain_inset(&format!("Argument {slot}"), text)
}

proptest! {
    #![proptest_config(crate::common::property_cases(32))]

    // Beamer uses 1 for Mode and 2 for Short Title. LyX 2.5 exports
    // \section<presentation>[Compact]{Complete Long Heading}.
    #[test]
    fn an_overlay_mode_never_substitutes_for_the_declared_short_title(
        slot in 2..9usize,
        short in prop::option::of("[A-Z]{3,8}"),
        mode in prop::sample::select(vec!["presentation", "article", "handout"]),
        reverse in any::<bool>(),
        reset in any::<bool>(),
        label in prop::sample::select(vec!["Mode", "Option & Value", "Mode <test>"]),
    ) {
        let inherited = if reset { 1 } else { 0 };
        let reset = if reset { "ResetArgs 1" } else { "ResetArgs 0" };
        let header = format!(
            "\\begin_local_layout\nFormat 111\n\
            Style Base\n  Argument 1\n   LabelString \"Unrelated\"\n   IsTocCaption {inherited}\n  EndArgument\nEnd\n\
            Style Section\n CopyStyle Base\n HTMLTag h2\n TocLevel 1\n {reset}\n\
              Argument 1\n  LabelString \"{label}[[Form]]|M\"\n EndArgument\n\
              Argument {slot}\n  LabelString \"Short Title|S\"\n  IsTocCaption 1\n EndArgument\nEnd\n\
            \\end_local_layout\n"
        );
        let mode_arg = argument(1, mode);
        let title_arg = short
            .as_deref()
            .map(|s| argument(slot, s))
            .unwrap_or_default();
        let mut body = if reverse {
            title_arg + &mode_arg
        } else {
            mode_arg + &title_arg
        };
        body.push_str("Complete Long Heading");
        let (_, r) = render(&header, &layout("Section", &body));
        prop_assert_eq!(r.outline.len(), 1);
        prop_assert_eq!(
            r.outline[0].text.as_str(),
            short.as_deref().unwrap_or("Complete Long Heading")
        );
        let escaped = label
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        prop_assert!(
            r.html.contains(&format!(">{escaped}</summary>")),
            "{}",
            r.html
        );
        prop_assert_eq!(
            r.html.matches(">Short Title</summary>").count(),
            usize::from(short.is_some())
        );
        prop_assert_eq!(r.html.matches(&format!(">{mode}<")).count(), 1, "{}", r.html);
        prop_assert_eq!(r.html.matches("Complete Long Heading").count(), 1);
    }

    #[test]
    fn a_lyx_layout_can_clear_an_inherited_toc_argument(
        reset in any::<bool>(),
        slot in 2..8usize,
        before in any::<bool>(),
    ) {
        let header = format!(
            "\\begin_local_layout\nStyle Base\n  Argument {slot}\n LabelString \"Outline Text\"\n IsTocCaption 1\n EndArgument\nEnd\n\
           Style Section\n CopyStyle Base\n ResetArgs {reset}\n HTMLTag h2\n TocLevel 1\nEnd\n\\end_local_layout\n"
        );
        let arg = argument(slot, "Abbreviated");
        let source = if before {
            format!("{arg}Full Title")
        } else {
            format!("Full Title\n{arg}")
        };
        let (_, r) = render(&header, &layout("Section", &source));
        prop_assert_eq!(
            r.outline[0].text.as_str(),
            if reset { "Full Title" } else { "Abbreviated" }
        );
        prop_assert_eq!(
            r.html.contains(">Outline Text</summary>"),
            !reset,
            "{}",
            r.html
        );
    }

    #[test]
    fn column_and_minipage_arguments_keep_their_values_and_own_labels(
        count in 2..8usize,
        width in 1..40usize,
        space in 1..15usize,
        vertical in prop::sample::select(vec!["t", "c", "b"]),
        preface in "[A-Z]{5,12}",
    ) {
        let minipage =
            argument(1, vertical) + &argument(2, &format!("{width}cm")) + "MinipageContents";
        let columns = argument(1, &count.to_string())
            + &argument(2, &preface)
            + &argument(3, &format!("{space}pt"))
            + "ColumnContents";
        let source = layout(
            "Standard",
            &plain_inset("Flex Minipage (Var. Width)", &minipage),
        ) + &layout("Standard", &plain_inset("Flex Multiple Columns", &columns));
        let (doc, r) = render("", &source);
        for label in [
            "Vert. Adjustment",
            "Max. Width",
            "Number of Columns",
            "Preface",
            "Space Before Page Break",
        ] {
            prop_assert_eq!(
                r.html.matches(&format!(">{label}</summary>")).count(),
                1,
                "{}",
                r.html
            );
        }
        for value in [
            format!("{width}cm"),
            format!("{space}pt"),
            preface,
            count.to_string(),
            vertical.to_string(),
        ] {
            prop_assert_eq!(
                r.html.matches(&format!(">{value}<")).count(),
                1,
                "{}",
                r.html
            );
        }
        prop_assert!(!r.html.contains("Short Title"));
        prop_assert!(
            r.html.contains(&format!("column-count: {count}")),
            "{}",
            r.html
        );
        for t in &r.tokens {
            prop_assert_eq!(
                query(&doc, &t.bundle.selector).unwrap().len(),
                1,
                "{}",
                t.bundle.selector
            );
        }
    }
}
