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

    // The unscoped picker may discard unrelated runs. A custom list
    // member or a table edit can take an ordinal before a text marker.
    #[test]
    fn single_change_matches_the_saved_run_across_owners_and_adjacent_markers(
        actions in prop::collection::vec((0..8usize, any::<bool>(), 0..4usize), 1..28),
        custom in any::<bool>(),
        source_lines in any::<bool>(),
        crlf in any::<bool>(),
        filter in any::<bool>(),
        choice in any::<usize>(),
    ) {
        let session = MutationSession::with_config(json!({"sourceLines": source_lines}));
        let mut content = String::new();
        let mut body = String::new();
        for (i, (action, split, end)) in actions.iter().copied().enumerate() {
            let word = format!("Text{i} λ\n");
            let a = format!("\\change_inserted 1 {}\n", 100 + i);
            let b = format!("\\change_deleted 2 {}\n", 300 + i);
            match action {
                0 | 1 => content.push_str(&format!("{a}{word}")),
                2 => content.push_str(&format!("{b}{word}")),
                3 => content.push_str(&format!("{a}\\emph on\n{word}\\emph default\n{a}Tail\n")),
                4 => {
                    let child = layout("Plain Layout", &format!("{b}{word}"));
                    content.push_str(&a);
                    content.push_str(&inset("Foot", &child));
                    content.push_str("Outside\n");
                }
                5 => {
                    let child = layout("Plain Layout", &format!("{a}{word}"));
                    content.push_str(&inset(
                        "Branch draft",
                        &format!("inverted {}\n{child}", end % 2),
                    ));
                }
                6 => content.push_str(&super::outline_lists::table_change(600 + i)),
                _ => content.push_str(&inset("Formula $q$", "")),
            }
            if end == 0 {
                content.push_str("\\change_unchanged\n");
            }
            if split {
                body.push_str(&layout(
                    if end == 2 { "Case" } else { "Standard" },
                    &content,
                ));
                content.clear();
            }
        }
        body.push_str(&layout("Standard", &content));
        let header = if custom {
            super::outline_lists::HEADER.replace("AddToToc cases", "AddToToc change")
        } else {
            super::outline_lists::HEADER.to_owned()
        };
        let file = session.write_lyx("ordinal.lyx", &body, &header);
        if crlf {
            let raw = fs::read_to_string(&file).unwrap();
            fs::write(&file, raw.replace('\n', "\r\n")).unwrap();
        }
        let n = 1 + choice % (actions.len() + 2);
        let mut args = vec!["change"];
        if filter {
            args.extend(["--filter", "teXt"]);
        }
        let report = outline(&session, &file, &args);
        let pick = n.to_string();
        args.extend(["--nth", &pick]);
        let selected = outline(&session, &file, &args);
        let wanted = pick_group(&report["items"], n);
        prop_assert_eq!(&selected["items"], &json!(wanted), "{} in {}", report, body);
    }

    // LyX 2.5 plain text shows "Top" for the surviving superscript.
    // CLI titles keep the inset name and its accepted content together.
    #[test]
    fn toc_and_label_titles_filter_changes_inside_statusless_insets(
        word in "[A-Za-zé字]{2,10}",
        script in prop::sample::select(vec!["script superscript", "script subscript"]),
        symbol in prop::sample::select(vec![
            ("ldots", "…"),
            ("LaTeX", "LaTeX"),
            ("endofsentence", "."),
        ]),
        inline in any::<bool>(),
        short in any::<bool>(),
    ) {
        let session = MutationSession::new();
        let separator = if inline { "" } else { "\n" };
        let up = layout(
            "Plain Layout",
            &format!(
                "Top\n\\change_deleted 1 10000\nOld\n\\change_inserted 1 10001\n{word}\n\\change_unchanged\n"
            ),
        );
        let title = format!(
            "Head{separator}\\SpecialChar {}\n\\backslash\nFile\n{}",
            symbol.0,
            inset(script, &up)
        );
        let expected = format!("Head{}\\File inset[{script}] (Top{word})", symbol.1);
        let title = if short {
            inset("Argument 1", &layout("Plain Layout", &title)) + "Long heading\n"
        } else {
            title
        };
        let body = layout("Section", &(title + &label("sec:1")))
            + &layout("Standard", &reference("sec:1"));
        let file = session.write_lyx(
            "script.lyx",
            &body,
            "\\textclass article\n\\author 1 \"Editor\"\n",
        );
        let toc = outline(&session, &file, &[]);
        prop_assert_eq!(&toc["items"][0]["text"], &expected);
        let report = outline(&session, &file, &["label"]);
        prop_assert_eq!(&report["labels"][0]["caption"], &expected);
        let scoped = outline(
            &session,
            &file,
            &["label", "--scope", "layout[Standard]:last"],
        );
        prop_assert_eq!(&scoped["references"][0]["target"]["caption"], &expected);
    }

    // Rows may be written once the enclosing float is complete. A match
    // from one sibling must not retain, expand or renumber its neighbors.
    #[test]
    fn roots_and_subfigures_keep_scoped_children_in_saved_order(
        groups in prop::collection::vec(
            (
                any::<bool>(),
                prop::collection::vec(
                    (any::<bool>(), prop::collection::vec(any::<bool>(), 1..6)),
                    1..6,
                ),
            ),
            1..10,
        ),
        only_files in any::<bool>(),
        filtered in any::<bool>(),
        source_lines in any::<bool>(),
    ) {
        let session = MutationSession::with_config(json!({"sourceLines":source_lines}));
        let name = |i, hit| format!("{}-{i}", if hit { "hit" } else { "other" });
        let mut body = String::new();
        let mut ordinal = 0;
        let mut expected = Vec::new();
        for (top, panels) in groups {
            ordinal += 1;
            let root = ordinal;
            let mut sheet = caption(&name(root, top));
            let mut children = Vec::new();
            for (sub, images) in panels {
                ordinal += 1;
                let group = ordinal;
                let mut panel = caption(&name(group, sub));
                let mut files = Vec::new();
                for image in images {
                    ordinal += 1;
                    let filename = format!("{}.png", name(ordinal, image));
                    panel.push_str(&graphics(&filename));
                    if !filtered || image || (!only_files && (top || sub)) {
                        files.push((ordinal, if only_files { 0 } else { group }, filename));
                    }
                }
                sheet.push_str(&float("figure", &panel));
                if !only_files && (!filtered || top || sub || !files.is_empty()) {
                    children.push((group, root, name(group, sub)));
                }
                children.extend(files);
            }
            body.push_str(&layout("Standard", &float("figure", &sheet)));
            if !only_files && (!filtered || top || !children.is_empty()) {
                expected.push((root, 0, name(root, top)));
            }
            expected.extend(children);
        }
        let file = session.write_lyx("gallery.lyx", &body, super::outline_lists::HEADER);
        let mut args = vec!["figure"];
        if filtered {
            args.extend(["--filter", "HIT-"]);
        }
        if only_files {
            args.extend(["--scope", "inset[Graphics]"]);
        }
        let result = outline(&session, &file, &args);
        let mut actual = Vec::new();
        let mut stack: Vec<_> = result["items"]
            .as_array()
            .unwrap()
            .iter()
            .rev()
            .map(|row| (0, row))
            .collect();
        while let Some((parent, row)) = stack.pop() {
            let n = row["nth"].as_u64().unwrap() as usize;
            let title = row["filename"]
                .as_str()
                .or_else(|| row["caption"].as_str())
                .unwrap();
            actual.push((n, parent, title.to_owned()));
            prop_assert_eq!(row.get("line").is_some(), source_lines);
            if let Some(items) = row["children"].as_array() {
                stack.extend(items.iter().rev().map(|item| (n, item)));
            }
        }
        prop_assert_eq!(actual, expected);
    }

    #[test]
    fn stepped_heading_levels_reparent_only_within_the_same_output_scope(
        steps in
            prop::collection::vec((-1..4i32, any::<bool>(), any::<bool>(), 0..4usize), 1..55),
        visibility in 0..3usize,
        max_depth in prop::option::of(prop_oneof![6 => -2..4i32, 1 => Just(i32::MIN), 1 => Just(i32::MAX)]),
        filtered in any::<bool>(),
        source_lines in any::<bool>(),
    ) {
        let session = MutationSession::with_config(json!({"sourceLines":source_lines}));
        let names = ["Part", "Chapter", "Section", "Subsection", "Subsubsection"];
        let mut body = String::new();
        let mut parents = Vec::new();
        let mut visible = Vec::new();
        let mut selected = Vec::new();
        let mut titles = Vec::new();
        let mut labels = Vec::new();
        for (i, &(level, hidden, needle, count)) in steps.iter().enumerate() {
            let n = i + 1;
            let text = format!("{} {n}", if needle { "Hit" } else { "Else" });
            let mut content = format!("{text}\n");
            let mut keys = Vec::new();
            for id in 0..count {
                let key = format!("k{n}-{id}");
                content.push_str(&label(&key));
                keys.push(key);
            }
            labels.push(keys);
            titles.push(text);
            let heading = layout(names[(level + 1) as usize], &content);
            if hidden {
                body.push_str(&layout("Standard", &inset("Branch draft", &heading)));
            } else {
                body.push_str(&heading);
            }
            // Each draft inset has its own hierarchy. Main headings can
            // continue across draft text and can skip intermediate levels.
            let parent = (!hidden)
                .then(|| (0..i).rev().find(|&j| !steps[j].1 && steps[j].0 < level))
                .flatten();
            parents.push(parent);
            let in_scope = match visibility {
                0 => !hidden,
                1 => hidden,
                _ => !hidden && level != 1,
            };
            let eligible = in_scope && max_depth.is_none_or(|depth| level <= depth);
            visible.push(eligible);
            selected.push(eligible && (!filtered || needle));
        }
        if filtered {
            for index in (0..selected.len()).rev() {
                if selected[index]
                    && let Some(parent) = parents[index]
                {
                    selected[parent] = true;
                }
            }
        }
        let file = session.write_lyx(
            "stepped.lyx",
            &body,
            "\\textclass book\n\\branch draft\n\\selected 0\n\\end_branch\n",
        );
        let mut args = vec![];
        match visibility {
            1 => args.extend(["--scope", "inset[Branch draft]"]),
            2 => args.extend([
                "--scope",
                "layout[Part], layout[Chapter], layout[Subsection], layout[Subsubsection]",
            ]),
            _ => {}
        }
        if filtered {
            args.extend(["--filter", "hiT"]);
        }
        let depth = max_depth.unwrap_or_default().to_string();
        if max_depth.is_some() {
            args.extend(["--depth", &depth]);
        }
        let report = outline(&session, &file, &args);
        // D83. Depth is an absolute TocLevel. A negative operand passed as
        // its own token must mean the same as the --depth=-1 spelling.
        let joined = format!("--depth={depth}");
        if max_depth.is_some_and(|n| n < 0) {
            args.truncate(args.len() - 2);
            args.push(&joined);
            prop_assert_eq!(&report, &outline(&session, &file, &args));
        }
        let mut stack: Vec<_> = report["items"]
            .as_array()
            .unwrap()
            .iter()
            .rev()
            .map(|row| (None, row))
            .collect();
        let included = |i: usize| visible[i] && selected[i];
        let mut hits = Vec::new();
        while let Some((parent, row)) = stack.pop() {
            let i = row["nth"].as_u64().unwrap() as usize - 1;
            let wanted = std::iter::successors(parents[i], |&j| parents[j]).find(|&p| included(p));
            prop_assert_eq!(parent, wanted);
            prop_assert_eq!(&row["level"], steps[i].0);
            prop_assert_eq!(&row["text"], &titles[i]);
            prop_assert_eq!(row.get("line").is_some(), source_lines);
            let keys = &labels[i];
            prop_assert_eq!(
                row.get("label").cloned(),
                (keys.len() == 1).then(|| json!(keys[0]))
            );
            prop_assert_eq!(
                row.get("labels").cloned(),
                (keys.len() > 1).then(|| json!(keys))
            );
            hits.push(i);
            stack.extend(
                row["children"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .rev()
                    .map(|row| (Some(i), row)),
            );
        }
        hits.sort_unstable();
        prop_assert_eq!(
            hits,
            (0..steps.len())
                .filter(|&i| included(i))
                .collect::<Vec<_>>()
        );
    }
}

proptest! {
    #![proptest_config(crate::common::property_cases(5))]

    // Heading levels need not correspond to nested document blocks.
    // Exercise the binary, with a flat source and a deeply nested result.
    #[test]
    fn deep_custom_headings_keep_every_selected_child(
        depth in 360..440usize,
        step in 1..5i32,
    ) {
        let layouts = crate::common::WorkDir::new();
        fs::write(
            layouts.path().join("article.layout"),
            "Style Standard\n  Align Block\nEnd\n",
        )
        .unwrap();
        let env = MutationSession::with_config(json!({"layoutsDir": layouts.path()}));
        let mut header = String::from("\\textclass article\n\\begin_local_layout\nFormat 111\n");
        let mut body = String::new();
        for i in 0..depth {
            let name = format!("Heading{i}");
            header.push_str(&format!(
                "Style {name}\n TocLevel {}\nEnd\n",
                i as i32 * step
            ));
            body.push_str(&layout(&name, &format!("Name{i}\n")));
        }
        header.push_str("\\end_local_layout\n");
        let file = env.write_lyx("deep.lyx", &body, &header);
        let out =
            crate::common::run_cli_with(&["outline", path_arg(&file)], &env.home, env.work.path());
        prop_assert_eq!(out.code, 0, "{}", out.stderr);
        // RawValue validates the output without the test reader's own
        // depth limit. Parent fields follow their children in the report.
        let value = serde_json::from_str::<&serde_json::value::RawValue>(&out.stdout).unwrap();
        let ranks = value
            .get()
            .lines()
            .filter_map(|line| line.trim().strip_prefix("\"nth\": "))
            .map(|n| n.trim_end_matches(',').parse::<usize>().unwrap())
            .collect::<Vec<_>>();
        prop_assert_eq!(ranks, (1..=depth).rev().collect::<Vec<_>>());
    }
}
