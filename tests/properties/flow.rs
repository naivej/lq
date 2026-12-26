use super::*;

proptest! {
    #![proptest_config(crate::common::property_cases(24))]

    // 85dcf88, 6d84c59, DL143. Group by consecutive layout and depth.
    // A code line still maps to the individual saved layout.
    #[test]
    fn grouped_layouts_keep_their_wrappers_line_breaks_and_paragraph_owners(
        runs in prop::collection::vec((0..9usize, 1..5usize), 1..10),
    ) {
        let wrappers = [
            (
                "Verbatim",
                "<pre class=\"verbatim\">",
                "</pre>",
                "span",
                "span",
            ),
            (
                "Verbatim*",
                "<pre class=\"verbatim\">",
                "</pre>",
                "span",
                "span",
            ),
            (
                "LyX-Code",
                "<pre class=\"lyx_code\">",
                "</pre>",
                "span",
                "span",
            ),
            (
                "Quote",
                "<blockquote class=\"quote\">",
                "</blockquote>",
                "div",
                "div",
            ),
            (
                "Quotation",
                "<blockquote class=\"quotation\">",
                "</blockquote>",
                "div",
                "div",
            ),
            (
                "Verse",
                "<blockquote class=\"verse\">",
                "</blockquote>",
                "p",
                "p",
            ),
            (
                "Abstract",
                "<div class=\"abstract\"><span class=\"abstract_label\">Abstract</span>",
                "</div>",
                "div class=\"abstract_item\"",
                "div",
            ),
            (
                "Bibliography",
                "<div class=\"bibliography\"><h2 class=\"bibliography\">References</h2>",
                "</div>",
                "div class=\"bibitem\"",
                "div",
            ),
            (
                "Standard",
                "",
                "",
                "div class=\"standard\" style=\"text-align: justify\"",
                "div",
            ),
        ];
        let mut source = String::new();
        let mut expected = String::new();
        let mut owners = Vec::new();
        let mut previous = None;
        let mut close = "";
        for (index, count) in runs {
            let (name, start, end, item, tag) = wrappers[index];
            let continuation = previous == Some(index);
            if !continuation {
                expected.push_str(close);
                expected.push_str(start);
            }
            for i in 0..count {
                let marker = format!("row{}éꝏ", owners.len());
                source.push_str(&layout(name, &marker));
                if tag == "span" && (continuation || i != 0) {
                    expected.push('\n');
                }
                expected.push_str(&format!("<{item}>{marker}</{tag}>"));
                owners.push((name, marker));
            }
            close = end;
            previous = Some(index);
        }
        expected.push_str(close);
        let (doc, response) = render("", &source);
        let contents = response
            .html
            .split_once('>')
            .unwrap()
            .1
            .strip_suffix("</article>")
            .unwrap();
        let attrs = regex::Regex::new(r#" id="[^"]+" data-ref="[^"]+""#).unwrap();
        prop_assert_eq!(attrs.replace_all(contents, ""), expected);
        prop_assert_eq!(response.tokens.len(), owners.len());
        for (token, (name, marker)) in response.tokens.iter().zip(owners) {
            let selected = query(&doc, &token.bundle.selector).unwrap();
            prop_assert_eq!(selected.len(), 1);
            prop_assert!(
                token.bundle.selector.contains(&format!("layout[{name}]")),
                "{}",
                token.bundle.selector
            );
            prop_assert_eq!(lq::extract_all_text(&doc, selected[0], 100, false), marker);
        }
    }

    #[test]
    fn front_matter_and_headings_keep_their_text_but_omit_page_headers_and_footers(
        author_count in 1..6usize,
        omit in prop::sample::select(vec![
            "Left Header",
            "Center Header",
            "Right Header",
            "Left Footer",
            "Center Footer",
            "Right Footer",
        ]),
        sections in prop::collection::vec(0..5usize, 1..24),
    ) {
        let mut source = layout("Title", "TitleText");
        source.push_str(&layout("Author", "A&B").repeat(author_count));
        source.push_str(&layout("Subtitle", "SubtitleText"));
        source.push_str(&layout("Date", "DateText"));
        source.push_str(&layout("Initial", "FirstParagraph"));
        for (i, &depth) in sections.iter().enumerate() {
            source.push_str(&layout(omit, "PrivateHeader"));
            let title = [
                "Chapter",
                "Section",
                "Subsection",
                "Subsubsection",
                "Paragraph",
            ][depth];
            source.push_str(&layout(title, &format!("Head{i}x")));
        }
        let (_, response) = render("", &source);
        let html = response.html.as_str();
        prop_assert!(html.starts_with("<article "));
        prop_assert!(html.contains("<h1 class=\"title\"") && html.contains(">TitleText</h1>"));
        prop_assert_eq!(html.matches("<div class=\"author\"").count(), author_count);
        prop_assert_eq!(html.matches(">A&amp;B</div>").count(), author_count);
        prop_assert!(html.contains("class=\"subtitle\"") && html.contains("class=\"date\""));
        prop_assert!(html.contains("class=\"initial\">FirstParagraph</div>"));
        prop_assert!(!html.contains("PrivateHeader"));
        prop_assert_eq!(html.matches("<section>").count(), sections.len());
        prop_assert_eq!(html.matches("</section>").count(), sections.len());
        prop_assert_eq!(response.tokens.len(), sections.len() + author_count + 4);
        for (i, level) in sections.iter().enumerate() {
            let tag = level + 1;
            prop_assert!(html.contains(&format!("Head{i}x</h{tag}>")), "{}", html);
        }
    }

    // The User Guide's horizontal-fill example has \noindent in Quote.
    #[test]
    fn consecutive_quote_and_verse_paragraphs_keep_independent_styles(
        kind in prop::sample::select(vec!["Quote", "Quotation", "Verse"]),
        rows in prop::collection::vec(
            (
                any::<bool>(),
                prop::sample::select(vec!["left", "right", "center"]),
                1..20usize,
            ),
            1..10,
        ),
    ) {
        let mut body = String::new();
        for (i, &(noindent, align, amount)) in rows.iter().enumerate() {
            body.push_str(&layout(
                kind,
                &format!(
                    "\\align {align}\n{}\\leftindent {amount}em\nQuoted{i}x",
                    if noindent { "\\noindent\n" } else { "" }
                ),
            ));
        }
        let (_, response) = render("", &body);
        prop_assert_eq!(response.html.matches("<blockquote ").count(), 1);
        for (i, &(noindent, align, amount)) in rows.iter().enumerate() {
            let at = response.html.find(&format!(">Quoted{i}x")).unwrap();
            let tag = response.html[..at].rsplit_once('<').unwrap().1;
            prop_assert!(tag.contains(&format!("text-align: {align}")), "{}", tag);
            prop_assert_eq!(tag.contains("text-indent: 0"), noindent || align != "left");
            prop_assert!(
                tag.contains(&format!("padding-left: {amount}em")),
                "{}",
                tag
            );
        }
    }
}
