use super::*;

fn grid(
    features: &str,
    columns: &[&str],
    rows: &[&str],
    cells: impl Fn(usize, usize) -> (String, String),
) -> String {
    let mut xml = format!(
        "<lyxtabular version=\"3\" rows=\"{}\" columns=\"{}\">\n<features {features}>\n",
        rows.len(),
        columns.len()
    );
    for col in columns {
        xml.push_str(&format!("<column {col}>\n"));
    }
    for (r, row) in rows.iter().enumerate() {
        xml.push_str(&format!("<row {row}>\n"));
        for c in 0..columns.len() {
            let (props, content) = cells(r, c);
            xml.push_str(&format!(
                "<cell {props}>\n{}</cell>\n",
                inset("Text", &content)
            ));
        }
        xml.push_str("</row>\n");
    }
    xml.push_str("</lyxtabular>\n");
    layout("Standard", &inset("Tabular", &xml))
}

fn cell(r: usize, c: usize) -> String {
    layout("Plain Layout", &format!("r{r}c{c}"))
}

proptest! {
    #![proptest_config(crate::common::property_cases(28))]

    // DL047. Default tables have a double header rule. An isolated
    // overlap is a single grid line. Booktabs hides vertical rules.
    #[test]
    fn double_rules_require_complete_rows_but_vertical_edges_are_local(
        cols in 1..18usize,
        rows in 2..8usize,
        partial in prop::option::of((0..17usize, 0..7usize, any::<bool>())),
        formal in any::<bool>(),
    ) {
        let missing = partial.map(|(c, r, top)| (c % cols, r % (rows - 1), top));
        let body = grid(
            if formal { "booktabs=\"true\"" } else { "" },
            &vec![""; cols],
            &vec![""; rows],
            |r, c| {
                let top = r == 0 || missing != Some((c, r - 1, true));
                let bottom = missing != Some((c, r, false));
                (
                    format!(
                        "leftline=\"true\" rightline=\"true\" topline=\"{top}\" bottomline=\"{bottom}\""
                    ),
                    cell(r, c),
                )
            },
        );
        let (_, response) = render("", &body);
        let html = &response.html;
        prop_assert_eq!(html.matches("<tr>").count(), rows);
        prop_assert_eq!(html.matches("</tr>").count(), rows);
        prop_assert_eq!(html.matches("<td ").count(), rows * cols);
        for r in 0..rows {
            for c in 0..cols {
                let td = td_with_text(html, &format!("r{r}c{c}"));
                let full =
                    |line: usize| missing.is_none_or(|(_, incomplete, _)| incomplete != line);
                prop_assert_eq!(
                    td.contains("border-top: 3px double"),
                    r > 0 && full(r - 1),
                    "{}",
                    td
                );
                prop_assert_eq!(
                    td.contains("border-bottom: 3px double"),
                    r + 1 < rows && full(r),
                    "{}",
                    td
                );
                prop_assert_eq!(
                    td.contains("border-left: 3px double"),
                    c > 0 && !formal,
                    "{}",
                    td
                );
                prop_assert_eq!(
                    td.contains("border-right: 3px double"),
                    c + 1 < cols && !formal,
                    "{}",
                    td
                );
                prop_assert_eq!(td.contains("border-top: 2px solid"), r == 0 && formal);
                prop_assert_eq!(
                    td.contains("border-bottom: 2px solid"),
                    r + 1 == rows && formal
                );
            }
        }
    }

    // Both LyX 2.5.0 exports have one row per physical row. Its XHTML
    // exporter repeats a later cell for a leading multirow, so use the
    // saved grid and LaTeX export for the words beside the continuation.
    #[test]
    fn row_spans_leave_a_real_row_for_the_remaining_cells(
        rows in 2..10usize,
        cols in 1..7usize,
        first in any::<bool>(),
        all in any::<bool>(),
        skip in 0usize..8,
    ) {
        let start = skip % (rows - 1);
        let merged = |c| all || if first { c == 0 } else { c == cols - 1 };
        let body = grid("", &vec![""; cols], &vec![""; rows], |r, c| {
            if !merged(c) || r < start {
                return (String::new(), cell(r, c));
            }
            if r == start {
                ("multirow=\"3\"".into(), cell(r, c))
            } else {
                ("multirow=\"4\"".into(), layout("Plain Layout", ""))
            }
        });
        let (_, response) = render("", &body);
        let html = &response.html;
        let parts: Vec<_> = html.split("<tr>").skip(1).collect();
        prop_assert_eq!(parts.len(), rows, "{}", html);
        for (r, part) in parts.iter().enumerate() {
            prop_assert_eq!(part.matches("</tr>").count(), 1);
            for c in 0..cols {
                let hidden = merged(c) && r > start;
                prop_assert_eq!(part.contains(&format!(">r{r}c{c}<")), !hidden, "{}", part);
                if !hidden {
                    let td = td_with_text(part, &format!("r{r}c{c}"));
                    prop_assert_eq!(
                        td.contains(&format!("rowspan=\"{}\"", rows - start)),
                        r == start && merged(c)
                    );
                }
            }
        }
    }

    #[test]
    fn multicolumn_continuations_do_not_duplicate_the_next_vertical_border(
        span in 2usize..9,
        prefix in 0usize..4,
        repeats in 1usize..5,
    ) {
        let cols = prefix + span + 1;
        let body = grid("", &vec![""; cols], &vec![""; repeats], |r, c| {
            let props = if c == prefix {
                "multicolumn=\"1\""
            } else if c > prefix && c < cols - 1 {
                "multicolumn=\"2\""
            } else {
                ""
            };
            (
                format!("{props} leftline=\"true\" rightline=\"true\""),
                cell(r, c),
            )
        });
        let (_, response) = render("", &body);
        let html = &response.html;
        prop_assert_eq!(
            html.matches(&format!("colspan=\"{span}\"")).count(),
            repeats
        );
        prop_assert_eq!(html.matches("<td ").count(), repeats * (prefix + 2));
        for r in 0..repeats {
            let td = td_with_text(html, &format!("r{r}c{}", cols - 1));
            prop_assert!(!td.contains("border-left: 3px double"), "{}", td);
            prop_assert!(td.contains("border-left: 1px solid"));
        }
    }

    #[test]
    fn decimal_widths_are_column_local_and_missing_points_center(
        amounts in prop::collection::vec((1..9usize, 1..5usize, 1..9usize, 1..5usize), 1..10),
        first in prop::sample::select(vec![".", ","]),
    ) {
        let other = if first == "." { "," } else { "." };
        let columns = [
            format!("alignment=\"decimal\" decimal_point=\"{first}\""),
            format!("alignment=\"decimal\" decimal_point=\"{other}\""),
        ];
        let body = grid(
            "",
            &[&columns[0], &columns[1]],
            &vec![""; amounts.len() + 1],
            |r, c| {
                if r == amounts.len() {
                    return (String::new(), cell(r, c));
                }
                let (l1, r1, l2, r2) = amounts[r];
                let (left, right, sep) = if c == 0 {
                    (l1, r1, first)
                } else {
                    (l2, r2, other)
                };
                let value = format!("{}{sep}{}", "1".repeat(left), "9".repeat(right));
                (String::new(), layout("Plain Layout", &value))
            },
        );
        let (_, response) = render("", &body);
        let mut cells = response.html.split("<td ").skip(1);
        for _ in &amounts {
            for c in 0..2 {
                let left = amounts
                    .iter()
                    .map(|a| if c == 0 { a.0 } else { a.2 })
                    .max()
                    .unwrap();
                let right = amounts
                    .iter()
                    .map(|a| if c == 0 { a.1 } else { a.3 })
                    .max()
                    .unwrap()
                    + 1;
                let td = cells.next().unwrap().split_once("</td>").unwrap().0;
                prop_assert!(
                    td.contains(&format!("decimal-int\" style=\"min-width: {left}ch")),
                    "{}",
                    td
                );
                prop_assert!(
                    td.contains(&format!("decimal-frac\" style=\"min-width: {right}ch")),
                    "{}",
                    td
                );
            }
        }
        for c in 0..2 {
            let td = td_with_text(&response.html, &format!("r{}c{c}", amounts.len()));
            prop_assert!(td.contains("text-align: center"));
            prop_assert!(!td.contains("decimal-int"));
        }
    }

    #[test]
    fn color_priority_spacing_width_and_multiple_layouts_are_cell_local(
        rows in prop::collection::vec((any::<bool>(), any::<bool>(), any::<bool>()), 2..10),
        valign in prop::sample::select(vec!["top", "middle", "bottom"]),
        width in 1usize..50,
        long in prop::sample::select(vec![None, Some("left"), Some("right"), Some("center")]),
    ) {
        let mut features = format!(
            "tabularvalignment=\"{valign}\" startAltRowColors=\"2\" oddRowsColor=\"blue\" evenRowsColor=\"green\""
        );
        if let Some(position) = long {
            features.push_str(&format!(
                " islongtable=\"true\" longtabularalignment=\"{position}\""
            ));
        }
        let column = format!("width=\"{width}col%\" color=\"red\"");
        let lines: Vec<_> = rows
            .iter()
            .map(|&(paint, _, _)| {
                if paint {
                    "color=\"lime\" topspace=\"default\" bottomspace=\"2pt\""
                } else {
                    ""
                }
            })
            .collect();
        let body = grid(&features, &[&column, "width=\"0pt\""], &lines, |r, c| {
            let (_, paint, extra) = rows[r];
            let mut content = cell(r, c);
            if extra {
                content.push_str(&layout("Plain Layout", "Second"));
            }
            (
                if paint {
                    "color=\"cyan\" width=\"7em\"".into()
                } else {
                    String::new()
                },
                content,
            )
        });
        let (_, response) = render("", &body);
        let html = &response.html;
        if let Some(position) = long {
            let class = if position == "center" {
                "longtable".to_owned()
            } else {
                format!("longtable longtable-{position}")
            };
            prop_assert!(
                html.contains(&format!("<table class=\"{class}\"")),
                "{}",
                html
            );
            prop_assert!(!html.contains("lyx-tabular-"));
        } else {
            prop_assert!(html.contains(&format!("lyx-tabular-{valign}")), "{}", html);
            prop_assert_eq!(html.contains("lyx-tabular-strut"), valign == "top");
        }
        prop_assert!(
            html.contains(&format!(
                "<colgroup><col style=\"width: {width}%\"><col></colgroup>"
            )),
            "{}",
            html
        );
        for (r, &(row, paint, extra)) in rows.iter().enumerate() {
            for c in 0..2 {
                let td = td_with_text(html, &format!("r{r}c{c}"));
                let expected = if paint {
                    Some("cyan")
                } else if row {
                    Some("lime")
                } else if c == 0 {
                    Some("red")
                } else if r == 0 {
                    None
                } else if r % 2 == 0 {
                    Some("blue")
                } else {
                    Some("green")
                };
                prop_assert_eq!(td.contains("background-color"), expected.is_some());
                if let Some(color) = expected {
                    prop_assert!(td.contains(&format!("background-color: {color}")), "{}", td);
                }
                prop_assert_eq!(td.contains("padding-top: 10px"), row);
                prop_assert_eq!(td.contains("padding-bottom: 2pt"), row);
                prop_assert_eq!(td.contains("display:block"), extra);
                prop_assert_eq!(td.contains("max-width: 7em"), paint);
                prop_assert_eq!(
                    td.contains(&format!("max-width: {width}%")),
                    !paint && c == 0
                );
                prop_assert_eq!(td.contains("overflow-wrap: anywhere"), paint || c == 0);
            }
        }
    }

    #[test]
    fn meeting_trimmed_rules_share_one_edge_even_on_opposite_rows(
        boundary in 1usize..5,
        opposite in any::<bool>(),
        gap in any::<bool>(),
    ) {
        let body = grid(
            "booktabs=\"true\" borderColor=\"lime\"",
            &vec![""; boundary + 2],
            &["", ""],
            |r, c| {
                let edge = if c == boundary - 1 && r == 0 {
                    "bottomline=\"true\" bottomlinertrim=\"true\""
                } else if c == boundary + usize::from(gap) && r == usize::from(opposite) {
                    if opposite {
                        "topline=\"true\" toplineltrim=\"true\""
                    } else {
                        "bottomline=\"true\" bottomlineltrim=\"true\""
                    }
                } else {
                    ""
                };
                (edge.into(), cell(r, c))
            },
        );
        let (_, response) = render("", &body);
        prop_assert_eq!(response.html.matches("1px solid lime").count(), 2);
        prop_assert_eq!(
            response.html.matches("lyx-trim-r").count(),
            usize::from(gap)
        );
        prop_assert_eq!(
            response.html.matches("lyx-trim-l").count(),
            usize::from(gap)
        );
    }

    #[test]
    fn incomplete_width_declarations_do_not_invent_missing_columns(
        extra in 1usize..300,
        width in 1usize..10,
    ) {
        let body = grid("", &vec!["width=\"1em\""; width], &[""], |r, c| {
            (String::new(), cell(r, c))
        });
        let incomplete = body.replace(
            &format!("columns=\"{width}\""),
            &format!("columns=\"{}\"", width + extra),
        );
        let (_, normal) = render("", &body);
        let (_, recovered) = render("", &incomplete);
        prop_assert_eq!(&recovered.html, &normal.html);
        prop_assert_eq!(recovered.tokens.len(), normal.tokens.len());
    }

    #[test]
    fn nested_grid_text_does_not_shift_outer_cell_ownership(
        rows in 1usize..5,
        cols in 2usize..6,
        position in 0usize..20,
    ) {
        let nested = grid("booktabs=\"true\"", &["", ""], &[""], |_, c| {
            (String::new(), layout("Plain Layout", &format!("inner{c}")))
        });
        let outer = grid("", &vec![""; cols], &vec![""; rows], |r, c| {
            let inner = if r * cols + c == position % (rows * cols) {
                nested.as_str()
            } else {
                ""
            };
            (String::new(), cell(r, c) + inner)
        });
        let (doc, response) = render("", &outer);
        prop_assert_eq!(response.html.matches("<table").count(), 2);
        prop_assert_eq!(response.html.matches("<td ").count(), rows * cols + 2);
        for r in 0..rows {
            for c in 0..cols {
                let marker = format!("r{r}c{c}");
                let id = closest_data_ref(&response.html, &marker);
                let token = response.tokens.iter().find(|t| t.id == id).unwrap();
                let owners = query(&doc, &token.bundle.selector).unwrap();
                prop_assert_eq!(owners.len(), 1);
                prop_assert_eq!(lq::extract_all_text(&doc, owners[0], 100, false), marker);
            }
        }
    }

    #[test]
    fn wrapping_table_attributes_preserves_style_and_row_boundaries(
        width in 2usize..8,
        line_breaks in prop::array::uniform4(any::<bool>()),
        long in any::<bool>(),
    ) {
        let table = grid(
            &format!("booktabs=\"false\" islongtable=\"{long}\""),
            &vec!["valignment=\"middle\" alignment=\"right\""; width],
            &["", ""],
            |r, c| ("topline=\"true\" rightline=\"true\"".into(), cell(r, c)),
        );
        let mut wrapped = table.clone();
        for (wrap, key) in
            line_breaks
                .into_iter()
                .zip(["columns", "islongtable", "alignment", "rightline"])
        {
            if wrap {
                wrapped = wrapped.replace(&format!(" {key}="), &format!("\n {key}="));
            }
        }
        let (_, compact) = render("", &table);
        let (_, multiple) = render("", &wrapped);
        prop_assert_eq!(multiple.html, compact.html);
        prop_assert_eq!(multiple.tokens.len(), compact.tokens.len());
    }

    // Changing a neighboring cell's paragraphs or number format cannot
    // move an owner, trim class or decimal split into the next cell.
    #[test]
    fn empty_and_stacked_cells_do_not_inherit_the_previous_contents(
        values in prop::collection::vec((0usize..4, any::<bool>(), 0usize..10), 2..35),
    ) {
        let body = grid(
            "",
            &["alignment=\"decimal\""],
            &vec![""; values.len()],
            |r, _| {
                let (kind, painted, digit) = values[r];
                let mut content = match kind {
                    0 => String::new(),
                    1 => layout("Plain Layout", &format!("{digit}.9")),
                    _ => cell(r, 0),
                };
                if kind == 3 {
                    content.push_str(&layout("Plain Layout", "Extra <&>"));
                }
                let attrs = if painted {
                    "color=\"cyan\" topline=\"true\" toplineltrim=\"true\""
                } else {
                    ""
                };
                (attrs.into(), content)
            },
        );
        let (_, response) = render("", &body);
        let mut cells = response.html.split("<td ").skip(1);
        for (r, (kind, painted, digit)) in values.into_iter().enumerate() {
            let td = cells.next().unwrap().split_once("</td>").unwrap().0;
            prop_assert_eq!(td.contains("background-color: cyan"), painted);
            prop_assert_eq!(td.contains("lyx-trim-top lyx-trim-l"), painted);
            prop_assert_eq!(td.contains("text-align: center"), kind != 1);
            prop_assert_eq!(td.contains("decimal-int"), kind == 1);
            prop_assert_eq!(td.matches("display:block").count(), if kind == 3 { 2 } else { 0 });
            prop_assert_eq!(td.contains("Extra &lt;&amp;&gt;"), kind == 3);
            match kind {
                0 => prop_assert!(!td.contains("<span")),
                1 => {
                    prop_assert!(td.contains(&format!("1ch\">{digit}</span>")), "{}", td);
                    prop_assert!(td.contains("2ch\">.9</span>"));
                }
                _ => prop_assert!(td.contains(&format!(">r{r}c0</span>")), "{}", td),
            }
        }
        prop_assert!(cells.next().is_none());
    }
}
