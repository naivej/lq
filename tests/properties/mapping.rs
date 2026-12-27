//! Check the link from the innermost rendered element all the way back
//! through the public selector engine. Repeated owners defeat global ranks.
use super::*;

fn mapped_layout(doc: &lq::Document, render: &lq::LivePreviewResponse, text: &str) -> String {
    let id = closest_data_ref(&render.html, text);
    let token = render.tokens.iter().find(|t| t.id == id).unwrap();
    let selector = &token.bundle.selector;
    let nodes = query(doc, selector).unwrap();
    assert_eq!(nodes.len(), 1, "{selector} for {text}");
    let block = doc.node(nodes[0]);
    assert!(
        matches!(&block.kind,NodeKind::Block{tag,..} if tag=="layout"),
        "{selector} for {text}"
    );
    assert!(
        block
            .children
            .iter()
            .any(|&id| { matches!(&doc.node(id).kind,NodeKind::Text{text:s} if s.contains(text)) }),
        "{selector} selects the wrong text for {text}"
    );
    selector.to_owned()
}

proptest! {
    #![proptest_config(crate::common::property_cases(24))]

    // DL140, 141, 143. A heading owns its title, never later definitions
    // or an entire series of code paragraphs.
    #[test]
    fn code_and_definition_lines_do_not_inherit_the_section_token(
        blocks in prop::collection::vec((0..5usize, 1..5usize), 1..8),
    ) {
        let mut body = String::new();
        let mut expected = Vec::new();
        for (i, (kind, count)) in blocks.into_iter().enumerate() {
            let name = [
                "LyX-Code",
                "Verbatim",
                "Verbatim*",
                "Description",
                "Labeling",
            ][kind];
            let title = format!("Heading{i}End");
            body.push_str(&layout("Section", &title));
            expected.push(("Section", title));
            for j in 0..count {
                let phrase = format!("Value{i}x{j}End");
                body.push_str(&layout(name, &format!("Term {phrase}")));
                expected.push((name, phrase));
            }
        }
        let (doc, render) = render("", &body);
        for (name, phrase) in expected {
            let selector = mapped_layout(&doc, &render, &phrase);
            prop_assert!(
                selector.starts_with(&format!("layout[{name}]")),
                "{}",
                selector
            );
            if name == "Section" {
                let start = render.html.find(&phrase).unwrap();
                let before = &render.html[..start];
                let heading = &before[before.rfind("<h").unwrap()..];
                prop_assert!(heading.contains("data-ref="), "{}", heading);
            }
        }
    }

    // DL135, DL144 F1-F3. Repeated inners have the same role, often inside
    // another paragraph with the same role. Check the innermost text itself.
    #[test]
    fn nested_disclosure_flex_and_listing_words_select_only_their_original_layout(
        groups in prop::collection::vec((0..7usize, 1..4usize), 1..8),
    ) {
        let mut body = String::new();
        let mut expected = Vec::new();
        for (i, (index, n)) in groups.into_iter().enumerate() {
            let kind = [
                "Foot",
                "Note Note",
                "Box Frameless",
                "Flex Code",
                "listings",
                "Marginal",
                "Note Comment",
            ][index];
            let mut wrappers = String::new();
            for j in 0..n {
                let phrase = format!("Nested{i}x{j}End");
                let mut inner = layout("Plain Layout", &phrase);
                if kind == "listings" {
                    let extra = format!("Next{i}x{j}End");
                    inner.push_str(&layout("Plain Layout", &extra));
                    expected.push((kind, extra));
                }
                wrappers.push_str(&inset(kind, &format!("status collapsed\n\n{inner}")));
                expected.push((kind, phrase));
            }
            let name = if i == 0 && kind == "Foot" {
                "Author"
            } else {
                "Standard"
            };
            body.push_str(&layout(name, &format!("Host{i}\n{wrappers}tail")));
        }
        let (doc, render) = render("", &body);
        for (kind, text) in expected {
            let sel = mapped_layout(&doc, &render, &text);
            prop_assert!(sel.contains(&format!("inset[{kind}]")), "{}", sel);
            prop_assert!(sel.contains("layout[Plain Layout]"), "{}", sel);
            if kind == "Flex Code" {
                prop_assert!(sel.starts_with("layout[Standard]"), "{}", sel);
            }
        }
    }

    // DL139. The disclosure title maps to the object. Each caption line
    // needs the outer float, wrap or listing, then the caption and its layout.
    #[test]
    fn caption_selectors_include_the_nearest_float_wrap_or_listing(
        owners in prop::collection::vec(0..4usize, 1..8),
        lines in 1..4usize,
    ) {
        let mut body = String::new();
        let mut expected = Vec::new();
        for (i, kind) in owners.into_iter().enumerate() {
            let owner = ["Float figure", "Float table", "Wrap figure", "listings"][kind];
            let mut captions = String::new();
            for j in 0..lines {
                let text = format!("Caption{i}x{j}End");
                captions.push_str(&layout("Plain Layout", &text));
                expected.push((owner, text));
            }
            let cap = inset("Caption Standard", &captions);
            let inner = layout("Plain Layout", cap.trim_end()) + &layout("Plain Layout", "body");
            let outer = inset(owner, &format!("status collapsed\n\n{inner}"));
            body.push_str(&layout("Standard", outer.trim_end()));
        }
        let (doc, render) = render("", &body);
        for (owner, phrase) in expected {
            let sel = mapped_layout(&doc, &render, &phrase);
            prop_assert!(sel.starts_with(&format!("inset[{owner}]")), "{}", sel);
            prop_assert!(is_caption_layout_selector(&sel), "{}", sel);
        }
    }

    // DL144 F5, DL038/039. Argument numbers repeat under each symbol.
    #[test]
    fn nomenclature_arguments_keep_the_symbol_and_description_together(
        count in 1..8usize,
        sort in any::<bool>(),
        extra in any::<bool>(),
    ) {
        let mut body = String::new();
        let mut expected = Vec::new();
        for i in 0..count {
            let mut data = format!("Symbol{i}\n");
            for (kind, text) in [
                ("1", format!("Order{i}End")),
                ("post:1", format!("Explanation{i}End")),
            ] {
                if !sort && kind == "1" {
                    continue;
                }
                data.push_str(&plain_inset(&format!("Argument {kind}"), &text));
                expected.push((kind, text));
            }
            let mut inners = plain_inset("Nomenclature", data.trim_end());
            if extra {
                inners.push_str(&plain_inset("Index idx", "term"));
            }
            body.push_str(&layout("Standard", inners.trim_end()));
        }
        let (doc, render) = render("", &body);
        prop_assert_eq!(render.html.matches(">Nom</").count(), count);
        for (kind, text) in expected {
            let sel = mapped_layout(&doc, &render, &text);
            prop_assert!(sel.starts_with("inset[Nomenclature]"), "{}", sel);
            prop_assert!(sel.contains(&format!("inset[Argument {kind}]")), "{}", sel);
        }
    }

    // DL138/142, 040/046. The counter steps at every longtable, including
    // the uncaptioned ones. Caption text must remain distinct from cell text.
    #[test]
    fn longtables_step_once_and_map_each_caption_and_cell_to_its_own_grid(
        captions in prop::collection::vec(any::<bool>(), 0..6),
        align in prop::sample::select(vec!["left", "center", "right"]),
        rows in 1..4usize,
        override_col in any::<bool>(),
    ) {
        let mut body = String::new();
        let mut words = Vec::new();
        let mut titles = Vec::new();
        for (i, caption) in captions.into_iter().chain([true]).enumerate() {
            let mut grid = format!(
                "<lyxtabular version=\"3\" rows=\"{}\" columns=\"1\">\n\
                 <features islongtable=\"true\" longtabularalignment=\"center\">\n\
                 <column alignment=\"{align}\" valignment=\"top\">\n",
                rows + usize::from(caption)
            );
            if caption {
                let title = format!("TableTitle{i}End");
                let cap = plain_inset("Caption Standard", &title);
                let inner = inset("Text", &layout("Plain Layout", cap.trim_end()));
                grid.push_str(&format!(
                    "<row endfirsthead=\"true\" caption=\"true\">\n<cell alignment=\"center\">\n\
                     {inner}</cell>\n</row>\n"
                ));
                titles.push((i + 1, title));
            }
            for j in 0..rows {
                let word = format!("Cell{i}row{j}End");
                let inner = inset("Text", &layout("Plain Layout", &word));
                let attrs = if override_col {
                    " alignment=\"right\""
                } else {
                    ""
                };
                grid.push_str(&format!("<row>\n<cell{attrs}>\n{inner}</cell>\n</row>\n"));
                words.push((i + 1, word));
            }
            grid.push_str("</lyxtabular>\n");
            body.push_str(&layout("Standard", inset("Tabular", &grid).trim_end()));
        }
        let (doc, render) = render("", &body);
        prop_assert_eq!(
            render.navigate.tables.len(),
            titles.len(),
            "{}",
            render.html
        );
        for ((n, title), nav) in titles.into_iter().zip(&render.navigate.tables) {
            prop_assert_eq!(&nav.number, &n.to_string());
            prop_assert!(nav.text.contains(&title));
            let sel = mapped_layout(&doc, &render, &title);
            prop_assert!(
                sel.starts_with(&format!("inset[Tabular]:nth-match({n}) inset[Caption")),
                "{}",
                sel
            );
            let position = render.html.find(&title).unwrap();
            let prefix = render.html[..position]
                .rfind(&format!("Table {n}:"))
                .unwrap();
            prop_assert!(!render.html[prefix..position].contains("<div"));
        }
        for (n, word) in words {
            let sel = mapped_layout(&doc, &render, &word);
            prop_assert!(is_table_cell_layout_selector(&sel), "{}", sel);
            prop_assert!(
                sel.starts_with(&format!("inset[Tabular]:nth-match({n})")),
                "{}",
                sel
            );
            let td = td_with_text(&render.html, &word);
            let expected = if override_col { "right" } else { align };
            prop_assert!(td.contains(&format!("text-align: {expected}")), "{}", td);
            prop_assert!(td.contains("vertical-align: top"), "{}", td);
        }
    }

    // DL137/144 F4. Select the object, including when several objects
    // carry the same text. TeX must never become selector syntax.
    #[test]
    fn formulae_graphics_links_citations_and_refs_have_their_own_query_targets(
        owners in prop::collection::vec(any::<bool>(), 1..9),
        formula in
            prop::sample::select(vec!["$x$", "$x_{i,j}$", "\\[A=B\\]", "$f(x)=[a,b]$", "$$"]),
    ) {
        let mut body = String::new();
        for (i, &wrap) in owners.iter().enumerate() {
            let graphics = inset("Graphics", "\tfilename graph.png\n\tdisplay false\n");
            let picture = plain_inset(
                if wrap { "Wrap figure" } else { "Float figure" },
                graphics.trim_end(),
            );
            let mut line = picture;
            line.push_str(&inset(&format!("Formula {formula}"), ""));
            line.push_str(&inset(
                "CommandInset ref",
                "LatexCommand ref\nreference \"sec:missing\"\n",
            ));
            line.push_str(&inset(
                "CommandInset citation",
                "LatexCommand cite\nkey \"repeat\"\n",
            ));
            line.push_str(&inset("CommandInset href",&format!(
                "LatexCommand href\nname \"Website{i}End\"\ntarget \"https://example.invalid\"\n"
            )));
            body.push_str(&layout("Standard", line.trim_end()));
        }
        let (doc, render) = render("", &body);
        for kind in [
            "Formula",
            "Graphics",
            "CommandInset ref",
            "CommandInset href",
            "CommandInset citation",
        ] {
            let label = format!("inset[{kind}]");
            let expected = query(&doc, &label).unwrap();
            prop_assert_eq!(expected.len(), owners.len());
            let mut seen = Vec::new();
            for token in render
                .tokens
                .iter()
                .filter(|t| t.bundle.selector.contains(&label))
            {
                let sel = &token.bundle.selector;
                let targets = query(&doc, sel).unwrap();
                prop_assert_eq!(targets.len(), 1, "{}", sel);
                prop_assert_eq!(
                    render
                        .html
                        .matches(&format!("data-ref=\"{}\"", token.id))
                        .count(),
                    1
                );
                if kind == "Graphics" {
                    let parent = if owners[seen.len()] {
                        "Wrap figure"
                    } else {
                        "Float figure"
                    };
                    prop_assert!(sel.starts_with(&format!("inset[{parent}]")), "{}", sel);
                } else {
                    prop_assert_eq!(sel, &format!("{label}:nth-match({})", seen.len() + 1));
                }
                seen.push(targets[0]);
            }
            prop_assert_eq!(seen, expected, "missing or duplicated {}", kind);
        }
    }

    // DL135. Every private Note must be named explicitly. Only the branch
    // whose selected/inverted flags differ contributes selectable content.
    #[test]
    fn nested_hidden_owners_survive_query_round_trips(
        depth in 1..5usize,
        n in 1..5usize,
        selected in any::<bool>(),
    ) {
        let mut body = String::new();
        for i in 0..n {
            for inverted in [true, false] {
                let mut word = format!("Secret{i}x{inverted}End");
                for _ in 0..depth {
                    word = plain_inset("Note Note", word.trim_end());
                }
                let branch = inset(
                    "Branch draft",
                    &format!(
                        "inverted {}\nstatus open\n\n{}",
                        u8::from(inverted),
                        layout("Plain Layout", word.trim_end())
                    ),
                );
                body.push_str(&layout("Standard", branch.trim_end()));
                body.push_str(&layout("Standard", "Neighbor"));
            }
        }
        let header = format!(
            "\\branch draft\n\\selected {}\n\\end_branch\n",
            u8::from(selected)
        );
        let (doc, render) = render(&header, &body);
        for i in 0..n {
            let sel = mapped_layout(&doc, &render, &format!("Secret{i}x{}End", !selected));
            prop_assert_eq!(sel.matches("inset[Note Note]").count(), depth, "{}", sel);
            let hidden = format!("Secret{i}x{selected}End");
            prop_assert!(!render.html.contains(&hidden));
        }
    }

    #[test]
    fn repeated_insets_keep_global_ranks_separate_from_paragraph_ranks(
        groups in prop::collection::vec(
            (0..3usize, prop::collection::vec(any::<bool>(), 1..5)), 1..26,
        ),
    ) {
        let mut seen = [0; 3];
        let mut expected = Vec::new();
        let mut body = String::new();
        for (i, (k, flags)) in groups.into_iter().enumerate() {
            let kind = ["Foot", "Note Note", "Marginal"][k];
            seen[k] += 1;
            let owner = format!("inset[{kind}]:nth-match({})", seen[k]);
            let mut inner = String::new();
            for (j, &flag) in flags.iter().enumerate() {
                let name = if flag { "Plain Layout" } else { "Standard" };
                let text = format!("Host{i}Paragraph{j}End");
                inner.push_str(&layout(name, &text));
                let mut selector = format!("{owner} layout[{name}]");
                if flags.iter().filter(|&&f| f == flag).count() > 1 {
                    let nth = flags[..=j].iter().filter(|&&f| f == flag).count();
                    selector.push_str(&format!(":nth-match({nth})"));
                }
                expected.push((text, selector));
            }
            body.push_str(&layout("Standard", &inset(kind, &inner)));
        }
        let (doc, result) = render("", &body);
        for (text, selector) in expected {
            prop_assert_eq!(mapped_layout(&doc, &result, &text), selector);
        }
    }
}
