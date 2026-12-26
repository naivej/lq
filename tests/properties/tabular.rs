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
}
