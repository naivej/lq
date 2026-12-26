//! Environment labels and references in the Work Area and in the reading pane.
use super::navigation::{label, links, reference};
use super::*;

const LOCAL: &str = r#"\begin_local_layout
Format 111
Counter claim
 Within section
 LabelString "\thesection.\arabic{claim}"
End
Style Section
 LatexType Command
 HTMLTag h2
 TocLevel 1
 LabelType Static
 LabelCounter section
 LabelString "\thesection"
End
Style Claim
 LatexType Environment
 LatexName claim
 LabelType Static
 LabelCounter claim
 LabelString "Claim \theclaim."
End
Style Corollary
 CopyStyle Claim
 LatexName conclusion
 LabelString "Corollary \theclaim."
End
Style Named
 CopyStyle Claim
 LatexType Command
 LatexName named
 LabelString "Named \theclaim."
End
\end_local_layout
"#;

fn painted_labels(html: &str) -> Vec<&str> {
    html.split("class=\"layout-label\">")
        .skip(1)
        .map(|part| part.split_once("</span>").unwrap().0)
        .collect()
}

proptest! {
    #![proptest_config(crate::common::property_cases(32))]

    // 997c0ff, 85dcf88. LyX 2.5.1 Buffer::setLabel and XHTML both
    // number a run of two Claims once and two Named commands twice.
    #[test]
    fn theorem_labels_share_the_document_counter_and_reset_at_the_declared_parent(
        sections in prop::collection::vec(prop::collection::vec(0..4usize, 2..13), 1..6),
        by_section in any::<bool>(),
        roman in any::<bool>(),
    ) {
        let mut header = LOCAL.to_owned();
        if !by_section {
            header = header
                .replace(" Within section\n", "")
                .replace("\\thesection.", "");
        }
        if roman {
            header = header.replace("\\arabic{claim}", "\\Roman{claim}");
        }
        let mut body = String::new();
        let mut labels = Vec::new();
        let mut count = 0;
        for (i, runs) in sections.into_iter().enumerate() {
            if by_section {
                count = 0;
            }
            let prefix = if by_section {
                format!("{}.", i + 1)
            } else {
                String::new()
            };
            body.push_str(&layout("Section", &format!("Topic{i}")));
            let mut last = None;
            for (n, kind) in runs.into_iter().enumerate() {
                let style = ["Claim", "Corollary", "Named", "Standard"][kind];
                body.push_str(&layout(style, &format!("Statement{i}X{n}")));
                if kind != 3 && (kind == 2 || last != Some(kind)) {
                    count += 1;
                    let suffix = if roman {
                        roman_number(count)
                    } else {
                        count.to_string()
                    };
                    labels.push(format!("{style} {prefix}{suffix}."));
                }
                last = Some(kind);
            }
        }
        let (_, r) = render(&header, &body);
        prop_assert_eq!(painted_labels(&r.html), labels, "{}", r.html);
    }

    // LyX XHTML references to the first two paragraphs both show 1.1.
    // Name references use the labelled paragraph, including continuations.
    #[test]
    fn theorem_references_follow_the_labelled_paragraph_and_restore_the_heading(
        sections in prop::collection::vec(
            prop::collection::vec((any::<bool>(), 1..5usize), 1..7),
            1..4,
        ),
        name in any::<bool>(),
        forward in any::<bool>(),
    ) {
        let mut body = String::new();
        let mut refs = String::new();
        let mut expected = Vec::new();
        let command = if name { "nameref" } else { "ref" };
        for (i, groups) in sections.into_iter().enumerate() {
            let section = i + 1;
            let title = format!("Heading{section}");
            body.push_str(&layout("Section", &title));
            for (j, (corollary, n)) in groups.into_iter().enumerate() {
                let style = if corollary { "Corollary" } else { "Claim" };
                let number = format!("{section}.{}", j + 1);
                for k in 0..n {
                    let key = format!("term:{}a{j}b{k}", i);
                    let text = format!("Statement{i}a{j}b{k}");
                    body.push_str(&layout(style, &format!("{text}\n{}", label(&key))));
                    refs.push_str(&reference(command, &key, ""));
                    expected.push(if name { text } else { number.clone() });
                }
                let key = format!("after:{i}a{j}");
                body.push_str(&layout(
                    "Standard",
                    &format!("Closing words\n{}", label(&key)),
                ));
                refs.push_str(&reference(command, &key, ""));
                expected.push(if name {
                    title.clone()
                } else {
                    section.to_string()
                });
            }
        }
        let refs = layout("Standard", &refs);
        let source = if forward { refs + &body } else { body + &refs };
        let (_, r) = render(LOCAL, &source);
        let values: Vec<_> = links(&r.html).map(|(_, shown, _)| shown).collect();
        prop_assert_eq!(values, expected, "{}", r.html);
    }

    // The Work Area and LyX XHTML both keep the punctuation of an
    // Enumerate label. A later ordinary paragraph refers to its section.
    #[test]
    fn consecutive_enumerations_own_their_item_labels_but_not_the_next_paragraph(
        runs in prop::collection::vec(prop::collection::vec(0..4usize, 1..8), 1..6),
        heading in 1..7usize,
        forward in any::<bool>(),
    ) {
        let header = r"\begin_local_layout
Format 111
Style Section
 LatexType Command
 HTMLTag h2
 TocLevel 1
 LabelCounter section
End
Style Enumerate
 LatexType Item_Environment
 LabelType Enumerate
 LabelCounter enum
End
\end_local_layout
";
        let mut source = layout("Section", "Heading").repeat(heading);
        let mut refs = String::new();
        let mut expected = Vec::new();
        let mut dest = |number: String| {
            let key = format!("item:{}", expected.len());
            expected.push(number);
            refs.push_str(&reference("ref", &key, ""));
            format!("Item\n{}", label(&key))
        };
        for items in runs {
            for (i, n) in items.into_iter().enumerate() {
                source.push_str(&layout("Enumerate", &dest(format!("{}.", i + 1))));
                if n != 0 {
                    source.push_str("\\begin_deeper\n");
                    for j in 0..n {
                        let value = format!("({})", (b'a' + j as u8) as char);
                        source.push_str(&layout("Enumerate", &dest(value)));
                    }
                    source.push_str("\\end_deeper\n");
                }
            }
            source.push_str(&layout("Standard", &dest(heading.to_string())));
        }
        let refs = layout("Standard", &refs);
        let body = if forward {
            refs + &source
        } else {
            source + &refs
        };
        let (_, r) = render(header, &body);
        let values: Vec<_> = links(&r.html).map(|(_, text, _)| text).collect();
        prop_assert_eq!(values, expected, "{}", r.html);
    }

    // Paragraph labels and references have independent templates. In
    // the LyX 2.5.1 work area a "Claim 1-I." can be referenced as 1.1.
    #[test]
    fn paragraph_templates_use_each_named_counter_with_its_own_format(
        groups in prop::collection::vec(1..15usize, 1..7),
        lower in any::<bool>(),
        style in prop::sample::select(vec!["Named", "Claim", "Corollary"]),
    ) {
        let name = if lower { "roman" } else { "Roman" };
        let header = LOCAL.replace("\\theclaim.", &format!("\\thesection-\\{name}{{claim}}."));
        let mut body = String::new();
        let mut labels = Vec::new();
        let mut expected = Vec::new();
        let mut refs = String::new();
        for (i, n) in groups.into_iter().enumerate() {
            let section = i + 1;
            body.push_str(&layout("Section", "Topic"));
            for j in 1..=n {
                let key = format!("stmt:{section}a{j}");
                body.push_str(&layout(style, &format!("Result\n{}", label(&key))));
                body.push_str(&layout("Standard", "Comment"));
                refs.push_str(&reference("ref", &key, ""));
                let mut roman = roman_number(j);
                if lower {
                    roman.make_ascii_lowercase();
                }
                labels.push(format!("{style} {section}-{roman}."));
                expected.push(format!("{section}.{j}"));
            }
        }
        body.push_str(&layout("Standard", &refs));
        let (_, r) = render(&header, &body);
        let actual: Vec<_> = links(&r.html).map(|(_, shown, _)| shown).collect();
        prop_assert_eq!(actual, expected);
        prop_assert_eq!(painted_labels(&r.html), labels);
    }

    // LyX 2.5.1 uses the PrettyFormat for a list item's name,
    // RefFormat for a matching prefix, and plain numbers after the
    // first key of a formatted reference. These strings come from
    // exports of the counters fixture with local layout overrides.
    #[test]
    fn list_names_and_formatted_references_use_the_layout_at_the_target(
        n in 1..10usize,
        m in 1..10usize,
        caps in any::<bool>(),
        plural in any::<bool>(),
        custom in any::<bool>(),
        forward in any::<bool>(),
        key in prop::sample::select(vec!["vol", "cha"]),
    ) {
        let mut header = String::from(
            r#"\crossref_package refstyle
\begin_local_layout
Format 111
Style Section
 LabelCounter section
 TocLevel 1
End
Style Enumerate
 LatexType Item_Environment
 LabelType Enumerate
 LabelCounter enum
End
"#,
        );
        if custom {
            header.push_str(
                r#"Counter enumi
 PrettyFormat "Object|Objects \Roman{enumi}"
End
Counter enumii
 PrettyFormat "Object|Objects \Roman{enumi}.\alph{enumii}"
End
Counter section
 PrettyFormat "Volume|Volumes ##"
 RefFormat cha "Book|Books ##"
End
"#,
            );
        }
        header.push_str("\\end_local_layout\n");
        let mut entries = layout("Section", "Earlier").repeat(n - 1);
        let volume = format!("{key}:test");
        entries.push_str(&layout("Section", &format!("Latest\n{}", label(&volume))));
        entries.push_str(&layout("Enumerate", "Previous").repeat(n - 1));
        entries.push_str(&layout("Enumerate", &format!("Last\n{}", label("item:t"))));
        entries.push_str("\\begin_deeper\n");
        entries.push_str(&layout("Enumerate", "Earlier").repeat(m - 1));
        entries.push_str(&layout("Enumerate", &format!("Child\n{}", label("item:s"))));
        entries.push_str("\\end_deeper\n");
        let opts = format!("caps \"{caps}\"\nplural \"{plural}\"\n");
        let refs = reference("nameref", "item:t,item:s", "")
            + &reference("formatted", "item:t,item:s", &opts)
            + &reference("formatted", &format!("{volume},item:s"), &opts)
            + &reference("nameref", &volume, "");
        let refs = layout("Standard", &refs);
        let body = if forward {
            refs + &entries
        } else {
            entries + &refs
        };
        let (_, r) = render(&header, &body);
        let text: Vec<_> = links(&r.html).map(|(_, s, _)| s).collect();
        let item = if custom { "Object" } else { "Item" };
        let unit = if !custom {
            "Section"
        } else if key == "cha" {
            "Book"
        } else {
            "Volume"
        };
        let name = |s: &str| {
            let mut word = s.to_owned();
            if plural {
                word.push('s');
            }
            if !caps {
                word.make_ascii_lowercase();
            }
            word
        };
        let ordinal = if custom {
            roman_number(n)
        } else {
            n.to_string()
        };
        let letter = (b'a' + m as u8 - 1) as char;
        let sep = if custom { "." } else { "" };
        prop_assert_eq!(
            text,
            vec![
                format!("{item} {ordinal}"),
                format!("{item} {ordinal}{sep}{letter}"),
                format!("{} {ordinal}", name(item)),
                format!("({letter})"),
                format!("{} {n}", name(unit)),
                format!("({letter})"),
                "Latest".to_string(),
            ]
        );
    }

    // InsetLabel searches earlier paragraphs of the enclosing text
    // for names. Stepping a counter in a branch does not put its
    // title into the surrounding paragraph sequence.
    #[test]
    fn branch_headings_leave_their_number_but_not_their_inner_name(
        previous in 0..5usize,
        inside in 1..6usize,
        after in 1..4usize,
    ) {
        let header = "\\branch live\n\\selected 1\n\\end_branch\n\\begin_local_layout\nFormat 111\nStyle Section\n LabelCounter section\n TocLevel 1\nEnd\n\\end_local_layout\n";
        let mut source = layout("Section", "Outer").repeat(previous);
        let inner = layout("Section", "Inner").repeat(inside);
        source.push_str(&layout(
            "Standard",
            &inset("Branch live", &format!("inverted 0\nstatus open\n{inner}")),
        ));
        source.push_str(&layout("Standard", "Later").repeat(after));
        source.push_str(&layout(
            "Standard",
            &(label("sec:outside")
                + &reference("ref", "sec:outside", "")
                + &reference("nameref", "sec:outside", "")),
        ));
        let (_, r) = render(header, &source);
        let mut items = links(&r.html);
        let number = (previous + inside).to_string();
        let name = if previous == 0 {
            format!("Section {number}")
        } else {
            "Outer".into()
        };
        prop_assert_eq!(items.next().unwrap().1, &number);
        prop_assert_eq!(items.next().unwrap().1, &name);
    }

    #[test]
    fn large_name_patterns_fall_back_to_the_unexpanded_counter(
        digits in 128..512usize,
        copies in 513..850usize,
    ) {
        let header = format!(
            "\\begin_local_layout\nFormat 111\nCounter sample\n LabelString \"{}\"\n PrettyFormat \"{}\"\nEnd\nStyle Claim\n LabelCounter sample\nEnd\n\\end_local_layout\n",
            "V".repeat(digits),
            "##".repeat(copies)
        );
        let body = layout("Claim", &label("large"))
            + &layout("Standard", &reference("formatted", "large", ""));
        let (_, r) = render(&header, &body);
        prop_assert_eq!(links(&r.html).next().unwrap().1, "V".repeat(digits));
    }
}

fn roman_number(n: usize) -> String {
    let tens = ["", "X", "XX", "XXX", "XL", "L", "LX"];
    let units = ["", "I", "II", "III", "IV", "V", "VI", "VII", "VIII", "IX"];
    format!("{}{}", tens[n / 10], units[n % 10])
}
