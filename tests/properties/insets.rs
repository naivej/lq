use super::*;
use crate::common::json_warnings;
use lq::{parse, query, serialize};
use proptest::prelude::*;

const AUTHORS: &str = "\\author 1 \"Alice\"\n\\author 2 \"Bob\"\n";

fn reference(key: &str) -> String {
    format!("\\begin_inset CommandInset ref\nLatexCommand ref\nreference \"{key}\"\n\\end_inset\n")
}

fn marker_before<'a>(saved: &'a str, needle: &str) -> &'a str {
    saved
        .split_once(&format!("\n{needle}"))
        .unwrap()
        .0
        .lines()
        .rev()
        .find(|s| s.starts_with("\\change_"))
        .unwrap_or("\\change_unchanged")
}

proptest! {
    #![proptest_config(crate::common::property_cases(12))]

    // DL39/40, DL101/110 and v0.9.1. An inset's status line controls
    // its disclosure, never the availability of prose inside its parent.
    #[test]
    fn excerpts_expose_inline_values_but_keep_note_and_float_contents_local(
        key in "[a-zA-Z字é]{1,8}",
        n in 1..5usize,
        open in any::<bool>(),
        windows in any::<bool>(),
    ) {
        let env = MutationSession::new();
        let keys = (0..n)
            .map(|i| format!("{key}{i}"))
            .collect::<Vec<_>>()
            .join(",");
        let label = format!("sec:{key}");
        let file_name = format!("Help/clipart/{key}.png");
        let cell = format!("first {key}");
        let caption = format!("caption {key}");
        let mut sample = SAMPLE
            .replace("key1,key2", &keys)
            .replace("sec:sample", &label)
            .replace("Help/clipart/reference.png", &file_name)
            .replace("First cell", &cell)
            .replace("Hidden caption", &caption)
            .replace("Footnote shared.", &format!("foot {key}"))
            .replace(
                "status collapsed",
                if open {
                    "status open"
                } else {
                    "status collapsed"
                },
            );
        if windows {
            sample = sample.replace('\n', "\r\n");
        }
        let file = env.write_file("excerpt.lyx", &sample);
        let path = path_arg(&file);
        let body = read(&env, path, "body");
        for value in [
            format!("inset[CommandInset citation] ({keys})"),
            format!("inset[CommandInset ref] ({label})"),
            format!("inset[CommandInset label] ({label})"),
            format!("inset[Graphics] ({file_name})"),
            format!(
                "inset[Tabular] ({cell}\nCell paragraph inset[CommandInset ref] ({label}) | Second cell)"
            ),
        ] {
            prop_assert!(body.contains(&value), "missing {} in {}", value, body);
        }
        for hidden in [
            &caption,
            &format!("foot {key}"),
            "status open",
            "status collapsed",
            "<lyxtabular",
            "Floated cell",
        ] {
            prop_assert!(!body.contains(hidden), "unexpected {} in {}", hidden, body);
        }
        prop_assert_eq!(
            read(&env, path, "inset[Foot]"),
            format!("inset[Foot] layout[Plain Layout] foot {key}\n")
        );
        let direct = read(&env, path, "inset[Float table] layout[Plain Layout]:first");
        prop_assert!(direct.contains(&caption));
        prop_assert!(read(&env, path, "inset[ERT]").contains("status open"));
    }

    #[test]
    fn prose_edits_cannot_bridge_an_inset_or_enter_a_hidden_child_by_accident(
        word in "[a-zé]{1,10}",
        shape in 0..6usize,
        tracked in any::<bool>(),
        open in any::<bool>(),
        split in any::<bool>(),
    ) {
        let env =
            MutationSession::with_config(json!({"authorName": "Alice", "trackChanges": tracked}));
        let left = format!("L{word}");
        let right = format!("R{word}");
        let sample = SAMPLE
            .replace("Base\n", &format!("{left}\n"))
            .replace("Tail\n", &format!("{right}\n"))
            .replace("First cell", &left)
            .replace("Cell paragraph", &right)
            .replace("Footnote shared.", &format!("Private{word}"))
            .replace("Floated cell", &format!("Float{word}"))
            .replace(
                "status collapsed",
                if open {
                    "status open"
                } else {
                    "status collapsed"
                },
            );
        let file = env.write_file("boundary.lyx", &sample);
        let path = path_arg(&file);
        let needle = [
            format!("{left}Script"),
            format!("prose{right}"),
            format!("{left}{right}"),
            format!("Private{word}"),
            format!("Float{word}"),
            "sec:sample".to_owned(),
        ][shape]
            .clone();
        let result = if split {
            env.run(&[
                "insert",
                path,
                HOST,
                "split-after",
                &needle,
                "--text",
                "extra",
            ])
        } else {
            env.run(&["set", path, HOST, "new", "--find", &needle])
        };
        prop_assert_eq!(
            result["code"].as_str(),
            Some(if split { "SPLIT_NO_MATCH" } else { "NO_MATCH" }),
            "{}",
            result
        );
        prop_assert_eq!(fs::read_to_string(file).unwrap(), sample);
    }

    // DL88/98 and the later plain-set placement regression. The unchanged
    // prefix/suffix anchor the insets. Ambiguous placements retain order.
    #[test]
    fn default_set_keeps_insets_current_and_warns_only_for_ambiguous_placements(
        n in 1..6usize,
        shape in 0..4usize,
        tracked in any::<bool>(),
        word in "[a-eé]{1,12}",
    ) {
        let env =
            MutationSession::with_config(json!({"authorName": "Alice", "trackChanges": tracked}));
        let mut layout = String::from("\\begin_layout Standard\n");
        let mut old = String::new();
        for i in 0..n {
            let chunk = format!("{word}{i}");
            old.push_str(&chunk);
            layout.push_str(&format!("{chunk}\n{}", reference(&format!("key:{i}"))));
        }
        layout.push_str("tail.\n\\end_layout\n");
        let file = env.write_lyx("move.lyx", &layout, AUTHORS);
        let path = path_arg(&file);
        let before = fs::read(&file).unwrap();
        let replacement = match shape {
            0 => format!("{old}NEW."),
            1 => format!("NEW{old}tail."),
            2 => format!("{old}tail. NEW"),
            _ => "NEW.".into(),
        };
        let result = env.run(&["set", path, HOST, &replacement]);
        prop_assert_eq!(result["modified_nodes"].as_u64(), Some(1), "{}", result);
        let saved = fs::read_to_string(&file).unwrap();
        let doc = parse(&saved, true).unwrap();
        prop_assert_eq!(serialize(&doc), saved.clone());
        prop_assert_eq!(
            query(&doc, "inset[CommandInset ref]:change(current)")
                .unwrap()
                .len(),
            n,
            "{}",
            saved
        );
        let marks = (0..n)
            .map(|i| saved.find(&format!("reference \"key:{i}\"")).unwrap())
            .collect::<Vec<_>>();
        prop_assert!(marks.windows(2).all(|p| p[0] < p[1]));
        let new = saved.find("NEW").unwrap();
        if shape == 0 || shape == 2 {
            prop_assert!(marks[n - 1] < new, "{}", saved);
        } else {
            prop_assert!(new < marks[0], "{}", saved);
        }
        let warnings = json_warnings(&result).join("\n");
        prop_assert_eq!(
            warnings.contains(&format!("Moved {n} inset")),
            shape == 3,
            "{}",
            warnings
        );
        let undo = env.run(&["undo", path]);
        prop_assert_eq!(undo["method"].as_str(), Some("snapshot"));
        prop_assert_eq!(fs::read(file).unwrap(), before);
    }

    // DL98/106. Count the inset at the boundary as its own item, even
    // when replacing the last character of an earlier reviewer's run.
    #[test]
    fn find_at_the_end_of_a_run_preserves_the_following_insets_reviewer(
        kind in 0..6usize,
        region in 0..3usize,
        direct in any::<bool>(),
        word in "[a-z字🙂]{1,12}",
        time in 1..i32::MAX,
        continuation in any::<bool>(),
    ) {
        let env = MutationSession::tracked("Alice");
        let inset = match kind {
            0 => reference("fig:old"),
            1 => "\\begin_inset CommandInset label\nLatexCommand label\nname \"fig:old\"\n\\end_inset\n".to_owned(),
            2 => "\\begin_inset CommandInset citation\nLatexCommand cite\nkey \"Alpha\"\n\\end_inset\n".to_owned(),
            3 => "\\begin_inset Note Note\nstatus collapsed\n\\begin_layout Plain Layout\nnote\n\\end_layout\n\\end_inset\n".to_owned(),
            4 => "\\begin_inset Quotes erd\n\\end_inset\n".to_owned(),
            _ => "\\begin_inset Formula $x$\n\\end_inset\n".to_owned(),
        };
        let marker = match region {
            0 => "\\change_unchanged".to_owned(),
            1 => format!("\\change_inserted 2 {time}"),
            _ => format!("\\change_deleted 2 {time}"),
        };
        let suffix = if continuation { "continuation\n" } else { "" };
        let body = format!(
            "\\begin_layout Standard\n{marker}\nOLD{word}\n{inset}{suffix}\\change_unchanged\nfinish\n\\end_layout\n"
        );
        let file = env.write_lyx("boundary-review.lyx", &body, AUTHORS);
        let original = fs::read(&file).unwrap();
        let path = path_arg(&file);
        let target = if direct {
            "layout[Standard] text:first"
        } else {
            HOST
        };
        let selector = format!(
            "{target}:change({})",
            ["current", "inserted", "deleted"][region]
        );
        let result = env.run(&[
            "set",
            path,
            &selector,
            "NEW",
            "--find",
            &format!("OLD{word}"),
        ]);
        prop_assert_eq!(result["modified_nodes"].as_u64(), Some(1), "{}", result);
        let saved = fs::read_to_string(&file).unwrap();
        prop_assert!(saved.contains(&inset), "{}", saved);
        prop_assert_eq!(marker_before(&saved, &inset), marker.as_str(), "{}", saved);
        prop_assert!(
            marker_before(&saved, "NEW").starts_with("\\change_inserted 1 "),
            "{}",
            saved
        );
        if region == 2 {
            prop_assert_eq!(
                marker_before(&saved, &format!("OLD{word}")),
                marker.as_str()
            );
        }
        if continuation {
            prop_assert_eq!(marker_before(&saved, "continuation"), marker.as_str());
        }
        prop_assert_eq!(marker_before(&saved, "finish"), "\\change_unchanged");
        env.run(&["undo", path]);
        prop_assert_eq!(fs::read(file).unwrap(), original);
    }

    // DL103/123. --replace-all deliberately removes inset content. Keep
    // reviewable deletions and their author, including shared closers.
    #[test]
    fn replace_all_preserves_existing_reviews_but_consumes_own_insertions(
        tracked in any::<bool>(),
        shared in any::<bool>(),
        ts in 1..i32::MAX,
        text in "[a-zé字]{1,9}",
        n in 1..5usize,
        tail in prop::sample::select(vec![
            "",
            "\\change_inserted 2 42\n",
            "\\change_deleted 2 42\n",
        ]),
    ) {
        let env =
            MutationSession::with_config(json!({"authorName": "Alice", "trackChanges": tracked}));
        let reset = if shared { "" } else { "\\change_unchanged\n" };
        let insets = (0..n)
            .map(|i| reference(&format!("fig:{i}")))
            .collect::<String>();
        let body = format!(
            "\\begin_layout Standard\n\\change_deleted 2 {ts}\nrejected\n{reset}\\change_inserted 1 24\npending\n{reset}\\change_inserted 2 36\nforeign\n\\change_unchanged\noriginal\n{insets}{tail}\\end_layout\n\\begin_layout Section\nnext\n\\end_layout\n"
        );
        let file = env.write_lyx("replace.lyx", &body, AUTHORS);
        let before = fs::read(&file).unwrap();
        let path = path_arg(&file);
        let replacement = format!("NEW{text}");
        let result = env.run(&["set", path, HOST, &replacement, "--replace-all"]);
        prop_assert_eq!(result["modified_nodes"].as_u64(), Some(1), "{}", result);
        let saved = fs::read_to_string(&file).unwrap();
        prop_assert!(!saved.lines().any(|line| line == "pending"), "{}", saved);
        let doc = parse(&saved, true).unwrap();
        prop_assert_eq!(serialize(&doc), saved.clone());
        prop_assert_eq!(
            query(&doc, "inset[CommandInset ref]:change(deleted)")
                .unwrap()
                .len(),
            if tracked { n } else { 0 }
        );
        if tracked {
            prop_assert_eq!(
                marker_before(&saved, "rejected"),
                format!("\\change_deleted 2 {ts}")
            );
            for old in ["foreign", "original", "reference \"fig:0\""] {
                prop_assert!(
                    marker_before(&saved, old).starts_with("\\change_deleted 1 "),
                    "{}",
                    saved
                );
            }
            prop_assert!(marker_before(&saved, &replacement).starts_with("\\change_inserted 1 "));
            let end = marker_before(&saved, "\\end_layout");
            prop_assert_eq!(
                end,
                if tail.is_empty() {
                    "\\change_unchanged"
                } else {
                    tail.trim_end()
                },
                "{}",
                saved
            );
        } else {
            prop_assert!(query(&doc, "inset").unwrap().is_empty());
            prop_assert!(!saved.contains("\\change_"));
            prop_assert_eq!(
                read(&env, path, HOST),
                format!("layout[Standard] {replacement}\n")
            );
        }
        env.run(&["undo", path]);
        prop_assert_eq!(fs::read(file).unwrap(), before);
    }

    #[test]
    fn reference_excerpts_are_consistent_in_read_edits_and_snapshot_undo(
        key in "[a-z字🙂É0-9]{1,65}",
        op in 0..3usize,
    ) {
        let env = MutationSession::new();
        let body = format!(
            "\\begin_layout Standard\nstart\n{}\\end_layout\n",
            reference(&key)
        );
        let file = env.write_lyx("ref.lyx", &body, "");
        let path = path_arg(&file);
        let before = fs::read(&file).unwrap();
        let expected = format!("inset[CommandInset ref] ({key})");
        prop_assert!(read(&env, path, HOST).contains(&expected));
        let edit = match op {
            0 => env.run(&["set", path, HOST, "begin", "--find", "start"]),
            1 => env.run(&["insert", path, HOST, "split-after", "start", "--text", "!"]),
            _ => env.run(&["delete", path, HOST]),
        };
        let excerpt = |lead: &str, limit: usize| {
            let mut text = format!("{lead} {expected}");
            if text.len() > limit {
                while text.len() > limit {
                    text.pop();
                }
                text.push_str("...");
            }
            text
        };
        let edited = excerpt(["begin", "start!", "start"][op], 80);
        prop_assert_eq!(
            edit["changes"][0]["text"].as_str(),
            Some(edited.as_str()),
            "{}",
            edit
        );
        let undo = env.run(&["undo", path]);
        let label = undo["changes"][0]["label"].as_str().unwrap();
        prop_assert!(
            label.ends_with(&format!("\"{}\"", excerpt("start", 60))),
            "{}",
            undo
        );
        prop_assert_eq!(fs::read(&file).unwrap(), before);
    }

    // DL111. A union containing a comment, a preamble or a status line
    // must fail as one unit, even if the body selector was valid.
    #[test]
    fn tracking_never_introduces_review_markers_outside_layout_text(
        selector in prop::sample::select(vec![
            "preamble",
            "preamble text",
            "text:first",
            "inset[Foot] text",
            "inset[CommandInset ref] text",
        ]),
        key in "[a-z]{2,12}",
        first in any::<bool>(),
        status in prop::sample::select(vec!["collapsed", "open"]),
        action in 0..3usize,
    ) {
        let env = MutationSession::tracked("Alice");
        let header = format!(
            "{AUTHORS}\\language english\n\\begin_preamble\n\\usepackage{{{key}}}\n\\end_preamble\n"
        );
        let body = format!(
            "\\begin_layout Standard\n{key}\n{}\\begin_inset Foot\nstatus {status}\n\\begin_layout Plain Layout\nnote\n\\end_layout\n\\end_inset\n\\end_layout\n",
            reference(&key)
        );
        let file = env.write_lyx("mixed.lyx", &body, &header);
        let path = path_arg(&file);
        let before = fs::read_to_string(&file).unwrap();
        let group = if first {
            format!("{selector},{HOST}")
        } else {
            format!("{HOST},{selector}")
        };
        let rejected = match action {
            0 => env.run(&["delete", path, &group]),
            1 => env.run(&["set", path, &group, "new"]),
            _ => env.run(&["set", path, &group, "new", "--find", &key]),
        };
        prop_assert_eq!(
            rejected["code"].as_str(),
            Some("TRACKING_ERROR"),
            "{}",
            rejected
        );
        prop_assert_eq!(fs::read_to_string(&file).unwrap(), before.clone());

        let ok = env.run(&[
            "set",
            path,
            "header property[language]",
            "british",
            "--find",
            "english",
        ]);
        prop_assert_eq!(ok["modified_nodes"].as_u64(), Some(1), "{}", ok);
        prop_assert_eq!(
            fs::read_to_string(&file).unwrap(),
            before.replace("\\language english", "\\language british")
        );
        env.run(&["undo", path]);
        prop_assert_eq!(fs::read_to_string(&file).unwrap(), before.clone());

        let env = MutationSession::new();
        let plain = env.write_file("plain.lyx", &before);
        let ok = env.run(&[
            "set",
            path_arg(&plain),
            "preamble",
            "{Updated}",
            "--find",
            &format!("{{{key}}}"),
        ]);
        prop_assert_eq!(ok["modified_nodes"].as_u64(), Some(1), "{}", ok);
        prop_assert_eq!(
            fs::read_to_string(plain).unwrap(),
            before.replace(&format!("{{{key}}}"), "{Updated}")
        );
    }

    #[test]
    fn metadata_find_stays_on_one_line_and_requires_tracking_off(
        key in "[a-zé]{1,15}",
        target in prop::sample::select(vec!["ref", "citation", "label"]),
    ) {
        let (command, field) = match target {
            "citation" => ("cite", "key"),
            "label" => ("label", "name"),
            _ => ("ref", "reference"),
        };
        let body = format!(
            "\\begin_layout Standard\n{key}\n\\begin_inset CommandInset {target}\nLatexCommand {command}\n{field} \"OLD{key}\"\n\\end_inset\n\\end_layout\n"
        );
        let selector = format!("inset[CommandInset {target}]");
        for tracked in [false, true] {
            let env =
                MutationSession::with_config(json!({"authorName":"Alice", "trackChanges":tracked}));
            let file = env.write_lyx("value.lyx", &body, AUTHORS);
            let path = path_arg(&file);
            let before = fs::read_to_string(&file).unwrap();
            let rejected = env.run(&["set", path, &selector, "new"]);
            prop_assert_eq!(
                rejected["code"].as_str(),
                Some(if tracked {
                    "TRACKING_ERROR"
                } else {
                    "INVALID_CONTEXT"
                })
            );
            prop_assert_eq!(fs::read_to_string(&file).unwrap(), before.clone());
            let edit = env.run(&["set", path, &selector, "NEW", "--find", "OLD"]);
            if tracked {
                prop_assert_eq!(edit["code"].as_str(), Some("TRACKING_ERROR"));
                prop_assert_eq!(fs::read_to_string(file).unwrap(), before);
            } else {
                prop_assert_eq!(edit["modified_nodes"].as_u64(), Some(1), "{}", edit);
                prop_assert_eq!(
                    fs::read_to_string(&file).unwrap(),
                    before.replace("\"OLD", "\"NEW")
                );
                env.run(&["undo", path]);
                prop_assert_eq!(fs::read_to_string(file).unwrap(), before);
            }
        }
    }

    // A line of inset metadata, raw TeX or preamble data is not a
    // continuation of the next line. A match must fit one physical line.
    #[test]
    fn replacing_across_adjacent_parameter_lines_never_fuses_them(
        text in "[a-z字é]{1,10}",
        kind in 0..4usize,
    ) {
        let env = MutationSession::new();
        let (selector, opening, first, second) = match kind {
            0 => (
                "inset[CommandInset ref]",
                "CommandInset ref",
                "LatexCommand ref",
                "reference \"key\"",
            ),
            1 => ("inset[Formula]", "Formula", "a+b", "=c"),
            2 => ("inset[ERT]", "ERT", "alpha", "beta"),
            _ => ("preamble", "", "left", "right"),
        };
        let payload = format!("{first}\n{second}\n");
        let (body, header) = if kind == 3 {
            (
                "\\begin_layout Standard\nx\n\\end_layout\n".to_owned(),
                format!("\\begin_preamble\n{payload}\\end_preamble\n"),
            )
        } else {
            (
                format!(
                    "\\begin_layout Standard\n\\begin_inset {opening}\n{payload}\\end_inset\n\\end_layout\n"
                ),
                String::new(),
            )
        };
        let file = env.write_lyx("lines.lyx", &body, &header);
        let path = path_arg(&file);
        let before = fs::read_to_string(&file).unwrap();
        let split = env.run(&[
            "set",
            path,
            selector,
            &text,
            "--find",
            &format!("{first}{second}"),
        ]);
        prop_assert_eq!(split["code"].as_str(), Some("NO_MATCH"), "{}", split);
        prop_assert_eq!(fs::read_to_string(&file).unwrap(), before.clone());
        let joined = env.run(&["set", path, selector, &text, "--find", second]);
        prop_assert_eq!(joined["modified_nodes"].as_u64(), Some(1), "{}", joined);
        prop_assert_eq!(
            fs::read_to_string(&file).unwrap(),
            before.replace(&payload, &format!("{first}\n{text}\n"))
        );
        env.run(&["undo", path]);
        prop_assert_eq!(fs::read_to_string(&file).unwrap(), before);
    }

    // In official LyX 2.5.0, a raw line starting with "\emph on\path"
    // disappears on export. The two \backslash directives yield both
    // literal backslashes and the words between them.
    #[test]
    fn prose_arguments_stay_literal_in_the_saved_document_and_replay(
        tracked in any::<bool>(),
        operation in 0..8usize,
        special in prop::sample::select(vec![
            "emph on",
            "end_layout",
            "begin_inset Note Note",
            "change_deleted 2 12",
            "backslash",
            "path",
            "",
        ]),
        tail in "[A-Za-z字é]{1,8}",
        copies in 1..5usize,
    ) {
        let env = MutationSession::with_config(
            json!({"authorName":"Alice","trackChanges":tracked,"sourceLines":true}),
        );
        let value = format!("\\{special}{}{tail}\\", "\\".repeat(copies));
        let body = "\\begin_layout Standard\nREMOVE\n\\end_layout\n\\begin_layout Standard\nKEEP\n\\end_layout\n";
        let file = env.write_lyx("literal.lyx", body, AUTHORS);
        let path = path_arg(&file);
        let before = fs::read(&file).unwrap();
        let target = "layout[Standard]:first";
        let text = "layout[Standard]:first text";
        let op = match operation {
            0 => vec![
                "insert", path, target, "after", "--layout", "Standard", "--text", &value,
            ],
            1 => vec!["insert", path, target, "append", "--footnote", &value],
            2 => vec![
                "insert",
                path,
                target,
                "split-after",
                "REMOVE",
                "--text",
                &value,
            ],
            3 => vec!["set", path, target, &value],
            4 => vec!["set", path, target, &value, "--find", "REMOVE"],
            5 => vec!["set", path, target, &value, "--replace-all"],
            6 => vec!["set", path, text, &value],
            _ => vec!["set", path, text, &value, "--find", "REMOVE"],
        };
        let edit = env.run(&op);
        prop_assert!(edit.get("code").is_none(), "{}", edit);
        let saved = fs::read_to_string(&file).unwrap();
        prop_assert_eq!(
            saved.lines().filter(|s| *s == "\\backslash").count(),
            copies + 2,
            "{}",
            saved
        );
        let doc = parse(&saved, false).unwrap();
        prop_assert_eq!(
            query(&doc, "layout[Standard]").unwrap().len(),
            if operation == 0 { 3 } else { 2 }
        );
        prop_assert_eq!(
            read(&env, path, "layout[Standard]:last"),
            "layout[Standard] KEEP\n"
        );
        let selected = [
            "layout[Standard]:nth-match(2)",
            "inset[Foot] layout[Plain Layout]",
        ]
        .get(operation)
        .copied()
        .unwrap_or(target);
        let restored = read(&env, path, selected);
        prop_assert!(
            restored.contains(&value),
            "{} in {}\n{}",
            value,
            restored,
            saved
        );
        if tracked && operation != 1 {
            let replay = env.run(&["undo", path, selected, &value]);
            prop_assert_eq!(
                replay["undone_changes"].as_u64(),
                Some(1),
                "{}\n{}",
                replay,
                saved
            );
            let after = fs::read_to_string(&file).unwrap();
            prop_assert!(!after.contains("\n\\backslash\n"), "{}", after);
            prop_assert!(after.contains("\nKEEP\n"));
            env.run(&["undo", path]);
            prop_assert_eq!(fs::read_to_string(&file).unwrap(), saved);
        } else {
            env.run(&["undo", path]);
            prop_assert_eq!(fs::read(&file).unwrap(), before);
        }
    }

    #[test]
    fn literal_backslashes_are_part_of_search_split_and_replacement_offsets(
        left in "[A-F字é]{2,10}",
        right in "[g-z🙂]{2,10}",
        tracked in any::<bool>(),
        split in any::<bool>(),
        full in any::<bool>(),
    ) {
        let env =
            MutationSession::with_config(json!({"authorName":"Alice","trackChanges":tracked}));
        let original =
            format!("\\begin_layout Standard\n{left}\n\\backslash\n{right}\n\\end_layout\n");
        let file = env.write_lyx("slash.lyx", &original, AUTHORS);
        let path = path_arg(&file);
        let before = fs::read(&file).unwrap();
        let joined = format!("{left}{right}");
        let text = format!("{left}\\{right}");
        let doc = parse(&fs::read_to_string(&file).unwrap(), false).unwrap();
        prop_assert_eq!(
            query(&doc, &format!("layout:contains('{text}')"))
                .unwrap()
                .len(),
            1
        );
        prop_assert_eq!(
            query(&doc, &format!("layout:contains('{joined}')"))
                .unwrap()
                .len(),
            0
        );
        let rejected = env.run(&["set", path, "layout", "wrong", "--find", &joined]);
        prop_assert_eq!(rejected["code"].as_str(), Some("NO_MATCH"), "{}", rejected);
        prop_assert_eq!(fs::read(&file).unwrap(), before.clone());
        let edit = if split {
            env.run(&[
                "insert",
                path,
                "layout",
                "split-after",
                &format!("{left}\\"),
                "--text",
                "MORE",
            ])
        } else if full {
            env.run(&["set", path, "layout", "MORE"])
        } else {
            env.run(&["set", path, "layout", "MORE", "--find", &text])
        };
        prop_assert!(edit.get("code").is_none(), "{}", edit);
        let saved = fs::read_to_string(&file).unwrap();
        let actual = read(&env, path, "layout");
        if split {
            let middle = if tracked {
                "\\change_inserted{MORE}"
            } else {
                "MORE"
            };
            prop_assert!(
                actual.contains(&format!("{left}\\{middle}{right}")),
                "{}\n{}",
                actual,
                saved
            );
        } else if tracked {
            prop_assert!(
                actual.contains(&format!("\\change_deleted{{{text}}}")),
                "{}\n{}",
                actual,
                saved
            );
            prop_assert!(
                actual.contains("\\change_inserted{MORE}"),
                "{}\n{}",
                actual,
                saved
            );
        } else {
            prop_assert_eq!(actual, "layout[Standard] MORE\n", "{}", saved);
        }
        env.run(&["undo", path]);
        prop_assert_eq!(fs::read(&file).unwrap(), before);
    }

    #[test]
    fn a_backslash_only_paragraph_has_a_style_and_a_review_state(
        count in 1..9usize,
        pending in any::<bool>(),
        style in prop::sample::select(vec!["series bold", "emph on", "shape italic"]),
    ) {
        let env = MutationSession::tracked("Alice");
        let key = style.split_whitespace().next().unwrap();
        let text = "\\".repeat(count);
        let parts = "\\backslash\n".repeat(count);
        let (start, end) = if pending {
            ("\\change_inserted 1 123\n", "\\change_unchanged\n")
        } else {
            ("", "")
        };
        let body = format!(
            "\\begin_layout Standard\n\\{style}\n{start}{parts}{end}\\{key} default\n\\end_layout\n"
        );
        let file = env.write_lyx("only.lyx", &body, AUTHORS);
        let path = path_arg(&file);
        let before = fs::read(&file).unwrap();
        let region = if pending { "inserted" } else { "current" };
        let selector = format!("layout:property({key}):change({region})");
        let doc = parse(&fs::read_to_string(&file).unwrap(), false).unwrap();
        prop_assert_eq!(query(&doc, &selector).unwrap().len(), 1);
        let edit = env.run(&["delete", path, &selector]);
        prop_assert_eq!(edit["tracked_deleted_nodes"].as_u64(), Some(1), "{}", edit);
        let saved = fs::read_to_string(&file).unwrap();
        if pending {
            prop_assert!(!saved.contains("\\backslash"), "{}", saved);
        } else {
            prop_assert!(
                read(&env, path, "layout").contains(&format!("\\change_deleted{{{text}}}")),
                "{}",
                saved
            );
        }
        env.run(&["undo", path]);
        prop_assert_eq!(fs::read(file).unwrap(), before);
    }

    // DL99. The selected layout is unrelated. Suggest expansion of a
    // hidden scope only when every saved occurrence needs that expansion.
    #[test]
    fn no_match_distinguishes_absent_visible_and_hidden_styled_phrases(
        phrase in "Q[a-zλ字]{1,12}",
        owners in prop::collection::vec(0..4usize, 0..8),
        tracked in any::<bool>(),
        note in prop::sample::select(vec!["Note", "Comment"]),
        invert in any::<bool>(),
    ) {
        let env =
            MutationSession::with_config(json!({"authorName":"Alice","trackChanges":tracked}));
        let header = format!(
            "\\branch Draft\n\\selected {}\n\\end_branch\n",
            u8::from(invert)
        );
        let mut body = String::from("\\begin_layout Standard\nSelected\n\\end_layout\n");
        let wrap = |kind: &str, params: &str, text: &str| {
            format!(
                "\\begin_inset {kind}\n{params}status open\n\\begin_layout Plain Layout\n{text}\n\\end_layout\n\\end_inset\n"
            )
        };
        for &kind in &owners {
            let mut text = format!("Q\n\\emph on\n{}\n\\emph default\n", &phrase[1..]);
            if kind & 1 != 0 {
                text = wrap(&format!("Note {note}"), "", &text);
            }
            if kind & 2 != 0 {
                text = wrap(
                    "Branch Draft",
                    &format!("inverted {}\n", u8::from(invert)),
                    &text,
                );
            }
            body.push_str(&format!("\\begin_layout Standard\n{text}\\end_layout\n"));
        }
        let file = env.write_lyx("hidden.lyx", &body, &header);
        let path = path_arg(&file);
        let before = fs::read(&file).unwrap();
        let target = "layout[Standard]:first";
        for (args, code) in [
            (
                vec!["set", path, target, "updated", "--find", &phrase],
                "NO_MATCH",
            ),
            (
                vec![
                    "insert",
                    path,
                    target,
                    "split-after",
                    &phrase,
                    "--text",
                    "!",
                ],
                "SPLIT_NO_MATCH",
            ),
        ] {
            let result = env.run(&args);
            prop_assert_eq!(&result["code"], code, "{}", result);
            let msg = result["message"].as_str().unwrap();
            let hidden = !owners.contains(&0);
            prop_assert_eq!(
                msg.contains(":note"),
                hidden && owners.iter().any(|k| k & 1 != 0),
                "{}",
                msg
            );
            prop_assert_eq!(
                msg.contains("inset[Branch"),
                hidden && owners.iter().any(|k| k & 2 != 0),
                "{}",
                msg
            );
            prop_assert!(json_warnings(&result).is_empty());
            prop_assert_eq!(&fs::read(&file).unwrap(), &before);
        }
    }
}
