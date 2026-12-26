//! Saved Outline positions belong to the whole file. Filtering a list
//! must not renumber hits or attach them to an unrelated visible parent.
use super::*;

fn flatten(items: &Value, parent: usize, rows: &mut Vec<(usize, usize, String)>) {
    for row in items.as_array().unwrap() {
        let nth = row["nth"].as_u64().unwrap() as usize;
        rows.push((nth, parent, row["text"].as_str().unwrap().to_owned()));
        flatten(&row["children"], nth, rows);
    }
}

fn pick_group(items: &Value, nth: usize) -> Vec<Value> {
    for item in items.as_array().unwrap() {
        if item["nth"] == nth {
            return vec![item.clone()];
        }
        if item["children"].is_array() {
            let children = pick_group(&item["children"], nth);
            if !children.is_empty() {
                let mut parent = item.clone();
                parent["children"] = json!(children);
                return vec![parent];
            }
        }
    }
    Vec::new()
}

proptest! {
    #![proptest_config(crate::common::property_cases(12))]

    #[test]
    fn toc_picks_keep_only_true_scoped_ancestors_of_filtered_short_titles(
        chapters in prop::collection::vec(
            (
                any::<bool>(),
                prop::collection::vec((any::<bool>(), any::<bool>()), 1..7),
            ),
            1..7,
        ),
        restrict in any::<bool>(),
        filter in any::<bool>(),
        depth in 0..=1usize,
        pick in prop::option::of(1..30usize),
        source_lines in any::<bool>(),
    ) {
        let session = MutationSession::with_config(json!({"sourceLines":source_lines}));
        let mut ordinal = 0;
        let mut expected = Vec::new();
        let mut body = String::new();
        let matches = |n, found| pick.is_none_or(|p| p == n) && (!filter || found);
        for (i, (found, sections)) in chapters.into_iter().enumerate() {
            ordinal += 1;
            let chapter = ordinal;
            let in_scope = !restrict || i == 0;
            let topic = if found { "Needle" } else { "Other" };
            let name = format!("{topic} chapter {i}");
            body.push_str(&layout("Chapter", &format!("{name}\n")));
            let mut children = Vec::new();
            for (found, short) in sections {
                ordinal += 1;
                let topic = if found { "Needle" } else { "Other" };
                let title = format!("{topic} section {ordinal}");
                let mut content = if short {
                    let alt = inset("Argument 1", &layout("Plain Layout", &format!("{title}\n")));
                    format!("{alt}Alternate Needle\n")
                } else {
                    format!("{title}\n")
                };
                content.push_str(&label(&format!("sec:{ordinal}")));
                body.push_str(&layout("Section", &content));
                if depth != 0 && matches(ordinal, found) {
                    children.push((ordinal, 0, title));
                }
            }
            if in_scope && (matches(chapter, found) || (filter && !children.is_empty())) {
                expected.push((chapter, 0, name));
                for child in &mut children {
                    child.1 = chapter;
                }
            }
            expected.extend(children);
        }
        let file = session.write_lyx("titles.lyx", &body, "\\textclass book\n\\secnumdepth 2\n");
        let depth = depth.to_string();
        let mut args = vec!["--depth", &depth];
        if restrict {
            args.extend(["--scope", "layout[Chapter]:first, layout[Section]"]);
        }
        if filter {
            args.extend(["--filter", "nEeDle"]);
        }
        let choice = pick.unwrap_or_default().to_string();
        if pick.is_some() {
            args.extend(["--nth", &choice]);
        }
        let report = outline(&session, &file, &args);
        let mut actual = Vec::new();
        flatten(&report["items"], 0, &mut actual);
        prop_assert_eq!(actual, expected, "{}", report);
        for row in report["items"].as_array().unwrap() {
            prop_assert_eq!(row.get("line").is_some(), source_lines);
        }
    }

    #[test]
    fn a_single_ordinal_selects_the_matching_subtree_and_path_across_group_sizes(
        sizes in prop::collection::vec((1..6usize, any::<bool>()), 1..12),
        which in 0..4usize,
        pick in any::<usize>(),
        hidden in any::<bool>(),
        source_lines in any::<bool>(),
    ) {
        let session = MutationSession::with_config(json!({"sourceLines":source_lines}));
        let mut body = String::new();
        let mut last = 0;
        for (i, (n, private)) in sizes.into_iter().enumerate() {
            let mut content = String::new();
            match which {
                0 => {
                    last += n + usize::from(n > 1);
                    let lines = (0..n)
                        .map(|j| format!("x{i}&={j}"))
                        .collect::<Vec<_>>()
                        .join("\\\\\n");
                    content = inset(
                        "Formula",
                        &format!("\\begin{{align}}\n{lines}\n\\end{{align}}\n"),
                    );
                }
                1 => {
                    last += 1 + n * 2;
                    let mut panels = caption(&format!("Group {i}"));
                    for j in 0..n {
                        panels.push_str(&float(
                            "figure",
                            &(caption(&format!("Panel {j}"))
                                + &graphics(&format!("image-{i}-{j}.png"))),
                        ));
                    }
                    content = float("figure", &panels);
                }
                _ => {
                    last += n;
                    for j in 0..n {
                        let text = layout("Plain Layout", &format!("Text {i} {j}\n"));
                        content.push_str(&inset(
                            if which == 2 { "Foot" } else { "Flex Example" },
                            &text,
                        ));
                    }
                }
            }
            if private {
                content = inset("Branch draft", &layout("Plain Layout", &content));
            }
            body.push_str(&layout("Standard", &content));
        }
        let n = 1 + pick % (last + 2);
        let file = session.write_lyx("picks.lyx", &body, super::outline_lists::HEADER);
        let list = ["equation", "figure", "footnote", "cases"][which];
        let mut args = vec![list];
        if hidden {
            args.extend(["--scope", "inset[Branch draft]"]);
        }
        let report = outline(&session, &file, &args);
        let nth = n.to_string();
        args.extend(["--nth", &nth]);
        let single = outline(&session, &file, &args);
        let expected = pick_group(&report["items"], n);
        prop_assert_eq!(&single["items"], &json!(expected), "{}", report);
    }
}
