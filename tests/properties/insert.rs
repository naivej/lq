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

    // DL5/9/20/29. The destination is the parent after resolving the
    // position, even when the selector ended at an inline object.
    #[test]
    fn layout_payloads_cannot_nest_paragraphs_by_anchoring_on_a_child(
        target in prop::sample::select(vec![
            "layout text:first",
            "property[series]",
            "inset[Formula]",
        ]),
        before in any::<bool>(),
        outer_first in any::<bool>(),
        raw in any::<bool>(),
        tracked in any::<bool>(),
        count in 1..6usize,
    ) {
        let env = session(tracked);
        let body = "\\begin_layout Standard\ntext\n\\series bold\n\\begin_inset Formula $x$\n\\end_inset\n\\end_layout\n".repeat(count);
        let file = env.write_lyx("nest.lyx", &body, "\\author 1 \"Alice\"\n");
        let original = fs::read(&file).unwrap();
        let position = if before { "before" } else { "after" };
        let selector = if outer_first {
            format!("layout,{target}")
        } else {
            format!("{target},layout")
        };
        let snippet = env.write_file("new.lyx", "\\begin_layout Standard\nnew\n\\end_layout\n");
        let mut args = vec!["insert", path_arg(&file), &selector, position];
        if raw {
            args.extend(["--raw-file", path_arg(&snippet)]);
        } else {
            args.extend(["--layout", "Standard", "--text", "new"]);
        }
        let result = env.run(&args);
        prop_assert_eq!(
            result["code"].as_str(),
            Some("INVALID_CONTEXT"),
            "{}",
            result
        );
        prop_assert_eq!(fs::read(file).unwrap(), original);
    }

    #[test]
    fn structural_preflight_rejects_empty_or_wrong_level_payloads_before_writing(
        space in prop::sample::select(vec!["", "   ", "\t", "\u{3000}", " \n "]),
        child in prop::sample::select(vec!["append", "prepend"]),
        peer in prop::sample::select(vec!["before", "after"]),
        anchor in prop::sample::select(vec!["document", "header", "body"]),
        inline in prop::sample::select(vec!["--cite", "--footnote", "--label", "--ref"]),
        n in 1..5usize,
        tracked in any::<bool>(),
    ) {
        let env = session(tracked);
        let body = "\\begin_layout Standard\nword\n\\end_layout\n".repeat(n);
        let file = env.write_lyx("guards.lyx", &body, "\\author 1 \"Alice\"\n");
        let path = path_arg(&file);
        let before = fs::read(&file).unwrap();
        let both = format!("layout,{anchor}");
        for (args, code) in [
            (
                vec!["insert", path, "layout", peer, inline, "value"],
                "INVALID_CONTEXT",
            ),
            (
                vec![
                    "insert", path, "layout", child, "--layout", "Standard", "--text", "extra",
                ],
                "INVALID_CONTEXT",
            ),
            (
                vec![
                    "insert", path, "layout", peer, "--layout", "Standard", "--text", space,
                ],
                "MISSING_ARGS",
            ),
            (
                vec!["insert", path, "layout", peer, "--text", "extra"],
                "TEXT_ONLY_INSERT",
            ),
            (
                vec!["insert", path, &both, child, "--label", "L"],
                "INVALID_CONTEXT",
            ),
            (vec!["delete", path, &both], "INVALID_CONTEXT"),
            (vec!["set", path, &both, "new"], "INVALID_CONTEXT"),
            (vec!["set", path, "layout"], "MISSING_ARGS"),
        ] {
            let result = env.run(&args);
            prop_assert_eq!(result["code"].as_str(), Some(code), "{:?} {}", args, result);
            prop_assert_eq!(fs::read(&file).unwrap(), before.clone());
        }
    }

    // LyX 2.5.0 -E latex dropped "After" when an intervening layout
    // separated the formula and "After" inside this paragraph.
    #[test]
    fn raw_layouts_never_cut_off_the_rest_of_a_paragraph(
        nested_in_snippet in any::<bool>(),
        tracked in any::<bool>(),
        status in prop::sample::select(vec!["open", "collapsed"]),
        line in "[a-zé]{1,8}",
    ) {
        let env = session(tracked);
        let source = format!(
            "\\begin_layout Standard\n\\begin_inset Foot\nstatus {status}\n\\begin_layout Plain Layout\nBefore{line}\nAfter\n\\end_layout\n\\end_inset\n\\end_layout\n"
        );
        let file = env.write_lyx("parent.lyx", &source, "\\author 1 \"Alice\"\n");
        let original = fs::read(&file).unwrap();
        let inner = "\\begin_layout Plain Layout\nadded\n\\end_layout\n";
        let broken = format!(
            "\\begin_layout Standard\nBefore\n\\begin_inset Formula $x$\n\\end_inset\n{inner}After\n\\end_layout\n"
        );
        let raw = env.write_file("block.raw", if nested_in_snippet { &broken } else { inner });
        let mut args = vec!["insert", path_arg(&file)];
        let needle = format!("Before{line}");
        if nested_in_snippet {
            args.extend(["layout[Standard]", "after"]);
        } else {
            args.extend(["inset[Foot]", "split-after", &needle]);
        }
        args.extend(["--raw-file", path_arg(&raw)]);
        let error = env.run(&args);
        prop_assert_eq!(
            error["code"].as_str(),
            Some(if nested_in_snippet {
                "INVALID_RAW"
            } else {
                "INVALID_CONTEXT"
            }),
            "{}",
            error
        );
        prop_assert_eq!(fs::read(&file).unwrap(), original);
    }

    #[test]
    fn schema_validation_uses_the_actual_destination_of_every_anchor(
        level in 0..4usize,
        label in "[A-Z]{2,9}",
        pos in prop::sample::select(vec!["before", "after"]),
        tracked in any::<bool>(),
        quoted in any::<bool>(),
    ) {
        let env = session(tracked);
        fs::write(env.home.path().join(".lq/config.json"),json!({
            "layoutsDir":env.work.path(), "trackChanges":tracked, "authorName":"Alice", "refresh":"none"
        }).to_string()).unwrap();
        let style = format!("Heading {label}");
        let decl = if quoted {
            format!("\"{style}\"")
        } else {
            style.replace(' ', "_")
        };
        env.write_file(
            "overlay.layout",
            &format!("Format 111\nStyle Standard\nEnd\nStyle {decl}\n  TocLevel {level}\nEnd\n"),
        );
        let body = "\\begin_layout Standard\nfirst\n\\begin_inset Foot\nstatus open\n\\begin_layout Plain Layout\ninner\n\\end_layout\n\\end_inset\n\\end_layout\n";
        let file = env.write_lyx(
            "layout.lyx",
            body,
            "\\textclass overlay\n\\author 1 \"Alice\"\n",
        );
        let original = fs::read(&file).unwrap();
        let path = path_arg(&file);
        let schema = env.run(&["schema", path]);
        prop_assert_eq!(
            &schema["data"]["headingHierarchy"],
            &json!([{"layout":style, "tocLevel":level}]),
            "{}",
            schema
        );
        let missing = format!("Unknown {label}");
        for (target, layout, code) in [
            ("layout[Standard]", "Plain Layout", "INVALID_CONTEXT"),
            ("layout", style.as_str(), "INVALID_CONTEXT"),
            ("layout[Standard]", missing.as_str(), "INVALID_LAYOUT"),
        ] {
            let result = env.run(&[
                "insert", path, target, pos, "--layout", layout, "--text", "new",
            ]);
            prop_assert_eq!(result["code"].as_str(), Some(code), "{}", result);
            prop_assert_eq!(fs::read(&file).unwrap(), original.clone());
        }
        let success = env.run(&[
            "insert",
            path,
            "layout[Standard]",
            pos,
            "--layout",
            &style,
            "--text",
            "new",
        ]);
        prop_assert_eq!(success["inserted_blocks"].as_u64(), Some(1), "{}", success);
        let saved = fs::read_to_string(&file).unwrap();
        prop_assert!(
            saved.contains(&format!("\\begin_layout {style}\n")),
            "{}",
            saved
        );
        env.run(&["undo", path]);
        prop_assert_eq!(fs::read(&file).unwrap(), original);
    }

    // DL61/64/69/81. Each command inset is one reviewable unit.
    // Metadata never contains change markers, even in a repeated split.
    #[test]
    fn multi_target_command_insets_are_wrapped_once_in_payload_order(
        count in 1..8usize,
        payloads in 1..6usize,
        position in prop::sample::select(vec!["append", "prepend", "split-after"]),
        tracked in any::<bool>(),
        direct in any::<bool>(),
        command in 0..3usize,
        key in "[a-zé字]{1,6}",
    ) {
        let env = session(tracked);
        let paragraphs = "\\begin_layout Standard\nleft right\n\\end_layout\n\n".repeat(count);
        let file = env.write_lyx("inline.lyx", &paragraphs, "\\author 1 \"Alice\"\n");
        let path = path_arg(&file);
        let original = fs::read(&file).unwrap();
        let (flag, kind, cmd, field) = [
            ("--label", "label", "label", "name"),
            ("--ref", "ref", "ref", "reference"),
            ("--cite", "citation", "citet", "key"),
        ][command];
        let amount = if direct { 1 } else { payloads };
        let keys = (0..amount)
            .map(|i| format!("sec:{key}{i}"))
            .collect::<Vec<_>>();
        let snippet = keys.iter().map(|key|format!("\\begin_inset CommandInset {kind}\nLatexCommand {cmd}\n{field} \"{key}\"\n\n\\end_inset\n")).collect::<String>();
        let raw = env.write_file("commands.raw", &snippet);
        let mut args = vec!["insert", path, "layout", position];
        if position == "split-after" {
            args.push("left");
        }
        if direct {
            args.extend([flag, &keys[0]]);
        } else {
            args.extend(["--raw-file", path_arg(&raw)]);
        }
        let edit = env.run(&args);
        prop_assert_eq!(
            edit["matched_nodes"].as_u64(),
            Some(count as u64),
            "{}",
            edit
        );
        prop_assert_eq!(
            edit["inserted_blocks"].as_u64(),
            Some((count * amount) as u64)
        );
        prop_assert_eq!(edit["changes"].as_array().unwrap().len(), count);
        let saved = fs::read_to_string(&file).unwrap();
        let mut timestamps = std::collections::HashSet::new();
        for paragraph in saved.split("\\begin_layout Standard\n").skip(1) {
            let paragraph = paragraph.split("\\end_layout").next().unwrap();
            let mut inside = false;
            let mut marked = false;
            let mut seen = 0;
            for line in paragraph.lines() {
                if line.starts_with("\\change_inserted ") {
                    prop_assert!(
                        !inside && !marked && line.starts_with("\\change_inserted 1 "),
                        "{}",
                        paragraph
                    );
                    timestamps.insert(line);
                    marked = true;
                } else if line == "\\change_unchanged" {
                    prop_assert!(!inside && marked);
                    marked = false;
                } else if line.starts_with("\\begin_inset") {
                    prop_assert_eq!(line, format!("\\begin_inset CommandInset {kind}"));
                    prop_assert_eq!(marked, tracked, "{}", paragraph);
                    inside = true;
                } else if line == "\\end_inset" {
                    prop_assert!(inside);
                    inside = false;
                } else if line.starts_with(field) {
                    prop_assert!(inside);
                    prop_assert_eq!(line, format!("{field} \"{}\"", keys[seen]));
                    seen += 1;
                } else if line.contains("left") || line.contains("right") {
                    prop_assert!(!marked, "{}", paragraph);
                }
            }
            prop_assert_eq!(seen, amount);
            prop_assert!(!inside && !marked);
            let first = paragraph.find("\\begin_inset").unwrap();
            prop_assert_eq!(
                first < paragraph.find("left").unwrap(),
                position == "prepend"
            );
            prop_assert_eq!(
                first > paragraph.find("right").unwrap(),
                position == "append"
            );
        }
        prop_assert_eq!(timestamps.len(), usize::from(tracked));
        env.run(&["undo", path]);
        prop_assert_eq!(fs::read(file).unwrap(), original);
    }

    #[test]
    fn inserting_next_to_a_run_does_not_reassign_untouched_reviewed_text(
        position in prop::sample::select(vec!["before", "after"]),
        author in 1..=2i32,
        time in prop_oneof![1..1000000i64, 4_100_000_000..4_110_000_000i64],
        kind in prop::sample::select(vec!["inserted", "deleted"]),
        rows in 2..8usize,
        all in any::<bool>(),
        terminal in any::<bool>(),
    ) {
        let env = session(true);
        let marker = format!("\\change_{kind} {author} {time}");
        let words = (0..rows).map(|i| format!("word{i}\n")).collect::<String>();
        let closer = if terminal { "" } else { "\\change_unchanged\n" };
        let body = format!("\\begin_layout Standard\n{marker}\n{words}{closer}\\end_layout\n");
        let file = env.write_lyx(
            "beside.lyx",
            &body,
            "\\author 1 \"Alice\"\n\\author 2 \"Bob\"\n",
        );
        let path = path_arg(&file);
        let original = fs::read(&file).unwrap();
        let selector = if all {
            "layout text"
        } else {
            "layout text:first"
        };
        let result = env.run(&["insert", path, selector, position, "--ref", "sec:key"]);
        prop_assert_eq!(
            result["matched_nodes"].as_u64(),
            Some(if all { rows as u64 } else { 1 }),
            "{}",
            result
        );
        let saved = fs::read_to_string(&file).unwrap();
        let expected = if kind == "inserted" && author == 1 {
            let insertions = saved
                .lines()
                .filter(|line| line.starts_with("\\change_inserted 1 "))
                .collect::<Vec<_>>();
            prop_assert_eq!(insertions.len(), 1, "{}", saved);
            let stamp = insertions[0]
                .split_whitespace()
                .last()
                .unwrap()
                .parse::<i64>()
                .unwrap();
            prop_assert!(stamp >= time, "{}", saved);
            insertions[0]
        } else {
            &marker
        };
        let mut active = "\\change_unchanged";
        let mut count = 0;
        for line in saved.lines().take_while(|line| *line != "\\end_layout") {
            if line.starts_with("\\change_") {
                active = line;
            } else if line.starts_with("word") {
                prop_assert_eq!(active, expected, "{}", saved);
                count += 1;
            } else if line.starts_with("\\begin_inset") {
                prop_assert!(active.starts_with("\\change_inserted 1 "), "{}", saved);
            }
        }
        prop_assert_eq!(count, rows);
        prop_assert_eq!(
            active,
            if terminal {
                expected
            } else {
                "\\change_unchanged"
            },
            "{}",
            saved
        );
        env.run(&["undo", path]);
        prop_assert_eq!(fs::read(file).unwrap(), original);
    }

    #[test]
    fn split_at_a_word_boundary_restores_the_review_on_following_insets(
        kind in prop::sample::select(vec!["inserted", "deleted"]),
        ref_count in 1..6usize,
        time in 1..i32::MAX,
        style in any::<bool>(),
        foot in any::<bool>(),
    ) {
        let env = session(true);
        let marker = format!("\\change_{kind} 2 {time}");
        let refs = "\\begin_inset Formula $x$\n\\end_inset\n".repeat(ref_count);
        let style = if style { "\\series bold\n" } else { "" };
        let layout = format!(
            "\\begin_layout Standard\n{marker}\nword\n{style}{refs}\\change_unchanged\ntail\n\\end_layout\n"
        );
        let file = env.write_lyx(
            "next.lyx",
            &layout,
            "\\author 1 \"Alice\"\n\\author 2 \"Bob\"\n",
        );
        let path = path_arg(&file);
        let original = fs::read(&file).unwrap();
        let action = if foot { "--footnote" } else { "--text" };
        let result = env.run(&[
            "insert",
            path,
            &format!("layout:change({kind})"),
            "split-after",
            "word",
            action,
            "new",
        ]);
        prop_assert_eq!(result["matched_nodes"].as_u64(), Some(1), "{}", result);
        let saved = fs::read_to_string(&file).unwrap();
        let left = saved.split_once(&refs).unwrap().0;
        prop_assert_eq!(
            left.lines().rev().find(|s| s.starts_with("\\change_")),
            Some(marker.as_str()),
            "{}",
            saved
        );
        prop_assert!(saved.contains("\\change_unchanged\ntail\n"));
        env.run(&["undo", path]);
        prop_assert_eq!(fs::read(file).unwrap(), original);
    }

    // DL19 B1/B2, DL84 F4, DL124 B1–B6. Generated commands follow LyX's
    // parameter order and blank lines. Raw input keeps its own layout.
    #[test]
    fn command_arguments_are_escaped_once_and_raw_insets_keep_their_own_spacing(
        tracked in any::<bool>(),
        token in "[a-zZ字é]{1,9}",
        quote in prop::sample::select(vec!["", "\"", "\\", "\\\"", "\"\\", "\\\\", " % # "]),
        cite in prop::sample::select(vec![
            "cite",
            "citet",
            "citep",
            "citeauthor",
            "citeyear",
            "citeyearpar",
            "citebyear",
            "footcite",
            "autocite",
            "citetitle",
            "fullcite",
            "footfullcite",
            "nocite",
            "keyonly",
        ]),
        reference in prop::sample::select(vec![
            "ref",
            "eqref",
            "pageref",
            "vpageref",
            "vref",
            "nameref",
            "formatted",
            "labelonly",
        ]),
        command in 0..5usize,
        blanks in 0..4usize,
    ) {
        let env = session(tracked);
        let file = env.write_lyx(
            "canonical.lyx",
            "\\begin_layout Standard\nhere\n\\end_layout\n",
            "\\author 1 \"Alice\"\n",
        );
        let path = path_arg(&file);
        let original = fs::read(&file).unwrap();
        let value = format!("{token}{quote}key");
        let escaped = value.chars().fold(String::new(), |mut s, c| {
            if matches!(c, '"' | '\\') {
                s.push('\\');
            }
            s.push(c);
            s
        });
        let raw = format!(
            "\\begin_inset CommandInset citation\nLatexCommand {cite}\nkey \"{escaped}\"\nliteral \"false\"\n{}\\end_inset\n",
            "\n".repeat(blanks)
        );
        let snippet = env.write_file("custom.raw", &raw);
        let (flags, expected) = match command {
            0 => (
                vec!["--cite", &value, "--cite-cmd", cite],
                format!(
                    "\\begin_inset CommandInset citation\nLatexCommand {cite}\nkey \"{escaped}\"\nliteral \"false\"\n\n\\end_inset\n"
                ),
            ),
            1 => (
                vec!["--ref", &value, "--ref-cmd", reference],
                format!(
                    "\\begin_inset CommandInset ref\nLatexCommand {reference}\nreference \"{escaped}\"\nplural \"false\"\ncaps \"false\"\nnoprefix \"false\"\nnolink \"false\"\ntuple \"list\"\n\n\\end_inset\n"
                ),
            ),
            2 => (
                vec!["--label", value.as_str()],
                format!(
                    "\\begin_inset CommandInset label\nLatexCommand label\nname \"{escaped}\"\n\n\\end_inset\n"
                ),
            ),
            3 => (
                vec!["--footnote", token.as_str()],
                format!(
                    "\\begin_inset Foot\nstatus collapsed\n\n\\begin_layout Plain Layout\n{token}\n\\end_layout\n\n\\end_inset\n"
                ),
            ),
            _ => (vec!["--raw-file", path_arg(&snippet)], raw),
        };
        let mut args = vec!["insert", path, "layout", "append"];
        args.extend(flags);
        let result = env.run(&args);
        prop_assert_eq!(result["inserted_blocks"].as_u64(), Some(1), "{}", result);
        let saved = fs::read_to_string(&file).unwrap();
        prop_assert!(
            saved.contains(&expected),
            "expected {} in {}",
            expected,
            saved
        );
        let (before, after) = saved.split_once(&expected).unwrap();
        if tracked {
            prop_assert!(
                before
                    .lines()
                    .last()
                    .unwrap()
                    .starts_with("\\change_inserted 1 "),
                "{}",
                saved
            );
            prop_assert!(after.starts_with("\\change_unchanged\n"), "{}", saved);
        } else {
            prop_assert!(before.ends_with("here\n"));
            prop_assert!(after.starts_with("\\end_layout\n"));
        }
        env.run(&["undo", path]);
        prop_assert_eq!(fs::read(file).unwrap(), original);
    }

    // Different arms can select the same paragraph with different style
    // scopes. Only the matching style in each original paragraph may split.
    #[test]
    fn split_uses_each_arms_original_targets_and_repeated_arms_only_once(
        classes in prop::collection::vec(any::<bool>(), 1..14),
        marker in "[a-zé字]{1,8}",
        repeat_arm in any::<bool>(),
        reverse in any::<bool>(),
        tracked in any::<bool>(),
    ) {
        let env = session(tracked);
        let mut body = String::new();
        for &section in &classes {
            let layout = if section { "Section" } else { "Standard" };
            body.push_str(&format!("\\begin_layout {layout}\n\\emph on\n{marker}A\n\\emph default\n\\series bold\n{marker}B\n\\series default\n{marker}C\n\\end_layout\n"));
        }
        let file = env.write_lyx("multi-scope.lyx", &body, "");
        let path = path_arg(&file);
        let before = fs::read(&file).unwrap();
        let mut arms = vec![
            "layout[Section]:property(series=bold)",
            "layout[Standard]:property(emph)",
        ];
        if reverse {
            arms.reverse();
        }
        if repeat_arm {
            arms.push(arms[0]);
        }
        let result = env.run(&[
            "insert",
            path,
            &arms.join(","),
            "split-after",
            &marker,
            "--text",
            "NEW",
        ]);
        prop_assert_eq!(
            result["inserted_blocks"].as_u64(),
            Some(classes.len() as u64),
            "{}",
            result
        );
        let saved = fs::read_to_string(&file).unwrap();
        let paragraphs: Vec<_> = saved
            .split("\\begin_layout ")
            .skip(1)
            .map(|p| {
                p.lines()
                    .skip(1)
                    .take_while(|line| *line != "\\end_layout")
                    .filter(|line| !line.starts_with('\\'))
                    .collect::<String>()
            })
            .collect();
        prop_assert_eq!(paragraphs.len(), classes.len());
        for (actual, section) in paragraphs.iter().zip(classes) {
            let (first, second) = if section { ("", "NEW") } else { ("NEW", "") };
            prop_assert_eq!(
                actual,
                &format!("{marker}{first}A{marker}{second}B{marker}C")
            );
        }
        env.run(&["undo", path]);
        prop_assert_eq!(fs::read(&file).unwrap(), before);
    }

    // D19/31/60/61. Unknown raw insets are extensions. Unknown inline
    // directives are errors when a schema is available.
    #[test]
    fn raw_insets_warn_once_but_invalid_properties_reject_the_entire_batch(
        key in "future[a-z]{2,8}",
        subtype in any::<bool>(),
        position in prop::sample::select(vec!["append", "prepend"]),
        outside in any::<bool>(),
        count in 2..6usize,
        tracked in any::<bool>(),
    ) {
        let env = session(tracked);
        fs::write(env.home.path().join(".lq/config.json"),json!({
            "layoutsDir":env.work.path(),"trackChanges":tracked,"authorName":"Alice","refresh":"none"
        }).to_string()).unwrap();
        env.write_file("testclass.layout", "Format 111\nStyle Standard\nEnd\n");
        let body = "\\begin_layout Standard\nKeep\n\\end_layout\n".repeat(count);
        let file = env.write_lyx("rules.lyx", &body, "\\textclass testclass\n");
        let path = path_arg(&file);
        let before = fs::read(&file).unwrap();
        let kind = if subtype {
            format!("CommandInset {key}")
        } else {
            format!("{key} name")
        };
        let mut snippet = format!("\\begin_inset {kind}\narg data\n\\end_inset\n");
        if !outside {
            snippet = format!(
                "\\begin_inset Foot\nstatus open\n\n\\begin_layout Plain Layout\n{snippet}\\end_layout\n\n\\end_inset\n"
            );
        }
        let raw = env.write_file("payload.raw", &format!("{snippet}\\{key} on\n"));
        let args = [
            "insert",
            path,
            "layout",
            position,
            "--raw-file",
            path_arg(&raw),
        ];
        let rejected = env.run(&args);
        prop_assert_eq!(&rejected["code"], "INVALID_PROPERTY", "{}", rejected);
        prop_assert!(rejected["message"].as_str().unwrap().contains(&key));
        prop_assert!(crate::common::json_warnings(&rejected).is_empty());
        prop_assert_eq!(&fs::read(&file).unwrap(), &before);
        fs::write(&raw, &snippet).unwrap();
        let inserted = crate::common::run_cli_with(&args, &env.home, env.work.path());
        prop_assert_eq!(inserted.code, 0, "{}", inserted.stdout);
        prop_assert!(inserted.stderr.is_empty());
        let output = crate::common::json_stdout(&inserted);
        let warnings = crate::common::json_warnings(&output);
        prop_assert_eq!(
            warnings.iter().filter(|w| w.contains(&key)).count(),
            1,
            "{:?}",
            warnings
        );
        prop_assert_eq!(
            warnings
                .iter()
                .filter(|w| w.contains(&format!("matches {count} nodes")))
                .count(),
            1
        );
        let saved = fs::read_to_string(&file).unwrap();
        prop_assert_eq!(saved.matches(&snippet).count(), count);
        prop_assert_eq!(saved.matches("Keep").count(), count);
        env.run(&["undo", path]);
        prop_assert_eq!(fs::read(file).unwrap(), before);
    }
}
