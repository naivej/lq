//! LyX 2.5's plain text table of contents uses the work area's
//! Paragraph::forOutliner for the full heading and the Short Title.
use super::navigation::{label, links, reference};
use super::*;

fn branch(inverted: bool, text: &str) -> String {
    inset(
        "Branch Edition",
        &format!(
            "inverted {}\nstatus collapsed\n\n{}",
            u8::from(inverted),
            layout("Plain Layout", text)
        ),
    )
}

const SECTION: &str = "Style Section\n LabelType Counter\n LabelCounter section\n TocLevel 1\n Argument 1\n  LabelString \"Short Title\"\n  IsTocCaption 1\n EndArgument\nEnd\n";

proptest! {
    #![proptest_config(crate::common::property_cases(32))]

    #[test]
    fn names_and_outline_use_the_same_public_revision(
        selected in any::<bool>(),
        short in any::<bool>(),
        hidden in prop::sample::select(vec![
            "Note Note",
            "Note Comment",
            "Note Greyedout",
            "Foot",
            "Phantom Phantom",
        ]),
        prefix in "[a-zé字]{2,11}",
        suffix in "[A-Zβ]{2,11}",
        left in any::<bool>(),
    ) {
        let header = format!(
            "\\author 1 \"Editor\"\n\\branch Edition\n\\selected {}\n\\end_branch\n\\begin_local_layout\n{SECTION}\\end_local_layout\n",
            u8::from(selected)
        );
        let private = plain_inset(hidden, "Private");
        let removed = format!(
            "\\change_deleted 1 10000\nOld\n{}\\change_unchanged\n",
            branch(!selected, "OldBranch")
        );
        let public = branch(
            !selected,
            &format!("\\change_inserted 1 10001\n{suffix}\n\\change_unchanged"),
        );
        let inactive = branch(selected, "OtherEdition");
        let part = if left {
            format!("{private}{public}{removed}{inactive}")
        } else {
            format!("{inactive}{removed}{public}{private}")
        };
        let title = format!("{prefix}\n{part}");
        let title = if short {
            plain_inset("Argument 1", &title) + "Full\n"
        } else {
            title
        };
        let body = layout("Section", &(title + &label("sec:public")))
            + &layout("Standard", &reference("nameref", "sec:public", ""));
        let (_, r) = render(&header, &body);
        let expected = format!("{prefix}{suffix}");
        prop_assert_eq!(&r.outline[0].text, &expected);
        prop_assert_eq!(links(&r.html).next().unwrap().1, expected);
    }

    // LyX exports “…\File a+b [alpha, beta] Website” even though
    // only a subset of those characters comes from ordinary text nodes.
    #[test]
    fn formatted_title_atoms_use_plain_display_text(
        name in prop::option::of("[a-zé]{3,10}"),
        german in any::<bool>(),
        term in "[A-Zβ字]{3,12}",
        keys in prop::collection::vec("[a-z]{3,8}", 1..5),
        n in 1..100u32,
    ) {
        let (style, open, close) = if german {
            ("german", "„", "“")
        } else {
            ("english", "“", "”")
        };
        let file = "example.org";
        let title = inset("Quotes xld", "")
            + &term
            + "\n"
            + &inset("Quotes xrd", "")
            + "\\SpecialChar ldots\n\\backslash\nFile \n"
            + &inset(&format!("Formula $a+{n}$"), "")
            + " \n"
            + &inset(
                "CommandInset citation",
                &format!("LatexCommand cite\nkey \"{}\"\n", keys.join(",")),
            )
            + " \n"
            + &inset(
                "CommandInset href",
                &format!(
                    "LatexCommand href\nname \"{}\"\ntarget \"{file}\"\n",
                    name.as_deref().unwrap_or("")
                ),
            );
        let (_, r) = render(
            &format!("\\quotes_style {style}\n"),
            &layout("Section", &title),
        );
        let expected = format!(
            "{open}{term}{close}…\\File a+{n} [{}] {}",
            keys.join(", "),
            name.as_deref().unwrap_or(file)
        );
        prop_assert_eq!(&r.outline[0].text, &expected);
    }

    #[test]
    fn inherited_in_toc_controls_nested_flex_text(
        base in any::<bool>(),
        override_value in prop::option::of(any::<bool>()),
        token in "[a-zé字]{3,11}",
    ) {
        let flag = override_value
            .map(|v| format!(" InToc {}\n", u8::from(v)))
            .unwrap_or_default();
        let header = format!(
            "\\begin_local_layout\nInsetLayout Flex:Base\n InToc {base}\nEnd\nInsetLayout Flex:Child\n CopyStyle Flex:Base\n{flag}End\n\\end_local_layout\n"
        );
        let flex = plain_inset(
            "Flex Child",
            &(token.clone() + "\n" + &plain_inset("Foot", "Aside")),
        );
        let title = "Heading\n".to_owned()
            + &flex
            + &inset(
                "script superscript",
                &layout(
                    "Plain Layout",
                    "Top\n\\change_deleted 1 10000\nOld\n\\change_unchanged",
                ),
            );
        let (_, r) = render(&header, &layout("Section", &title));
        let shown = if override_value.unwrap_or(base) {
            token.as_str()
        } else {
            ""
        };
        prop_assert_eq!(&r.outline[0].text, &format!("Heading{shown}Top"));
    }

    #[test]
    fn unnumbered_heading_anchors_use_only_public_words_and_single_separators(
        words in prop::collection::vec("[A-Za-z]{1,9}", 2..10),
        glue in "[ ._/#?@-]{1,6}",
        note in prop::sample::select(vec!["Foot", "Note Note", "Note Comment"]),
        text in "[A-Za-z]{4,23}",
    ) {
        let sep = format!("\n{}{glue}\n", plain_inset(note, &text));
        let heading = words.join(&sep);
        let (_, r) = render("", &layout("Subsection*", &heading));
        let expected = words.join("-").to_ascii_lowercase();
        let slug = format!("sec-{}", &expected[..expected.len().min(40)]);
        prop_assert_eq!(&r.outline[0].id, &slug);
        prop_assert!(r.html.contains(&format!("id=\"{slug}\"")), "{}", r.html);
    }
}
