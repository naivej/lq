use crate::common::{MutationSession, path_arg};
use lq::{parse, query};
use proptest::prelude::*;
use serde_json::{Value, json};
use std::fs;

proptest! {
    #![proptest_config(crate::common::property_cases(16))]

    #[test]
    fn literal_hits_round_trip_across_styles_deletions_and_line_endings(
        rows in prop::collection::vec(("[a-z🙂é漢]{0,10}", 0..5usize), 1..7),
        needle in prop::sample::select(vec!["[β]", "(3)", "--help", "a.*b", "σ🙂é", "-0.3"]),
        split in any::<usize>(),
        crlf in any::<bool>(),
        with_lines in any::<bool>(),
    ) {
        let env = MutationSession::with_config(json!({"sourceLines": with_lines}));
        let split = needle
            .char_indices()
            .nth(split % needle.chars().count())
            .unwrap()
            .0;
        let (before, after) = needle.split_at(split);
        let mut body = String::new();
        let mut expected = Vec::new();
        for (i, (prefix, count)) in rows.iter().enumerate() {
            let first = body.lines().count() + 7;
            body.push_str(&format!("\\begin_layout Standard\n{prefix}:\n"));
            let mut text = format!("{prefix}:");
            let mut hits = Vec::new();
            for _ in 0..*count {
                let first_text = body.lines().count() + 7;
                body.push_str(&format!("{before}\n\\series bold\n\\change_deleted 1 50\n{needle}\n\\change_unchanged\n{after}\n\\series default\n.\n"));
                let start = text.chars().count();
                text.push_str(needle);
                let mut hit = json!({"match":needle, "start":start, "end":text.chars().count()});
                if with_lines {
                    hit["line"] = json!(first_text + if before.is_empty() { 5 } else { 0 });
                }
                hits.push(hit);
                text.push('.');
            }
            body.push_str("\\end_layout\n");
            if hits.is_empty() {
                continue;
            }
            let mut row = json!({"text":text, "at":format!("layout[Standard]:nth-match({})", i + 1), "matches": hits});
            if with_lines {
                row["line"] = json!(first);
            }
            expected.push(row);
        }
        let path = env.write_lyx("styles.lyx", &body, "\\textclass article\n");
        if crlf {
            let saved = fs::read_to_string(&path).unwrap();
            fs::write(&path, saved.replace('\n', "\r\n")).unwrap();
        }
        let file = path_arg(&path);
        let results = json!({"paragraphs":expected, "warnings":[]});
        prop_assert_eq!(env.run(&["find", file, "--", needle]), results.clone());
        prop_assert_eq!(
            env.run(&["find", file, "--regex", "--", &regex::escape(needle)]),
            results
        );
        prop_assert_eq!(
            env.run(&["find", file, "--count", "--", needle])["count"].clone(),
            json!(expected.len())
        );
    }

    #[test]
    fn whole_word_retries_overlaps_and_never_matches_inside_hyphenated_words(
        word in "[a-zéλ]{1,7}",
        prefix in "[🙂漢]{0,7}",
        hyphen in prop::sample::select(vec!["-", "'"]),
        regex in any::<bool>(),
    ) {
        let env = MutationSession::new();
        let pair = format!("{word} {word}");
        let left = format!("{prefix} x{word} ");
        let text = format!("{left}{pair} {word}{hyphen}x x{hyphen}{word} {word}");
        let path = env.write_lyx(
            "words.lyx",
            &format!("\\begin_layout Standard\n{text}\n\\end_layout\n"),
            "",
        );
        let mut args = vec!["find", path_arg(&path), "--word"];
        if regex {
            args.push("--regex");
        }
        args.push(&pair);
        let start = left.chars().count();
        let hits = env.run(&args);
        let expected = json!([{"match":pair, "start":start, "end":start+pair.chars().count()}]);
        prop_assert_eq!(&hits["paragraphs"][0]["matches"], &expected);
        args.pop();
        args.push(&word);
        let singles = env.run(&args);
        prop_assert_eq!(
            singles["paragraphs"][0]["matches"]
                .as_array()
                .unwrap()
                .len(),
            3
        );
    }

    #[test]
    fn scope_union_is_in_file_order_and_only_explicit_arms_expose_hidden_owners(
        rows in prop::collection::vec((any::<bool>(), any::<bool>(), any::<bool>()), 1..12),
        selected in any::<bool>(),
        name in prop::sample::select(vec!["draft", "draft (A)", "part 1"]),
    ) {
        let env = MutationSession::new();
        let header = format!(
            "\\branch {name}\n\\selected {}\n\\end_branch\n",
            u8::from(selected)
        );
        let mut body = String::new();
        let mut visible = Vec::new();
        let mut branches = Vec::new();
        let mut notes = Vec::new();
        for (i, (note, invert, deleted)) in rows.into_iter().enumerate() {
            let kind = if note {
                "Note Comment".into()
            } else {
                format!("Branch {name}")
            };
            let text = format!("hit {i}");
            body.push_str("\\begin_layout Standard\n");
            if deleted {
                body.push_str("\\change_deleted 1 10\n");
            }
            body.push_str(&format!("\\begin_inset {kind}\ninverted {}\n\\begin_layout Plain Layout\n{text}\n\\end_layout\n\\end_inset\n", u8::from(invert)));
            if deleted {
                body.push_str("\\change_unchanged\n");
            }
            body.push_str("\\end_layout\n");
            if deleted {
                continue;
            }
            if note {
                notes.push(text);
            } else {
                if selected != invert {
                    visible.push(text.clone());
                    notes.push(text.clone());
                }
                branches.push(text);
            }
        }
        let path = env.write_lyx("branches.lyx", &body, &header);
        let doc = parse(&fs::read_to_string(&path).unwrap(), false).unwrap();
        let file = path_arg(&path);
        for (scope, expected) in [
            (None, visible),
            (Some("inset[Branch], layout"), branches),
            (
                Some("inset[Note Comment], layout, inset[Note Comment]"),
                notes,
            ),
        ] {
            let mut args = vec!["find", file, "hit"];
            if let Some(scope) = scope {
                args.extend(["--scope", scope]);
            }
            let found = env.run(&args);
            let paragraphs = found["paragraphs"].as_array().unwrap();
            let texts: Vec<_> = paragraphs
                .iter()
                .map(|p| p["text"].as_str().unwrap())
                .collect();
            prop_assert_eq!(texts, expected);
            for row in paragraphs {
                let at = row["at"].as_str().unwrap();
                let targets = query(&doc, at).unwrap();
                prop_assert_eq!(targets.len(), 1, "{}", at);
                let child = doc.node(targets[0]).children[0];
                let lq::NodeKind::Text { text } = &doc.node(child).kind else {
                    panic!("{at}")
                };
                prop_assert_eq!(&row["text"], &Value::from(text.as_str()));
            }
            args.push("--count");
            prop_assert_eq!(
                env.run(&args)["count"].as_u64(),
                Some(paragraphs.len() as u64)
            );
        }
    }

    #[test]
    fn only_accepted_runs_and_ert_lines_count_once_per_owner(
        parts in prop::collection::vec((0..11u8, any::<bool>(), any::<bool>()), 1..18),
        pattern in prop::sample::select(vec![
            "a",
            "ab",
            "A…b",
            "a\\.b",
            "a b",
            "a\"b",
            r"a\\b",
            r"(?s)a.*b",
            r"^ab$",
            "a\nb",
            r"\p{L}+",
            "absent",
            "^",
        ]),
        word in any::<bool>(),
        folded in any::<bool>(),
        crlf in any::<bool>(),
    ) {
        let env = MutationSession::new();
        let mut body = String::new();
        for (kind, deleted, active) in parts {
            let middle = match kind {
                0 => "\\series bold\n",
                1 => "\\SpecialChar ldots\n",
                2 => "\\begin_inset Quotes eld\n\\end_inset\n",
                3 => "\\begin_inset space ~\n\\end_inset\n",
                4 => "\\backslash\n",
                5 => "\\begin_inset Formula $ab$\n\\end_inset\n",
                6 => {
                    "\\begin_inset ERT\nstatus open\n\\begin_layout Plain Layout\na\n\\end_layout\n\\begin_layout Plain Layout\nb\n\\end_layout\n\\end_inset\n"
                }
                7 => {
                    "\\begin_inset Note Note\n\\begin_layout Plain Layout\nab\n\\end_layout\n\\end_inset\n"
                }
                8 => {
                    "\\begin_inset Foot\n\\begin_layout Plain Layout\nab ab\n\\end_layout\n\\end_inset\n"
                }
                9 if active => {
                    "\\begin_inset Branch future\ninverted \"true\"\n\\begin_layout Plain Layout\nab\n\\end_layout\n\\end_inset\n"
                }
                9 => {
                    "\\begin_inset Branch future\n\\inverted false\n\\begin_layout Plain Layout\nab\n\\end_layout\n\\end_inset\n"
                }
                _ => {
                    "\\begin_inset ERT\n\\begin_layout Plain Layout\na\n\\backslash\nb\n\\end_layout\n\\end_inset\n"
                }
            };
            body.push_str("\\begin_layout Standard\n");
            body.push_str(if active { "a\n" } else { "A\n" });
            if deleted {
                body.push_str("\\change_deleted 1 10\n");
            }
            body.push_str(middle);
            body.push_str("\\change_unchanged\nb\n\\end_layout\n");
        }
        let path = env.write_lyx(
            "runs.lyx",
            &body,
            "\\branch future\n\\selected 0\n\\end_branch\n",
        );
        if crlf {
            let saved = fs::read_to_string(&path).unwrap();
            fs::write(&path, saved.replace('\n', "\r\n")).unwrap();
        }
        let mut args = vec!["find", path_arg(&path), pattern, "--regex"];
        if folded {
            args.push("--ignore-case");
        }
        if word {
            args.push("--word");
        }
        let result = env.run(&args);
        let n = result["paragraphs"].as_array().unwrap().len();
        args.push("--count");
        prop_assert_eq!(env.run(&args)["count"].as_u64(), Some(n as u64));
        args.pop();
        // Force a full-tree reference through the empty sibling range.
        args.extend(["--scope", "layout, absent[Missing] ~ layout"]);
        let scoped = env.run(&args);
        prop_assert_eq!(scoped, result);
        args.push("--count");
        prop_assert_eq!(env.run(&args)["count"].as_u64(), Some(n as u64));
    }

    #[test]
    fn fragments_use_the_first_body_and_partial_results_never_hide_errors(
        envelope in 0..4usize,
        tail in prop::sample::select(vec!["", "\\begin_layout Standard\n", "\\end_inset\n"]),
        invalid_pattern in any::<bool>(),
        rows in 1..8usize,
    ) {
        let env = MutationSession::new();
        let line = "\\begin_layout Standard\nhit\n\\end_layout\n";
        let text = line.repeat(rows);
        let wrapped =
            format!("{line}\\begin_body\n{text}\\end_body\n\\begin_body\n{line}\\end_body\n");
        let content = match envelope {
            0 => text,
            1 => wrapped,
            2 => format!("{line}\\begin_document\n{text}\\end_document\n"),
            _ => format!(
                "{line}\\begin_document\n{wrapped}\\end_document\n\\begin_document\n{line}\\end_document\n"
            ),
        };
        let path = env.write_file("fragment.lyx", &format!("#LyX\n{content}{tail}"));
        let pattern = if invalid_pattern { "(" } else { "hit" };
        let file = path_arg(&path);
        let full = env.run(&["find", file, pattern, "--regex"]);
        let count = env.run(&["find", file, pattern, "--regex", "--count"]);
        if !tail.is_empty() || invalid_pattern {
            let expected = if tail.is_empty() {
                "INVALID_PATTERN"
            } else {
                "PARSE_ERROR"
            };
            prop_assert_eq!(&count["code"], expected);
            prop_assert_eq!(count, full);
        } else {
            prop_assert_eq!(full["paragraphs"].as_array().unwrap().len(), rows);
            prop_assert_eq!(&count["count"], &json!(rows));
        }
    }

    #[test]
    fn sparse_hits_keep_global_addresses_nested_excerpts_and_document_order(
        blocks in
            prop::collection::vec((0..6u8, any::<bool>(), any::<bool>(), any::<bool>()), 1..10),
        lines in any::<bool>(),
        selected in any::<bool>(),
    ) {
        let env = MutationSession::with_config(json!({"sourceLines": lines}));
        let mut body = String::new();
        for (i, (kind, outer, inner, deleted)) in blocks.iter().copied().enumerate() {
            let title = if outer { "hit" } else { "outside" };
            let text = if inner { "hit" } else { "inside" };
            let note = format!("\\begin_layout Plain Layout\n{text} {i}\n\\end_layout\n");
            let name = [
                "Note Note",
                "Branch Release",
                "Foot",
                "Flex Emph",
                "ERT",
                "Caption Standard",
            ][kind as usize];
            let mut inset = format!("\\begin_inset {name}\ninverted 1\n{note}\\end_inset\n");
            if kind == 5 {
                inset = format!(
                    "\\begin_inset Wrap figure\n\\begin_layout Plain Layout\n{inset}\\end_layout\n\\end_inset\n"
                );
            }
            let marker = if deleted {
                "\\change_deleted 1 70\n"
            } else {
                ""
            };
            body.push_str(&format!("\\begin_layout Standard\n{title} {i}\n{marker}{inset}\\change_unchanged\n{title}\n\\end_layout\n"));
        }
        let header = format!(
            "\\branch Release\n\\selected {}\n\\end_branch\n",
            u8::from(selected)
        );
        let file = env.write_lyx("nested.lyx", &body, &header);
        let path = path_arg(&file);
        let actual = env.run(&["find", path, "hit"]);
        let expected = env.run(&[
            "find",
            path,
            "hit",
            "--scope",
            "layout, inset[ERT], absent[Missing] ~ layout",
        ]);
        prop_assert_eq!(&actual, &expected);
        let doc = parse(&fs::read_to_string(&file).unwrap(), false).unwrap();
        let mut previous = 0;
        for paragraph in actual["paragraphs"].as_array().unwrap() {
            let at = paragraph["at"].as_str().unwrap();
            let ids = query(&doc, at).unwrap();
            prop_assert_eq!(ids.len(), 1, "{}", at);
            let line = doc.line(ids[0]).unwrap();
            prop_assert!(line > previous);
            previous = line;
            if lines {
                prop_assert_eq!(&paragraph["line"], &json!(line));
            }
        }
    }

    #[test]
    fn wide_lines_and_wrapped_runs_have_the_same_search_counts(
        size in 68_000..122_000usize,
        prefix in prop::sample::select(vec!["A界", "a漢", "ΩΩ", "a🙂"]),
        needle in prop::sample::select(vec![
            "字", "界雪", "A界雪", "Ω雪", "漢雪", "🙂雪", "snow", "^A.*雪$", "雪 $",
        ]),
        word in any::<bool>(),
        regex in any::<bool>(),
        branch in any::<bool>(),
    ) {
        let env = MutationSession::new();
        let path = env.write_lyx("wide.lyx", "", "");
        let file = path_arg(&path);
        let mut args = vec!["find", file, needle, "--count"];
        if word {
            args.push("--word");
        }
        if regex {
            args.push("--regex");
        }
        let search = |n, wrapped| {
            let part = if wrapped {
                format!("{prefix}\n")
            } else {
                prefix.to_string()
            };
            let inset = if branch { "Branch Later" } else { "Foot" };
            let body = format!(
                "\\begin_layout Standard\n{}雪\n\\end_layout\n\
                 \\begin_layout Standard\n\\begin_inset {inset}\ninverted true\n\
                 \\begin_layout Plain Layout\nsnow\n\\end_layout\n\\end_inset\n\\end_layout\n",
                part.repeat(n)
            );
            env.write_lyx("wide.lyx", &body, "");
            env.run(&args)
        };
        let expected = search(4, false);
        prop_assert!(expected["count"].is_number(), "{}", expected);
        prop_assert_eq!(search(size, false), expected.clone());
        prop_assert_eq!(search(size, true), expected);
    }

    #[test]
    fn each_scope_arm_opens_only_its_own_note_and_branch_boundaries(
        rows in prop::collection::vec((0..3usize, any::<bool>(), any::<bool>()), 2..9),
        arms in prop::collection::vec(
            prop::sample::select(vec![
                "layout",
                "body",
                "document",
                "inset[Note] layout",
                "inset[Branch Draft]",
                "inset[Note Comment] inset[Branch]",
                "inset[Note Note] inset[Branch] layout",
                "inset[Note] inset[Branch] inset[Foot]",
                "layout:note",
                "inset[ERT]",
                "inset[Branch] layout:note(Comment)",
                "inset[Note] inset[Branch] inset[ERT]",
                "body layout[Standard] inset[Foot]",
                "inset[Foot] layout[Plain]",
                "layout:contains(hit):not(inset[Note]):nth-match(2n+1)",
                "layout:change(deleted), inset[Branch]:last",
                "inset[Note Note] layout:contains(ERT)",
                "body inset[Note]:not(inset[Foot]):first",
                "inset[Branch Draft] layout:note(Comment):last",
                "inset[Note] inset[Branch] layout:change(current)",
            ]),
            1..6,
        ),
        pad in prop::sample::select(vec![0usize, 260_100, 262_078]),
        lines in any::<bool>(),
        selected in any::<bool>(),
        crlf in any::<bool>(),
    ) {
        let env = MutationSession::with_config(json!({"sourceLines":lines}));
        let mut body = format!("#{}\n", " ".repeat(pad));
        for (i, (choice, deleted, inverted)) in rows.into_iter().enumerate() {
            let kind = ["Note Note", "Note Comment", "Foot"][choice];
            let marker = if deleted {
                "\\change_deleted 2 4\n"
            } else {
                ""
            };
            let mut content = format!("hit inner {i}\n");
            for wrapper in ["ERT", "Foot", "Branch Draft", kind] {
                let flag = if wrapper == "Branch Draft" && inverted {
                    "inverted true\n"
                } else {
                    ""
                };
                content = format!(
                    "\\begin_inset {wrapper}\n{flag}status open\n\\begin_layout Plain Layout\n\
                     hit {wrapper} {i}\n{content}\\end_layout\n\\end_inset\n"
                );
            }
            body.push_str(&format!(
                "\\begin_layout Standard\nhit outer {i}\n{marker}{content}\\change_unchanged\nend\n\\end_layout\n"
            ));
        }
        let header = format!(
            "\\branch Draft\n\\selected {}\n\\end_branch\n",
            u8::from(selected)
        );
        let file = env.write_lyx("notes.lyx", &body, &header);
        if crlf {
            let saved = fs::read_to_string(&file).unwrap();
            fs::write(&file, saved.replace('\n', "\r\n")).unwrap();
        }
        let actual_scope = arms.join(", ");
        let reference = format!("{actual_scope}, absent[Missing] ~ layout");
        let find = |scope| env.run(&["find", path_arg(&file), "hit", "--scope", scope]);
        let expected = find(&reference);
        let paragraphs = expected["paragraphs"].as_array().unwrap();
        let count = env.run(&[
            "find",
            path_arg(&file),
            "hit",
            "--scope",
            &actual_scope,
            "--count",
        ]);
        prop_assert_eq!(
            &count["count"],
            &json!(paragraphs.len()),
            "{}",
            actual_scope
        );
        prop_assert_eq!(find(&actual_scope), expected, "{}", actual_scope);
    }

    #[test]
    fn a_sparse_scope_keeps_the_changes_and_occurrences_before_a_late_owner(
        padding in 260_100..266_000usize,
        dense in any::<bool>(),
        deleted in any::<bool>(),
        scope in prop::sample::select(vec![
            "layout:contains(needle):last",
            "inset[Foot] layout:contains(needle)",
            "inset[Note] layout:contains(needle),inset[Foot]:last",
            "body:contains(needle)",
        ]),
        notes in any::<bool>(),
    ) {
        let session = MutationSession::with_config(json!({"sourceLines":true}));
        let flag = if deleted {
            "\\change_deleted 2 7\n"
        } else {
            "\\change_inserted 2 7\n"
        };
        let kind = if notes { "Note Note" } else { "Foot" };
        let owner = |name: &str| {
            format!(
                "\\begin_inset {kind}\nstatus open\n\\begin_layout Plain Layout\n{name}\n\\end_layout\n\\end_inset\n"
            )
        };
        let gaps = if dense {
            "\\change_unchanged\n".repeat(7200)
        } else {
            String::new()
        };
        let gap = "a long paragraph line\n".repeat(padding / 22);
        let target = owner("needle");
        let previous = owner("earlier");
        let body = format!(
            "\\begin_layout Standard\n{gap}{previous}{gaps}{flag}{gap}{target}\\change_unchanged\n{gap}end\n\\end_layout\n"
        );
        let file = session.write_lyx("long.lyx", &body, "");
        let find = |s| session.run(&["find", path_arg(&file), "needle", "--scope", s]);
        let reference = format!("{scope}, absent[Missing] ~ layout");
        let expected = find(&reference);
        let n = expected["paragraphs"].as_array().unwrap().len();
        prop_assert_eq!(find(scope), expected);
        let count = session.run(&[
            "find",
            path_arg(&file),
            "needle",
            "--scope",
            scope,
            "--count",
        ]);
        prop_assert_eq!(&count["count"], &json!(n));
    }

    #[test]
    fn wide_paragraphs_keep_every_match_across_unicode_wraps_and_marker_gaps(
        marker in prop::sample::select(vec!["a", "ž", "首", "🙂"]),
        repeats in 1..513usize,
        width in 1..19usize,
        regex in any::<bool>(),
        lines in any::<bool>(),
    ) {
        let env = MutationSession::with_config(json!({"sourceLines": lines}));
        let needle = format!("{marker}β");
        let block = format!(" {needle}.").repeat(repeats);
        let mut body = format!("\\begin_layout Standard\n字{block}\n\\end_layout\n");
        let text = format!("字{block}");

        body.push_str("\\begin_layout Standard\n字\n");
        let mut owners = Vec::new();
        for (i, start) in (0..repeats).step_by(width).enumerate() {
            let n = width.min(repeats - start);
            // The second paragraph starts on line 9. Each chunk occupies seven lines.
            let line = 11 + 7 * i;
            owners.extend(std::iter::repeat_n(line, n));
            body.push_str(&format!(
                "{} {marker}\n\\change_deleted 1 17\n{needle}\n\\change_unchanged\n\\emph on\nβ.\n\\emph default\n",
                format!(" {needle}.").repeat(n - 1)
            ));
        }
        body.push_str("\\end_layout\n");
        let expected = [vec![7; repeats], owners];

        let file = env.write_lyx("dense.lyx", &body, "");
        let mut args = vec!["find", path_arg(&file), &needle];
        if regex {
            args.push("--regex");
        }
        let result = env.run(&args);
        let paragraphs = result["paragraphs"].as_array().unwrap();
        prop_assert_eq!(paragraphs.len(), expected.len());
        for (paragraph, owners) in paragraphs.iter().zip(&expected) {
            prop_assert_eq!(&paragraph["text"], &text);
            let hits = paragraph["matches"].as_array().unwrap();
            prop_assert_eq!(hits.len(), repeats);
            for (i, (hit, line)) in hits.iter().zip(owners).enumerate() {
                let start = i * 4 + 2;
                prop_assert_eq!(&hit["match"], &needle);
                prop_assert_eq!(&hit["start"], start);
                prop_assert_eq!(&hit["end"], start + 2);
                prop_assert_eq!(hit.get("line").cloned(), lines.then(|| json!(line)));
            }
        }
    }
}
