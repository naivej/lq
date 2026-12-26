use crate::common::{MutationSession, path_arg};
use proptest::prelude::*;
use serde_json::json;
use std::fs;

fn session(tracked: bool) -> MutationSession {
    MutationSession::with_config(
        json!({"trackChanges":tracked,"authorName":"Alice","sourceLines":true}),
    )
}

proptest! {
    #![proptest_config(crate::common::property_cases(14))]

    #[test]
    fn sibling_edits_apply_once_at_each_original_anchor_in_payload_order(
        targets in prop::collection::vec(any::<bool>(), 0..13),
        blocks in 1..6usize,
        before in any::<bool>(),
        tracked in any::<bool>(),
        reverse in any::<bool>(),
    ) {
        let env = session(tracked);
        let mut source = String::new();
        let mut expected = Vec::new();
        let mut anchors = Vec::new();
        let payload: Vec<_> = (0..blocks).map(|i| format!("insert{i}")).collect();
        let raw: String = payload
            .iter()
            .map(|s| format!("\\begin_layout Standard\n{s}\n\\end_layout\n\n"))
            .collect();
        let raw = env.write_file("payload.lyx", &raw);
        for (i, selected) in std::iter::once(true).chain(targets).enumerate() {
            let layout = if selected { "Standard" } else { "Section" };
            let text = format!("row{i}");
            source.push_str(&format!(
                "\\begin_layout {layout}\n{text}\n\\end_layout\n\n"
            ));
            if selected {
                anchors.push(text.clone());
                if before {
                    expected.extend(payload.clone());
                }
            }
            expected.push(text);
            if selected && !before {
                expected.extend(payload.clone());
            }
        }
        let file = env.write_lyx("rows.lyx", &source, "\\author 1 \"Alice\"\n");
        let path = path_arg(&file);
        let original = fs::read(&file).unwrap();
        let pos = if before { "before" } else { "after" };
        let selector = if reverse {
            "layout[Standard]:last, layout[Standard]"
        } else {
            "layout[Standard]"
        };
        if reverse {
            anchors.rotate_right(1);
        }
        let result = env.run(&["insert", path, selector, pos, "--raw-file", path_arg(&raw)]);
        prop_assert_eq!(
            result["matched_nodes"].as_u64(),
            Some(anchors.len() as u64),
            "{}",
            result
        );
        prop_assert_eq!(
            result["inserted_blocks"].as_u64(),
            Some((anchors.len() * blocks) as u64)
        );
        let saved = fs::read_to_string(&file).unwrap();
        let actual: Vec<_> = saved
            .lines()
            .filter(|s| s.starts_with("row") || s.starts_with("insert"))
            .collect();
        prop_assert_eq!(&actual, &expected, "{}", saved);
        let opens = if tracked { anchors.len() * blocks } else { 0 };
        prop_assert_eq!(saved.matches("\\change_inserted 1 ").count(), opens);
        prop_assert_eq!(saved.matches("\\change_unchanged").count(), opens);
        prop_assert_eq!(saved.matches("\\end_layout\n\n").count(), expected.len());
        let changes = result["changes"].as_array().unwrap();
        prop_assert_eq!(changes.len(), anchors.len());
        for (change, anchor) in changes.iter().zip(&anchors) {
            prop_assert_eq!(change["position"].as_str(), Some(pos));
            let expected_line = saved.lines().position(|line| line == anchor).unwrap();
            prop_assert_eq!(change["line"].as_u64(), Some(expected_line as u64));
        }
        let undo = env.run(&["undo", path]);
        prop_assert_eq!(undo["method"].as_str(), Some("snapshot"));
        prop_assert_eq!(fs::read(&file).unwrap(), original);
    }

    #[test]
    fn nested_sibling_edits_preserve_each_hosts_break_and_order(
        groups in prop::collection::vec((1..5usize, any::<bool>()), 1..6),
        before in any::<bool>(),
        tracked in any::<bool>(),
    ) {
        let env = session(tracked);
        let mut source = String::new();
        let mut expected = Vec::new();
        for (i, &(size, deleted)) in groups.iter().enumerate() {
            let kind = if deleted { "deleted" } else { "inserted" };
            let end = format!("\\change_{kind} 2 {}", 400 + i);
            source.push_str("\\begin_layout Standard\n");
            for j in 0..size {
                let note = format!("row{i}_{j}");
                source.push_str(&format!("\\begin_inset Foot\nstatus collapsed\n\n\\begin_layout Plain Layout\n{note}\n\\end_layout\n\n\\end_inset\n"));
                if before {
                    expected.push("NEW".to_string());
                }
                expected.push(note);
                if !before {
                    expected.push("NEW".to_string());
                }
            }
            source.push_str(&format!("{end}\n\\end_layout\n\n"));
            expected.push(end);
        }
        let file = env.write_lyx(
            "foot.lyx",
            &source,
            "\\author 1 \"Alice\"\n\\author 2 \"Bob\"\n",
        );
        let path = path_arg(&file);
        let original = fs::read(&file).unwrap();
        let position = if before { "before" } else { "after" };
        let result = env.run(&["insert", path, "inset[Foot]", position, "--footnote", "NEW"]);
        let count: usize = groups.iter().map(|(n, _)| *n).sum();
        prop_assert_eq!(
            result["matched_nodes"].as_u64(),
            Some(count as u64),
            "{}",
            result
        );
        let saved = fs::read_to_string(&file).unwrap();
        let actual: Vec<_> = saved
            .lines()
            .filter(|line| {
                line.starts_with("row")
                    || *line == "NEW"
                    || line.starts_with("\\change_inserted 2 ")
                    || line.starts_with("\\change_deleted 2 ")
            })
            .collect();
        prop_assert_eq!(actual, expected, "{}", saved);
        prop_assert_eq!(
            saved.matches("\\change_inserted 1 ").count(),
            if tracked { count } else { 0 }
        );
        prop_assert_eq!(saved.matches("\\begin_inset Foot").count(), 2 * count);
        env.run(&["undo", path]);
        prop_assert_eq!(fs::read(&file).unwrap(), original);
    }

    // DL84/85/90/121/122. At the edge of a run, a split can use a shared
    // closer. Inside a run, its continuation retains its reviewer and time.
    #[test]
    fn split_after_preserves_the_continuation_and_the_terminal_break(
        reviewer in 1..=2usize,
        deleted in any::<bool>(),
        inset in any::<bool>(),
        middle in any::<bool>(),
        tail in "[a-zé字]{1,7}",
        ts in 100..1000000i32,
    ) {
        let env = session(true);
        let kind = if deleted { "deleted" } else { "inserted" };
        let marker = format!("\\change_{kind} {reviewer} {ts}");
        let rest = if middle { tail.as_str() } else { "" };
        let body = format!(
            "\\begin_layout Standard\n{marker}\nneedle{rest}\n\\change_unchanged\nend\n\\change_inserted 2 999\n\\end_layout\n"
        );
        let file = env.write_lyx(
            "split.lyx",
            &body,
            "\\author 1 \"Alice\"\n\\author 2 \"Bob\"\n",
        );
        let path = path_arg(&file);
        let before = fs::read(&file).unwrap();
        let selector = format!("layout:change({kind})");
        let flag = if inset { "--footnote" } else { "--text" };
        let edit = env.run(&[
            "insert",
            path,
            &selector,
            "split-after",
            "needle",
            flag,
            "NEW",
        ]);
        prop_assert_eq!(edit["inserted_blocks"].as_u64(), Some(1), "{}", edit);
        let saved = fs::read_to_string(&file).unwrap();
        let (left, right) = saved.split_once("NEW").unwrap();
        prop_assert!(left.contains("needle"));
        prop_assert!(
            left.lines()
                .rev()
                .find(|s| s.starts_with("\\change_"))
                .unwrap()
                .starts_with("\\change_inserted 1 ")
        );
        prop_assert!(right.contains("end\n\\change_inserted 2 999\n\\end_layout"));
        if inset {
            prop_assert!(
                left.contains(
                    "\\begin_inset Foot\nstatus collapsed\n\n\\begin_layout Plain Layout"
                ),
                "{}",
                saved
            );
            prop_assert!(right.contains("\\end_inset"));
        }
        if middle && (reviewer == 2 || deleted) {
            prop_assert!(right.contains(&format!("{marker}\n{tail}")), "{}", saved);
        }
        if !middle && (reviewer == 2 || deleted) {
            let before_end = right.split_once("\nend\n").unwrap().0;
            prop_assert!(!before_end.contains(&marker), "{}", saved);
        }
        env.run(&["undo", path]);
        prop_assert_eq!(fs::read(&file).unwrap(), before);
    }

    #[test]
    fn split_preflight_is_all_or_nothing_and_missing_wins_over_ambiguous(
        counts in prop::collection::vec(0..4usize, 2..9),
        track in any::<bool>(),
        unique in any::<bool>(),
    ) {
        let env = session(track);
        let counts = if unique {
            vec![1; counts.len()]
        } else {
            counts
        };
        let body: String = counts
            .iter()
            .map(|&n| {
                format!(
                    "\\begin_layout Standard\nprefix{}end\n\\end_layout\n",
                    "word".repeat(n)
                )
            })
            .collect();
        let file = env.write_lyx("multiple.lyx", &body, "");
        let path = path_arg(&file);
        let saved = fs::read(&file).unwrap();
        let result = env.run(&[
            "insert",
            path,
            "layout",
            "split-after",
            "word",
            "--text",
            "NEW",
        ]);
        if counts.iter().all(|n| *n == 1) {
            prop_assert_eq!(result["matched_nodes"].as_u64(), Some(counts.len() as u64));
            prop_assert_eq!(
                fs::read_to_string(&file).unwrap().matches("NEW").count(),
                counts.len()
            );
            env.run(&["undo", path]);
        } else {
            let expected = if counts.contains(&0) {
                "SPLIT_NO_MATCH"
            } else {
                "SPLIT_AMBIGUOUS"
            };
            prop_assert_eq!(result["code"].as_str(), Some(expected));
            prop_assert!(
                result["message"]
                    .as_str()
                    .unwrap()
                    .contains(&format!("{} blocks", counts.len())),
                "{}",
                result
            );
        }
        prop_assert_eq!(fs::read(&file).unwrap(), saved);
    }

    #[test]
    fn invalid_keys_flags_formulae_and_partial_raw_files_never_write(
        text in "[a-zé]{1,10}",
        bad in prop::sample::select(vec!["", "  ", "a\nb", "a\rb"]),
        key in prop::sample::select(vec!["--label", "--ref", "--cite"]),
        tracked in any::<bool>(),
        where_ in 0..3usize,
        formula in prop::sample::select(vec!["x", "$x", "$x$ $y$", "$$x % $$"]),
    ) {
        let env = session(tracked);
        let file = env.write_lyx(
            "invalid.lyx",
            "\\begin_layout Standard\noriginal\n\\end_layout\n",
            "",
        );
        let path = path_arg(&file);
        let before = fs::read(&file).unwrap();
        let formula = formula.replace("x", &text);
        let mut payload = vec!["\\begin_inset Foot\n\\end_inset"; 2];
        payload.insert(where_, &text);
        let raw = env.write_file("partial.lyx", &payload.join("\n"));
        for (extra, code) in [
            (vec![key, bad], "INVALID_DATA"),
            (vec!["--raw-file", path_arg(&raw)], "INVALID_RAW"),
            (vec!["--formula", &formula], "INVALID_DATA"),
            (vec!["--footnote", &text, "--text", &text], "FLAG_CONFLICT"),
            (
                vec!["--label", &text, "--cite-cmd", "citep"],
                "INVALID_FLAG",
            ),
            (vec!["--cite", &text, "--ref-cmd", "eqref"], "INVALID_FLAG"),
            (vec!["--cite", &text, "--ref", &text], "FLAG_CONFLICT"),
        ] {
            let mut args = vec!["insert", path, "layout", "append"];
            args.extend(extra);
            let error = env.run(&args);
            prop_assert_eq!(error["code"].as_str(), Some(code), "{:?} {}", args, error);
            prop_assert_eq!(fs::read(&file).unwrap(), before.clone());
        }
    }
}
