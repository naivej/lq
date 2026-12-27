use super::*;

fn caption(text: &str) -> String {
    inset("Caption Standard", &layout("Plain Layout", text))
}

fn figure(kind: &str, contents: &str) -> String {
    inset(kind, &format!("status open\n\n{contents}"))
}

fn article(body: &str) -> lq::LivePreviewResponse {
    render("\\author 1 \"Alice\"\n\\author 2 \"Bob\"\n", body).1
}

proptest! {
    #![proptest_config(crate::common::property_cases(24))]

    // DL133. A deleted caption still shows the next counter value for
    // review. Only the live item can own its navigation destination.
    #[test]
    fn deleted_floats_do_not_claim_the_next_live_anchor(
        kind in prop::sample::select(vec![
            "Float figure",
            "Wrap figure",
            "Float table",
            "Wrap table",
            "Float algorithm",
        ]),
        states in prop::collection::vec(0usize..3, 1..12),
        paragraphs in 1..5usize,
    ) {
        let mut body = String::new();
        let mut expected = Vec::new();
        let (label, group) = if kind.ends_with("table") {
            ("Table", "tables")
        } else if kind.ends_with("algorithm") {
            ("Algorithm", "algorithms")
        } else {
            ("Figure", "figures")
        };
        let mut counters = Vec::new();
        for (i, state) in states.into_iter().chain([2, 0]).enumerate() {
            let title = format!("Item{i}.");
            let mut inner = layout("Plain Layout", &caption(&title));
            for n in 0..paragraphs {
                inner.push_str(&layout("Plain Layout", &format!("Body{i}.{n}.")));
            }
            let item = figure(kind, &inner);
            let text = match state {
                1 => format!("\\change_inserted 1 90\n{item}\\change_unchanged\n"),
                2 => format!("\\change_deleted 2 91\n{item}\\change_unchanged\n"),
                _ => item,
            };
            body.push_str(&layout("Standard", &text));
            counters.push(expected.len() + 1);
            if state != 2 {
                expected.push(title);
            }
        }
        let response = article(&body);
        let html = &response.html;
        let rows = match group {
            "tables" => &response.navigate.tables,
            "figures" => &response.navigate.figures,
            _ => &response.navigate.algorithms,
        };
        prop_assert_eq!(rows.len(), expected.len());
        prop_assert_eq!(
            html.matches("class=\"float-body\"").count(),
            paragraphs * counters.len()
        );
        let mut seen = HashSet::new();
        for (n, (title, row)) in expected.iter().zip(rows).enumerate() {
            prop_assert_eq!(title, &row.text);
            prop_assert_eq!(&row.number, &(n + 1).to_string());
            prop_assert!(seen.insert(&row.id));
            let marker = format!("id=\"{}\"", row.id);
            prop_assert_eq!(html.matches(&marker).count(), 1, "{}", marker);
            let frame = html
                .split_once(&marker)
                .unwrap()
                .1
                .split_once("</figure>")
                .unwrap()
                .0;
            prop_assert!(frame.contains(title), "{}", frame);
        }
        for (i, n) in counters.iter().enumerate() {
            let before = html.split_once(&format!(">Item{i}.")).unwrap().0;
            let prefix = before.rsplit_once("<figcaption").unwrap().1;
            prop_assert!(
                prefix.contains(&format!(">{label} {n}: </span>")),
                "{}",
                prefix
            );
        }
    }

    // DL152. LyX 2.5 LaTeX emits both subfloats before a trailing
    // \caption{Outer}. Earlier child captions cannot consume that prefix.
    #[test]
    fn subfloat_labels_and_parent_number_are_independent_of_caption_position(
        count in 1..9usize,
        caption_at in 0..10usize,
        table in any::<bool>(),
        listing_at in prop::option::of(0..10usize),
    ) {
        let (kind, label) = if table {
            ("Float table", "Table")
        } else {
            ("Float figure", "Figure")
        };
        let mut contents = String::new();
        for n in 0..=count {
            if n == caption_at % (count + 1) {
                contents.push_str(&layout("Plain Layout", &caption("Parent.")));
            }
            if listing_at.map(|at| at % (count + 1)) == Some(n) {
                let listed = figure(
                    "listings",
                    &(layout("Plain Layout", &caption("Sample code."))
                        + &layout("Plain Layout", "x=1")),
                );
                contents.push_str(&layout("Plain Layout", &listed));
            }
            if n != count {
                let sub = figure(
                    kind,
                    &layout("Plain Layout", &caption(&format!("Part{n}."))),
                );
                contents.push_str(&layout("Plain Layout", &sub));
            }
        }
        let parent = layout("Standard", &figure(kind, &contents));
        let next = layout(
            "Standard",
            &figure(kind, &layout("Plain Layout", &caption("After."))),
        );
        let response = article(&(parent + &next));
        let rows = if table {
            &response.navigate.tables
        } else {
            &response.navigate.figures
        };
        prop_assert_eq!(rows.len(), 2);
        prop_assert_eq!(&rows[0].text, "Parent.");
        prop_assert_eq!(&rows[1].text, "After.");
        prop_assert_eq!(
            response.navigate.listings.len(),
            usize::from(listing_at.is_some())
        );
        let children = rows[0].children.as_ref().unwrap();
        prop_assert_eq!(children.len(), count);
        for (n, child) in children.iter().enumerate() {
            let letter = (b'a' + n as u8) as char;
            prop_assert_eq!(&child.number, &letter.to_string());
            prop_assert_eq!(&child.text, &format!("Part{n}."));
            let marker = format!("id=\"{}\"", child.id);
            prop_assert_eq!(response.html.matches(&marker).count(), 1);
            let frame = response
                .html
                .split_once(&marker)
                .unwrap()
                .1
                .split_once("</figure>")
                .unwrap()
                .0;
            prop_assert!(
                frame.contains(&format!(">Sub{} {letter}: ", label.to_ascii_lowercase())),
                "{}",
                frame
            );
        }
        for n in [1, 2] {
            let prefix = format!("<span class=\"float-caption-prefix\">{label} {n}: </span>");
            prop_assert_eq!(response.html.matches(&prefix).count(), 1, "{}", prefix);
        }
    }

    // LyX 2.5 preserves Before\caption{Outer}After\label{fig:outer}
    // when all four are siblings in one saved paragraph.
    #[test]
    fn mixed_caption_paragraphs_preserve_sibling_prose_labels_and_changes(
        kind in prop::sample::select(vec![
            "Float figure",
            "Wrap figure",
            "Float table",
            "Float algorithm",
        ]),
        first in any::<bool>(),
        tracked in any::<bool>(),
        name in "[a-z]{1,8}",
    ) {
        let anchor = inset(
            "CommandInset label",
            &format!("LatexCommand label\nname \"fig:{name}\"\n"),
        );
        let mut text = if tracked {
            "\\change_inserted 2 321\nBefore\n\\change_unchanged\n".to_string()
        } else {
            "Before\n".to_string()
        };
        if first {
            text.push_str(&anchor);
        }
        text.push_str(&caption("Outer"));
        text.push_str("After\n");
        if !first {
            text.push_str(&anchor);
        }
        let body = layout("Standard", &figure(kind, &layout("Plain Layout", &text)));
        let (doc, r) = render("\\author 2 \"Bob\"\n", &body);
        let html = &r.html;
        prop_assert_eq!(html.matches("Before").count(), 1);
        prop_assert_eq!(html.matches("After").count(), 1);
        prop_assert_eq!(html.matches("Outer").count(), 1);
        let pos = html.find("Outer").unwrap();
        prop_assert!(html[..pos].contains("Before"));
        prop_assert!(html[pos..].contains("After"));
        let label = format!("id=\"fig_{name}\"");
        prop_assert_eq!(html.matches(&label).count(), 1);
        prop_assert_eq!(html.find(&label).unwrap() < pos, first);
        prop_assert_eq!(r.changes.len(), usize::from(tracked));
        for word in ["Outer", "After"] {
            let id = closest_data_ref(html, word);
            let selector = &r
                .tokens
                .iter()
                .find(|t| t.id == id)
                .unwrap()
                .bundle
                .selector;
            prop_assert_eq!(query(&doc, selector).unwrap().len(), 1);
            prop_assert_eq!(
                selector.contains("Caption"),
                word == "Outer",
                "{}",
                selector
            );
        }
    }

    // LyX 2.5 XHTML gives two side-by-side boxes their own numbers,
    // destinations and separate lines in the List of Tables.
    #[test]
    fn captions_inside_containers_keep_their_body_and_independent_numbers(
        table in any::<bool>(),
        containers in prop::collection::vec((any::<bool>(), any::<bool>()), 1..8),
        side_by_side in any::<bool>(),
    ) {
        let (variant, name) = if table {
            ("table", "Table")
        } else {
            ("figure", "Figure")
        };
        let mut boxes = String::new();
        for (i, (flex, above)) in containers.iter().enumerate() {
            let label = inset(
                "CommandInset label",
                &format!("LatexCommand label\nname \"panel:{i}\"\n"),
            );
            let cap = layout("Plain Layout", &caption(&format!("Caption{i}.\n{label}")));
            let values = layout("Plain Layout", &format!("Values{i}."));
            let text = if *above { cap + &values } else { values + &cap };
            let wrapped = if *flex {
                figure("Flex Minipage (Var. Width)", &text)
            } else {
                inset(
                    "Box Frameless",
                    &format!("width \"50col%\"\nstatus open\n{text}"),
                )
            };
            if side_by_side {
                boxes.push_str(&wrapped);
            } else {
                boxes.push_str(&layout("Plain Layout", &wrapped));
            }
        }
        if side_by_side {
            boxes = layout("Plain Layout", &boxes);
        }
        let owner = format!("Float {variant}");
        let mut body = layout("Standard", &inset(&format!("FloatList {variant}"), ""));
        body.push_str(&layout("Standard", &figure(&owner, &boxes)));
        body.push_str(&layout(
            "Standard",
            &figure(&owner, &layout("Plain Layout", &caption("Next."))),
        ));
        for i in 0..containers.len() {
            body.push_str(&layout(
                "Standard",
                &inset(
                    "CommandInset ref",
                    &format!("LatexCommand ref\nreference \"panel:{i}\"\n"),
                ),
            ));
        }
        let r = article(&body);
        let rows = if table {
            &r.navigate.tables
        } else {
            &r.navigate.figures
        };
        let mut ids = HashSet::new();
        for (i, row) in rows.iter().enumerate() {
            let expected = if i == containers.len() {
                "Next.".to_string()
            } else {
                format!("Caption{i}.")
            };
            let prefix = format!(">{name} {}: </span>", i + 1);
            prop_assert_eq!(r.html.matches(&prefix).count(), 1, "{}", prefix);
            let before = r.html.split_once(&expected).unwrap().0;
            prop_assert!(
                before
                    .rsplit_once("class=\"float-caption-prefix\"")
                    .unwrap()
                    .1
                    .contains(&prefix),
                "{}",
                expected
            );
            prop_assert_eq!(&row.text, &expected);
            prop_assert_eq!(&row.number, &(i + 1).to_string());
            prop_assert!(ids.insert(&row.id));
            prop_assert_eq!(r.html.matches(&format!("id=\"{}\"", row.id)).count(), 1);
            if i < containers.len() {
                prop_assert_eq!(r.html.matches(&format!("Values{i}.")).count(), 1);
                let marker = format!("href=\"#panel_{i}\">{}</a>", i + 1);
                prop_assert!(r.html.contains(&marker), "{}", marker);
            }
        }
        prop_assert_eq!(rows.len(), containers.len() + 1);
    }

    #[test]
    fn repeated_longtable_headers_share_one_table_counter_and_anchor(
        copies in 1..6usize,
        repeated in any::<bool>(),
        unnumbered in any::<bool>(),
    ) {
        let mut body = String::new();
        for i in 0..copies {
            let mut xml = format!(
                "<lyxtabular version=\"3\" rows=\"{}\" columns=\"1\">\n<features islongtable=\"true\">\n<column alignment=\"left\">\n",
                if repeated { 3 } else { 2 }
            );
            for n in 0..=usize::from(repeated) {
                let attr = if n == 0 { "endfirsthead" } else { "endhead" };
                let kind = if n == 1 && unnumbered {
                    "Caption Unnumbered"
                } else {
                    "Caption Standard"
                };
                let text = plain_inset(kind, &format!("Sheet{i}Part{n}."));
                let cell = inset("Text", &layout("Plain Layout", &text));
                xml.push_str(&format!(
                    "<row {attr}=\"true\" caption=\"true\">\n<cell>\n{cell}</cell>\n</row>\n"
                ));
            }
            let cell = inset("Text", &layout("Plain Layout", "Values"));
            xml.push_str(&format!(
                "<row>\n<cell>\n{cell}</cell>\n</row>\n</lyxtabular>\n"
            ));
            body.push_str(&layout("Standard", &inset("Tabular", &xml)));
        }
        let r = article(&body);
        prop_assert_eq!(r.navigate.tables.len(), copies);
        prop_assert_eq!(
            r.html.matches("class=\"float-caption-Unnumbered\"").count(),
            if repeated && unnumbered { copies } else { 0 }
        );
        for (i, row) in r.navigate.tables.iter().enumerate() {
            let n = i + 1;
            prop_assert_eq!(row.number.as_str(), n.to_string());
            prop_assert_eq!(
                r.html.matches(&format!(">Table {n}: </span>")).count(),
                1 + usize::from(repeated && !unnumbered)
            );
            prop_assert_eq!(r.html.matches(&format!("id=\"{}\"", row.id)).count(), 1);
        }
    }

    // d7fc91c and f674794. LyX 2.5.1 uses the same caption label in the
    // work area and text export. KOMA-Script Book counts a wrapped figure
    // and a regular figure in the same series, with a separate one for tables.
    #[test]
    fn wrapped_and_regular_captions_share_chapter_numbers_and_keep_layout_labels(
        chapters in 1..5usize,
        items in prop::collection::vec((any::<bool>(), any::<bool>(), 0..3usize), 0..7),
        above in prop::sample::select(vec!["above", "top & <before>"]),
    ) {
        let work = WorkDir::new();
        fs::write(work.path().join("scrbook.layout"), format!(
            "Style Chapter\n LabelType Counter\n LabelCounter chapter\n TocLevel 0\n HTMLTag h1\nEnd\n\
             InsetLayout Caption:Standard\n LabelString standard\nEnd\n\
             InsetLayout Caption:Above\n LabelString \"{above}\"\nEnd\n\
             InsetLayout Caption:Below\n LabelString below\nEnd\n",
        )).unwrap();
        let mut body = String::new();
        let mut expected = Vec::new();
        for chapter in 1..=chapters {
            body.push_str(&layout("Chapter", &format!("Part {chapter}")));
            let mut numbers = [0; 2];
            for (table, wrap, style) in items.iter().copied().chain([
                (false, true, 1),
                (true, false, 2),
                (false, false, 0),
                (true, true, 0),
            ]) {
                let owner = if wrap { "Wrap" } else { "Float" };
                let variant = if table { "table" } else { "figure" };
                let style_name = ["Standard", "Above", "Below"][style];
                let title = format!("Sample{}.", expected.len());
                let caption = inset(
                    &format!("Caption {style_name}"),
                    &layout("Plain Layout", &title),
                );
                let content = figure(
                    &format!("{owner} {variant}"),
                    &layout("Plain Layout", &caption),
                );
                body.push_str(&layout("Standard", &content));
                numbers[usize::from(table)] += 1;
                let number = format!("{chapter}.{}", numbers[usize::from(table)]);
                expected.push((table, style_name, title, number));
            }
        }
        let source = mini_lyx("\\textclass scrbook\n", &body);
        let doc = parse(&source, false).unwrap();
        let response = build_live_response(
            &work.path().join("book.lyx"),
            &doc,
            &source,
            None,
            Some(work.path()),
            None,
        )
        .unwrap()
        .response;
        let mut figures = response.navigate.figures.iter();
        let mut tables = response.navigate.tables.iter();
        let mut rest = response.html.as_str();
        for (table, style, title, number) in expected {
            let (row, label) = if table {
                (tables.next().unwrap(), "Table")
            } else {
                (figures.next().unwrap(), "Figure")
            };
            prop_assert_eq!(&row.number, &number);
            prop_assert_eq!(&row.text, &title);
            let (before, after) = rest.split_once(&title).unwrap();
            let caption = before.rsplit_once("<figcaption").unwrap().1;
            let suffix = match style {
                "Above" => format!(
                    " ({})",
                    above
                        .replace('&', "&amp;")
                        .replace('<', "&lt;")
                        .replace('>', "&gt;")
                ),
                "Below" => " (below)".to_owned(),
                _ => String::new(),
            };
            prop_assert!(
                caption.contains(&format!("class=\"float-caption-{style}\"")),
                "{}",
                caption
            );
            prop_assert!(
                caption.contains(&format!(">{label} {number}{suffix}: </span>")),
                "{}",
                caption
            );
            rest = after;
        }
        prop_assert!(figures.next().is_none() && tables.next().is_none());
    }

    // LyX 2.5.1's text export of Modules/Multilingual_Captions.lyx lists
    // “Figure 1 (bilingual): German Title”. The three argument fields are
    // editable in the caption without becoming part of the outliner text.
    #[test]
    fn bilingual_caption_arguments_remain_separate_from_the_figure_list(
        short in any::<bool>(),
        second_short in any::<bool>(),
        titles in prop::collection::vec(("[a-zé]{3,12}", "[A-ZÄ字]{3,12}"), 1..6),
    ) {
        let header = "\\begin_local_layout\nInsetLayout Caption:Bicaption\n LabelString bilingual\n\
             Argument 1\n LabelString \"Main Language Short Title\"\n EndArgument\n\
             Argument 2\n LabelString \"Main Language Text\"\n Mandatory 1\n EndArgument\n\
             Argument 3\n LabelString \"Second Language Short Title\"\n EndArgument\n\
             End\n\\end_local_layout\n";
        let mut body = String::new();
        for (main, second) in &titles {
            let mut contents = String::new();
            if short {
                contents.push_str(&plain_inset("Argument 1", &format!("Short {main}")));
            }
            contents.push_str(&plain_inset("Argument 2", &format!("Main {main}")));
            if second_short {
                contents.push_str(&plain_inset("Argument 3", &format!("Kurz {second}")));
            }
            contents.push_str(second);
            let cap = inset("Caption Bicaption", &layout("Plain Layout", &contents));
            let float = figure("Float figure", &layout("Plain Layout", &cap));
            body.push_str(&layout("Standard", &float));
        }
        let (_, r) = render(header, &body);
        prop_assert_eq!(r.navigate.figures.len(), titles.len());
        for ((main, second), row) in titles.iter().zip(&r.navigate.figures) {
            prop_assert_eq!(&row.text, second);
            prop_assert!(r.html.contains(&format!(">Main {main}<")), "{}", r.html);
            prop_assert_eq!(r.html.contains(&format!(">Short {main}<")), short);
            prop_assert_eq!(r.html.contains(&format!(">Kurz {second}<")), second_short);
        }
    }
}
