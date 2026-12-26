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
}

fn roman_number(n: usize) -> String {
    let tens = ["", "X", "XX", "XXX", "XL", "L", "LX"];
    let units = ["", "I", "II", "III", "IV", "V", "VI", "VII", "VIII", "IX"];
    format!("{}{}", tens[n / 10], units[n % 10])
}
