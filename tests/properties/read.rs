use crate::common::{MutationSession, path_arg};
use proptest::prelude::*;
use serde_json::{Value, json};
use std::fs;

fn tally(nodes: &[Value]) -> Value {
    let mut result = json!({});
    for node in nodes {
        let label = match node["type"].as_str().unwrap() {
            "block" => format!(
                "{}[{}]",
                node["tag"].as_str().unwrap(),
                node["args"].as_str().unwrap_or("").trim()
            ),
            "property" => format!("property[{}]", node["key"].as_str().unwrap()),
            other => other.into(),
        };
        let count = result[&label].as_u64().unwrap_or(0);
        result[label] = json!(count + 1);
    }
    result
}

proptest! {
    #![proptest_config(crate::common::property_cases(22))]

    // A selector with :nth-match(n) asks for every position on the same arm.
    // The impossible arm keeps that comparison on the full selector engine.
    #[test]
    fn structural_reads_match_all_positions_and_counts_in_file_order(
        choices in prop::collection::vec(
            prop::sample::select(vec![
                "layout",
                "layout[Plain]",
                "layout[Plain Layout]",
                "layout[Standard]",
                "inset",
                "inset[CommandInset]",
                "property",
                "property[series]",
                "change_inserted",
                "branch",
                "modules",
                "header",
                "body",
                "preamble",
                "missing",
                "series[bold]",
                "layout[Section]",
            ]),
            1..7,
        ),
        rows in prop::collection::vec((any::<bool>(), 0..3usize, "[abéλ🙂 ]{0,14}"), 1..7),
        lines in any::<bool>(),
        crlf in any::<bool>(),
    ) {
        let env = MutationSession::with_config(json!({"sourceLines":lines}));
        let mut src = String::from(
            "#LyX\n\\lyxformat 643\n\\begin_document\n\\begin_header\n\\modules\ntheorems\n\\end_modules\n\\branch private\n\\selected 0\n\\end_branch\n\\begin_preamble\n\\begin_layout Section\n\\series bold\n\\end_preamble\n\\end_header\n\\begin_body\n",
        );
        for (section, kind, text) in rows {
            let layout = if section { "Section" } else { "Standard" };
            src.push_str(&format!("\\begin_layout {layout}\n{text}\n\\series bold\n"));
            src.push_str(["", "\\change_inserted 4 95\n", "\\change_deleted 2 80\n"][kind]);
            src.push_str("\\begin_inset Note Note\nstatus collapsed\n\n\\begin_layout Plain Layout\nnested\n\\change_inserted 3 9\nlocal\n\\change_unchanged\nouter\n\\end_layout\n\\end_inset\n");
            src.push_str("\\begin_inset CommandInset label\nname \"here\"\n\\end_inset\n\\begin_inset Formula\n\\begin_layout Standard\n\\series light\n\\end_inset\n");
            src.push_str("\\change_unchanged\n\\series default\nend\n\\end_layout\n\n");
        }
        src.push_str("\\end_body\n\\end_document\n");
        let file = env.write_file(
            "rich.lyx",
            &if crlf { src.replace('\n', "\r\n") } else { src },
        );
        let selector = choices.join(", ");
        let full = choices
            .iter()
            .map(|s| format!("{s}:nth-match(n)"))
            .chain(std::iter::once("absent[Missing] ~ layout".to_string()))
            .collect::<Vec<_>>()
            .join(", ");
        let out = env.run(&["read", path_arg(&file), &selector]);
        let expected = env.run(&["read", path_arg(&file), &full]);
        prop_assert_eq!(&out, &expected, "{}", selector);
        let data = out["data"].as_array().unwrap();
        prop_assert_eq!(out["count"].as_u64(), Some(data.len() as u64));
        if lines {
            let locations: Vec<_> = data
                .iter()
                .map(|node| node["line"].as_u64().unwrap())
                .collect();
            prop_assert!(locations.windows(2).all(|w| w[0] < w[1]));
        } else {
            prop_assert!(data.iter().all(|node| node.get("line").is_none()));
        }
        let count = env.run(&["read", path_arg(&file), &selector, "--count"]);
        prop_assert_eq!(&count["count"], &tally(data));
        prop_assert!(count.get("data").is_none());
        let mut partial = vec!["read", path_arg(&file), &selector, "--text-only"];
        if crlf {
            partial.push("--count");
        }
        let actual = env.run(&partial);
        partial[2] = &full;
        prop_assert_eq!(actual, env.run(&partial), "{}", selector);
    }

    // Count the conditions the full selector matched. Different descendants
    // can satisfy two conditions on a block. A nested block's own state by
    // itself never counts as text in its parent.
    #[test]
    fn counts_of_inherited_styles_and_revisions_match_full_results(
        rows in prop::collection::vec(
            (
                0..3usize,
                0..3usize,
                0..4usize,
                any::<bool>(),
                any::<bool>(),
            ),
            1..6,
        ),
        arms in prop::collection::vec(
            (
                prop::sample::select(vec![
                    "text",
                    "layout",
                    "inset",
                    "layout[Plain]",
                    "property",
                    "body",
                    "inset[Note]",
                ]),
                prop::sample::select(vec![
                    ":change(current)",
                    ":change(inserted)",
                    ":change(deleted)",
                    ":property(emph=default)",
                    ":property(emph)",
                    ":property(series=BOLD)",
                    ":property(family)",
                    ":property(emph=on):property(series)",
                    ":property(emph):change(deleted)",
                    ":change(inserted):change(deleted)",
                    ":property(family):property(family=roman)",
                    ":nth-match(odd):property(emph):last",
                    ":change(deleted):first",
                    ":nth-match(-2n+9):nth-match(even)",
                    ":last",
                ]),
            ),
            1..7,
        ),
        crlf in any::<bool>(),
        structural in any::<bool>(),
        lines in any::<bool>(),
        with_count in any::<bool>(),
    ) {
        let markers = [
            "\\change_unchanged",
            "\\change_inserted 2 83",
            "\\change_deleted 1 42",
        ];
        let styles = ["\\emph on", "\\emph default", "\\series Bold", "\\emph"];
        let mut src = String::from(
            "#LyX\n\\begin_document\n\\begin_header\n\\begin_preamble\n\\emph on\nTeX\n\\end_preamble\n\\end_header\n\\begin_body\n",
        );
        for (a, b, style, hidden, empty) in rows {
            let kind = if hidden { "Note Note" } else { "Foot" };
            src.push_str(&format!(
                "\\begin_layout Standard\n\\family roman\n{}\n{}\n\\begin_inset {kind}\nstatus open\n",
                styles[style], markers[a]
            ));
            if !empty {
                src.push_str(&format!(
                    "\\begin_layout Plain Layout\nnested\n{}\n\\emph on\n\\backslash\n\
                     \\change_unchanged\n\\series bold\nafter\n\\end_layout\n",
                    markers[b]
                ));
            }
            src.push_str("\\end_inset\n\\begin_inset Formula $x$\n\\end_inset\n\\change_unchanged\n\\series default\nend\n\\end_layout\n");
        }
        src.push_str("\\end_body\n\\end_document\n");
        if crlf {
            src = src.replace('\n', "\r\n");
        }
        let mut expr = arms
            .into_iter()
            .map(|(tag, filter)| format!("{tag}{filter}"))
            .collect::<Vec<_>>();
        if structural {
            expr.push("property[emph], inset[Note]".into());
        }
        let selector = expr.join(", ");
        let env = MutationSession::with_config(json!({"sourceLines": lines}));
        let file = env.write_file("marked.lyx", &src);
        let full = env.run(&["read", path_arg(&file), &selector]);
        // The impossible sibling arm keeps an independent reference
        // through the general matcher while preserving text-arm order.
        let reference = format!("{selector}, absent[Missing] ~ layout");
        let general = env.run(&["read", path_arg(&file), &reference]);
        prop_assert_eq!(&full, &general, "{}", selector);
        let expected = tally(general["data"].as_array().unwrap());
        let count = env.run(&["read", path_arg(&file), &selector, "--count"]);
        prop_assert_eq!(&count["count"], &expected, "{}", selector);
        prop_assert!(count.get("data").is_none());
        let mut args = vec!["read", path_arg(&file), &selector, "--text-only"];
        if with_count {
            args.push("--count");
        }
        let plain = env.run(&args);
        args[2] = &reference;
        prop_assert_eq!(plain, env.run(&args), "{}", selector);
    }

    #[test]
    fn malformed_tail_never_emits_a_prefix_or_hides_a_parse_error(
        n in 1..16usize,
        depth in 0..5usize,
        crlf in any::<bool>(),
        tail in prop::sample::select(vec![
            "\\end_inset",
            "\\begin_body",
            "\\end_document",
            "\\begin_inset Formula\n\\end_body",
        ]),
    ) {
        let env = MutationSession::new();
        let body = "\\begin_layout Standard\nvalid\n\\end_layout\n".repeat(n);
        let src = format!("#LyX\n\\begin_document\n\\begin_body\n{body}{tail}");
        let src = if crlf { src.replace('\n', "\r\n") } else { src };
        let file = env.write_file("invalid.lyx", &src);
        let path = path_arg(&file);
        let message = lq::parse(&src, false).unwrap_err().message;
        let limit = depth.to_string();
        for args in [
            vec!["dump", path, "--depth", &limit],
            vec!["dump", path],
            vec!["read", path, "layout"],
            vec!["read", path, "layout", "--count"],
            vec![
                "read",
                path,
                "text:property(series):change(current)",
                "--count",
            ],
            vec!["read", path, "layout", "--text-only"],
            vec!["read", path, "body, layout", "--count", "--text-only"],
            vec!["dump", path, "--depth", "bad"],
        ] {
            let result = env.run(&args);
            prop_assert_eq!(result["code"].as_str(), Some("PARSE_ERROR"), "{:?}", args);
            prop_assert_eq!(result["message"].as_str(), Some(message.as_str()));
            prop_assert!(result.get("data").is_none() && result.get("count").is_none());
        }
        prop_assert_eq!(fs::read_to_string(&file).unwrap(), src);
    }

    // DL137, DL066. The saved ERT status collapses the parent excerpt.
    // In a direct read the same words inside the inset are literal TeX.
    // LyX 2.5.0 batch export of two Plain Layouts produced
    // "\emph{café}\nstatus open" without LyX's backslash or status lines.
    #[test]
    fn direct_ert_reads_decode_the_payload_and_parent_reads_keep_one_marker(
        words in prop::collection::vec("[a-zA-Zé字🙂]{1,8}", 1..6),
        open in any::<bool>(),
        crlf in any::<bool>(),
        count in any::<bool>(),
    ) {
        let env = MutationSession::with_config(json!({"sourceLines":true}));
        let status = if open { "open" } else { "collapsed" };
        let mut body =
            format!("\\begin_layout Standard\nBefore\n\\begin_inset ERT\nstatus {status}\n\n");
        let mut decoded = Vec::new();
        for word in &words {
            body.push_str(&format!(
                "\\begin_layout Plain Layout\n\n\\backslash\nemph{{{word}}}\n\\end_layout\n\n"
            ));
            decoded.push(format!("\\emph{{{word}}}"));
        }
        body.push_str(
            "\\begin_layout Plain Layout\nstatus open\n\\end_layout\n\n\\end_inset\nAfter\n\\end_layout\n"
        );
        decoded.push("status open".into());
        let file = env.write_lyx("ert.lyx", &body, "");
        let raw = fs::read_to_string(&file).unwrap();
        if crlf {
            fs::write(&file, raw.replace('\n', "\r\n")).unwrap();
        }
        let before = fs::read(&file).unwrap();
        let path = path_arg(&file);
        let parent = env.run(&["read", path, "layout[Standard]", "--text-only"]);
        prop_assert_eq!(
            &parent["text"],
            "layout[Standard] Before inset[ERT] After\n"
        );
        let mut args = vec!["read", path, "inset[ERT]", "--text-only"];
        if count {
            args.push("--count");
        }
        let result = env.run(&args);
        let expected = format!("inset[ERT] ({})\n", decoded.join("\n"));
        prop_assert_eq!(result["text"].as_str(), Some(expected.as_str()));
        let line = raw.lines().position(|s| s == "\\begin_inset ERT").unwrap() + 1;
        prop_assert_eq!(result["line"].as_u64(), Some(line as u64));
        if count {
            prop_assert_eq!(&result["count"], &json!({"inset[ERT]":1}));
        }
        let found = env.run(&["find", path, "emph"]);
        prop_assert_eq!(&found["paragraphs"][0]["text"], &decoded.join("\n"));
        prop_assert_eq!(fs::read(&file).unwrap(), before);
    }

    #[test]
    fn large_text_warnings_measure_the_formatted_output_in_utf16_units(
        budget in prop_oneof![
            Just(10239usize),
            Just(10240usize),
            Just(10241usize),
            9900..14000usize
        ],
        count in 1..5usize,
        wide in any::<bool>(),
    ) {
        let env = MutationSession::new();
        let overhead = "layout[Standard] ".len() * count + 2 * (count - 1) + 1;
        let units = budget - overhead - count + 1;
        let mut payload = if wide {
            "😀".repeat(units / 2)
        } else {
            "紙".repeat(units)
        };
        if wide && units % 2 == 1 {
            payload.push('é');
        }
        let mut paragraphs = vec!["x"; count];
        paragraphs[0] = &payload;
        let body: String = paragraphs
            .iter()
            .map(|p| format!("\\begin_layout Standard\n{p}\n\\end_layout\n"))
            .collect();
        let expected = format!(
            "layout[Standard] {}\n",
            paragraphs.join("\n\nlayout[Standard] ")
        );
        prop_assert_eq!(expected.encode_utf16().count(), budget);
        let file = env.write_lyx("size.lyx", &body, "");
        let result = env.run(&["read", path_arg(&file), "layout", "--text-only", "--count"]);
        prop_assert_eq!(&result["text"], &expected);
        prop_assert_eq!(&result["count"], &json!({"layout[Standard]":count}));
        let warnings = result["warnings"].as_array().unwrap();
        prop_assert_eq!(warnings.len(), usize::from(budget > 10240));
        if let Some(w) = warnings.first() {
            let part = format!("{}KB across {count} nodes", (budget + 512) / 1024);
            prop_assert!(w.as_str().unwrap().contains(&part));
        }
    }

    #[test]
    fn bare_text_reads_hide_branch_parameters_and_note_text_across_nested_branches(
        branches in
            prop::collection::vec((any::<bool>(), 0..6u8, any::<bool>(), any::<bool>()), 1..10),
        selected in any::<bool>(),
        crlf in any::<bool>(),
    ) {
        let env = MutationSession::with_config(json!({"sourceLines": true}));
        let yes = u8::from(selected);
        let header = format!(
            "\\branch Proof copy\n\\selected {}\n\\end_branch\n\\branch Proof copy\n\\selected {yes}\n\\end_branch\n",
            1 - yes
        );
        let mut body = String::new();
        for (known, param, comment, nested) in branches {
            let marker = if nested {
                "\\change_deleted 1 20"
            } else {
                "\\change_inserted 4 50"
            };
            let name = if known {
                "Proof copy"
            } else {
                "Undefined branch"
            };
            let inverted = [
                "",
                "inverted \"true\"\n",
                "\\inverted 1\n",
                "   inverted 0\ninverted 1\n",
                "\\inverted false\n",
                "\\inverted\ninverted 1\n",
            ][usize::from(param)];
            let note = if comment { "Comment" } else { "Greyedout" };
            let inner = format!(
                "\\begin_inset Note {note}\nstatus open\n\\begin_layout Plain Layout\ninside\n\\end_layout\n\\end_inset\n"
            );
            let nested = if nested {
                format!(
                    "\\begin_inset Branch Proof copy\ninverted 0\n\\begin_layout Plain Layout\n{inner}\\end_layout\n\\end_inset\n"
                )
            } else {
                inner
            };
            body.push_str(&format!("\\begin_layout Standard\noutside\n{marker}\n\\begin_inset Branch {name}\nstatus collapsed\n{inverted}\\begin_layout Plain Layout\n\\change_deleted 1 90\nremoved\n\\change_unchanged\n{nested}\\end_layout\ninverted 1\n\\end_inset\n\\change_unchanged\n\\end_layout\n"));
        }
        let path = env.write_lyx("branches.lyx", &body, &header);
        if crlf {
            let raw = fs::read_to_string(&path).unwrap();
            fs::write(&path, raw.replace('\n', "\r\n")).unwrap();
        }
        let file = path_arg(&path);
        for extra in [&[][..], &["--count"], &["--text-only", "--count"]] {
            let read = |selector| env.run(&[&["read", file, selector][..], extra].concat());
            prop_assert_eq!(
                read("text"),
                read("text:nth-match(n), absent[Missing] ~ layout")
            );
        }
        let full = env.run(&["read", file, "text, property, text:change(deleted)"]);
        let tally = tally(full["data"].as_array().unwrap());
        let counts = env.run(&[
            "read",
            file,
            "text, property, text:change(deleted)",
            "--count",
        ]);
        prop_assert_eq!(&counts["count"], &tally);
    }

    #[test]
    fn large_counts_preserve_branch_inversions_and_validate_the_last_byte(
        offset in 1..420usize,
        selected in any::<bool>(),
        inverted in any::<bool>(),
        kind in prop::sample::select(vec!["Branch Draft", "Note Note", "Foot"]),
        arm in prop::sample::select(vec![
            "layout",
            "text",
            "text:property(emph)",
            "layout:contains('leftΩ')",
            "layout:contains('target')",
            "inset[Branch]:contains('target')",
            "inset:change(deleted)",
            "text:not(:change(inserted)), layout[Plain]",
        ]),
        tail in 0..5u8,
    ) {
        let env = MutationSession::new();
        let doc = format!(
            "\n\\begin_document\n\\begin_header\n\\branch Draft\n\\selected {}\n\\end_branch\n\
            \\end_header\n\\begin_body\n\\begin_layout Standard\nleft\n\\emph on\nΩ\n\
            \\begin_inset {kind}\ninverted {inverted}\n\\begin_layout Plain Layout\ntarget\n\
            \\change_deleted 1 10\nold\n\\change_unchanged\n\\end_layout\n\\end_inset\n\
            right\n\\end_layout\n\\end_body\n\\end_document\n",
            i32::from(selected),
        );
        let path = env.write_file("large.lyx", "");
        let run = |size| {
            let mut bytes = format!("#LyX {}\n#{doc}#{}\n", ".".repeat(size), "v".repeat(512)).into_bytes();
            if tail >= 3 {
                bytes.extend_from_slice(b"\\end_layout\n");
            }
            if tail == 4 {
                bytes.push(0xff);
            }
            fs::write(&path, bytes).unwrap();
            env.run(&["read", path_arg(&path), arm, "--count"])
        };
        let expected = run(8);
        if tail >= 3 {
            prop_assert_eq!(&expected["code"], "PARSE_ERROR");
        } else {
            prop_assert!(expected["count"].is_object(), "{}", expected);
        }
        prop_assert_eq!(run(256 * 1024 - offset), expected);
    }

    #[test]
    fn a_large_winner_is_returned_in_full_and_a_damaged_tail_wins_over_an_early_hit(
        count in 640..1040usize,
        which in prop::sample::select(vec![
            "layout[Section]:first",
            "layout[Section]:last",
            "body layout[Section]:first",
            "layout text:change(deleted):last",
            "layout:property(emph):last",
            "text:change(deleted):first",
        ]),
        text_only in any::<bool>(),
        bad_tail in any::<bool>(),
        crlf in any::<bool>(),
    ) {
        let env = MutationSession::with_config(json!({"sourceLines":true}));
        let wide = format!("Ω{}\n", "界".repeat(300)).repeat(count);
        let other = "\\begin_layout Standard\nprefix\n\\end_layout\n";
        let body = format!(
            "{other}\\begin_layout Section\n\\emph on\n\\change_deleted 1 5\n{wide}\\change_unchanged\nfinal\n\\end_layout\n{other}"
        );
        let path = env.write_lyx("wide.lyx", &body, "");
        let mut saved = fs::read_to_string(&path).unwrap();
        if bad_tail {
            saved.push_str("\\end_inset\n");
        }
        if crlf {
            saved = saved.replace('\n', "\r\n");
        }
        fs::write(&path, saved).unwrap();
        let full = format!("{which}, absent[Missing] ~ layout");
        let read = |selector| {
            let mut args = vec!["read", path_arg(&path), selector];
            if text_only {
                args.push("--text-only");
            }
            env.run(&args)
        };
        let expected = read(&full);
        if bad_tail {
            prop_assert_eq!(&expected["code"], "PARSE_ERROR");
        } else {
            prop_assert!(expected.get("code").is_none());
        }
        prop_assert_eq!(read(which), expected);
    }

    #[test]
    fn ordinal_descendants_count_paths_before_merging_nested_occurrences(
        depths in prop::collection::vec(0..4usize, 1..5),
        target in
            prop::sample::select(vec!["text", "text:property(emph)", "inset[Foot]", "layout"]),
        prefix in prop::sample::select(vec!["layout", "body layout", "layout layout", "inset"]),
        ordinal in prop::sample::select(vec![
            ":last",
            ":first",
            ":nth-match(4)",
            ":nth-match(2n)",
            ":nth-match(3n+2):last",
        ]),
        pad in prop::sample::select(vec![0usize, 262_015, 262_060, 262_102]),
        text_only in any::<bool>(),
    ) {
        let env = MutationSession::with_config(json!({"sourceLines": true}));
        let mut body = format!("#{}\n", "x".repeat(pad));
        for (i, depth) in depths.into_iter().enumerate() {
            for level in 0..=depth {
                if level > 0 {
                    body.push_str("\\begin_inset Foot\nstatus open\n");
                }
                body.push_str(&format!(
                    "\\begin_layout Standard\n\\emph on\nbefore {i}.{level}\n"
                ));
            }
            for level in (0..=depth).rev() {
                body.push_str(&format!("after {i}.{level}\n\\end_layout\n"));
                if level > 0 {
                    body.push_str("\\end_inset\n");
                }
            }
        }
        let path = env.write_lyx("nested.lyx", &body, "");
        let selector = format!("{prefix} {target}{ordinal}");
        let full = format!("{selector}, absent[Missing] ~ layout");
        for opts in [
            if text_only {
                &["--text-only"][..]
            } else {
                &[][..]
            },
            &["--count"],
        ] {
            let read =
                |selector| env.run(&[&["read", path_arg(&path), selector][..], opts].concat());
            let expected = read(&full);
            prop_assert!(expected.get("code").is_none(), "{}", expected);
            prop_assert_eq!(read(&selector), expected, "{}", selector);
        }
    }

    #[test]
    fn streamed_text_has_one_escaped_value_and_counts_empty_matches(
        parts in prop::collection::vec(
            prop::sample::select(vec!["", "  ", "ž", "\u{1}♥", "x\"y", "日🔎", "a\tb"]),
            1..14,
        ),
        pad in prop::sample::select(vec![0usize, 2_000, 261_999, 410_000]),
        count in any::<bool>(),
        source_lines in any::<bool>(),
        crlf in any::<bool>(),
    ) {
        let env = MutationSession::with_config(json!({"sourceLines":source_lines}));
        let mut file = format!(
            "#LyX\n\\begin_document\n\\begin_body\n#{}\n",
            "x".repeat(pad)
        );
        let mut fragments = Vec::new();
        for text in &parts {
            file.push_str(&format!("\\begin_layout Standard\n{text}\n\\end_layout\n"));
            if !text.trim().is_empty() {
                fragments.push(text.trim());
            }
        }
        file.push_str("\\end_body\n\\end_document\n");
        let path = env.write_file(
            "pieces.lyx",
            &if crlf {
                file.replace('\n', "\r\n")
            } else {
                file
            },
        );
        let mut args = vec!["read", path_arg(&path), "layout text", "--text-only"];
        let mut expected = json!({"text":format!("{}\n", fragments.join("\n\n")), "warnings":[]});
        if count {
            args.push("--count");
            expected["count"] = json!({"text": parts.len()});
        }
        if source_lines && parts.len() == 1 {
            expected["line"] = json!(6);
        }
        prop_assert_eq!(env.run(&args), expected);
    }

    #[test]
    fn nested_results_reuse_the_parent_input_and_keep_their_own_regions_and_lines(
        scopes in prop::sample::select(vec![
            "layout, inset, property",
            "body, layout, inset:change(inserted)",
            "layout, property[emph]",
            "inset[Foot], inset[Foot] layout, layout property",
            "layout:nth-match(2n), property:nth-match(3n+1), inset:last",
            "layout:contains(marked), inset:property(emph), property[change_deleted]",
            "layout, inset, text, property",
        ]),
        rows in prop::collection::vec((0..3usize, 0..3usize, 0..4usize), 2..9),
        pad in prop::sample::select(vec![0usize, 262_001, 262_093, 262_115]),
        styles in prop_oneof![Just(0usize), 60..68usize, 1..141usize],
        crlf in any::<bool>(),
        text_only in any::<bool>(),
        count in any::<bool>(),
    ) {
        let env = MutationSession::with_config(json!({"sourceLines":true}));
        let changes = ["unchanged", "deleted 2 77", "inserted 3 88"];
        let mut raw = format!("#{}\n\\begin_document\n\\begin_body\n", "a".repeat(pad));
        let style_lines = "\\emph default\n".repeat(styles);
        for (index, (outer, inner, depth)) in rows.into_iter().enumerate() {
            let opening = format!(
                "\\begin_inset Foot\nstatus open\n\\begin_layout Plain Layout\n\\change_{}\n",
                changes[inner]
            );
            raw.push_str(&format!(
                "\\begin_layout Standard\n\\change_{}\nstart {index}\n{style_lines}{}\\emph on\nmarked 字 {index}\n\\emph default\n{}finish {index}\n\\end_layout\n",
                changes[outer], opening.repeat(depth), "\\end_layout\n\\end_inset\n".repeat(depth)
            ));
        }
        raw.push_str("\\end_body\n\\end_document\n");
        let path = env.write_file(
            "overlap.lyx",
            &if crlf { raw.replace('\n', "\r\n") } else { raw },
        );
        let full = format!("{scopes}, absent[Missing] ~ layout");
        let read = |selector| {
            let mut args = vec!["read", path_arg(&path), selector];
            if text_only {
                args.push("--text-only");
                if count {
                    args.push("--count");
                }
            }
            env.run(&args)
        };
        let expected = read(&full);
        prop_assert!(expected.get("code").is_none(), "{}", expected);
        prop_assert_eq!(read(scopes), expected, "{}", scopes);
    }

    #[test]
    fn rare_results_survive_gaps_inside_an_open_change_and_between_unrelated_blocks(
        first in 0..3usize,
        second in 0..3usize,
        depth in 1..5usize,
        first_pad in 0..262_145usize,
        case in prop::sample::select(vec![
            "layout[Section]",
            "layout:contains(keep)",
            "inset[Foot] layout[Section]",
            "layout[Section], inset[Foot]",
            "layout[Section]:property(emph)",
            "layout[Section]:change(deleted), inset[Foot] layout[Section]:change(inserted)",
        ]),
        text_only in any::<bool>(),
        crlf in any::<bool>(),
    ) {
        let env = MutationSession::with_config(json!({"sourceLines":true}));
        let changes = ["unchanged", "deleted 2 77", "inserted 3 88"];
        let pad = format!("{}\n", "λ".repeat(29_007)).repeat(12);
        let before = "\\begin_layout Standard\n\\begin_inset Box Frameless\n".repeat(depth);
        let after = "\\end_inset\n\\end_layout\n".repeat(depth);
        let raw = format!(
            "#{}\n\\begin_document\n\\begin_body\n\\change_{}\n\\begin_layout Section\nkeep first\n\\end_layout\n\
             {before}\\begin_layout Standard\n\\emph on\n\\change_{}\n{pad}\
             \\begin_inset Foot\nstatus collapsed\n\\begin_layout Section\nkeep last λ\n\\change_unchanged\ninside\n\
             \\end_layout\n\\end_inset\nafter\n\\end_layout\n{after}\\change_unchanged\n\\end_body\n\\end_document\n",
            "a".repeat(first_pad),
            changes[first],
            changes[second]
        );
        let path = env.write_file(
            "gaps.lyx",
            &if crlf { raw.replace('\n', "\r\n") } else { raw },
        );
        let full = format!("{case}, absent[Missing] ~ layout");
        let read = |selector| {
            let mut args = vec!["read", path_arg(&path), selector];
            if text_only {
                args.extend(["--text-only", "--count"]);
            }
            env.run(&args)
        };
        let expected = read(&full);
        prop_assert!(expected.get("code").is_none(), "{}", expected);
        prop_assert_eq!(read(case), expected, "{}", case);
    }

    #[test]
    fn plain_paragraphs_keep_internal_whitespace_escapes_and_wrapped_words(
        layouts in prop::collection::vec(
            (
                any::<bool>(),
                prop::collection::vec(
                    prop::sample::select(vec![
                        "",
                        "  ",
                        "\t",
                        "\u{a0} ",
                        "あé 🙂",
                        "  word  ",
                        "Y",
                        "x",
                        "\\backslash",
                        "\\emph on",
                        "\\emph default",
                        "\\series bold",
                        "\\series default",
                        "\\SpecialChar \\ldots{}",
                        "\\change_deleted 3 67",
                        "\\change_unchanged",
                    ]),
                    0..15,
                ),
            ),
            1..9,
        ),
        pad in prop::sample::select(vec![0usize, 261_950, 262_102]),
        selector in prop::sample::select(vec![
            "layout",
            "layout:property(emph)",
            "layout[Standard]",
            "layout,property",
            "text",
            "property",
            "layout text",
        ]),
        crlf in any::<bool>(),
    ) {
        let env = MutationSession::with_config(json!({"sourceLines":true}));
        let mut doc = format!("#{}\n\\begin_document\n\\begin_body\n", "x".repeat(pad));
        for (heading, parts) in layouts {
            let name = if heading { "Section" } else { "Standard" };
            doc.push_str(&format!(
                "\\begin_layout {name}\n{}\n\\end_layout\n",
                parts.join("\n")
            ));
        }
        doc.push_str("\\end_body\n\\end_document\n");
        let path = env.write_file(
            "plain.lyx",
            &if crlf { doc.replace('\n', "\r\n") } else { doc },
        );
        let full = format!("{selector}, absent[Missing] ~ layout");
        let read =
            |selector| env.run(&["read", path_arg(&path), selector, "--text-only", "--count"]);
        let expected = read(&full);
        prop_assert!(expected.get("code").is_none(), "{}", expected);
        prop_assert_eq!(read(selector), expected, "{}", selector);
    }

    #[test]
    fn whole_body_text_keeps_line_breaks_only_between_nonempty_paragraphs(
        paragraphs in prop::collection::vec(
            (
                0..4usize,
                any::<bool>(),
                any::<bool>(),
                prop::collection::vec(
                    prop::sample::select(vec![
                        "",
                        " ",
                        "\t  ",
                        " 字 ",
                        "\u{2003}",
                        "a ",
                        " b",
                        "\\backslash",
                        "\\emph on",
                        "\\change_inserted 1 90",
                        "\\change_deleted 2 78",
                        "\\change_unchanged",
                        "\\begin_inset Formula $a + b$\n\\end_inset",
                        "\\begin_inset Foot\nstatus open\n\\begin_layout Plain Layout\nnote\n\\end_layout\n\\end_inset",
                        "\\begin_inset CommandInset ref\nreference \"sec:λ\"\n\\end_inset",
                    ]),
                    0..13,
                ),
            ),
            1..14,
        ),
        selector in prop::sample::select(vec![
            "body",
            "document",
            "deeper",
            "layout, body, inset",
            "layout, property",
            "layout[Standard]:nth-match(2n), body",
            "body, text:change(inserted)",
            "document, body, layout, text",
            "body, inset[Foot] layout, property[emph]",
        ]),
        pad in prop::sample::select(vec![0usize, 261_919, 262_048, 262_138]),
        run in prop_oneof![Just(0usize), 65_490..65_560usize, 130_994..131_108usize],
        crlf in any::<bool>(),
        count in any::<bool>(),
    ) {
        let env = MutationSession::with_config(json!({"sourceLines":true}));
        let mut doc = format!(
            "#{}\n\\begin_document\n\\begin_header\n\\textclass article\n\\end_header\n\\begin_body\n",
            "x".repeat(pad)
        );
        if run != 0 {
            let long = "x".repeat(run);
            doc.push_str(&format!(
                "\\begin_layout Standard\n{long}東 \u{2003}\n  next\n{long}   \n\\end_layout\n"
            ));
        }
        for (depth, inside, marker, contents) in paragraphs {
            if marker {
                doc.push_str("\\change_inserted 1 71\n");
            }
            doc.push_str(&"\\begin_deeper\n".repeat(depth));
            doc.push_str(if inside {
                "\\begin_layout Standard\n"
            } else {
                "\\begin_layout Section\n"
            });
            doc.push_str(&contents.join("\n"));
            doc.push_str("\n\\end_layout\n   \n");
            doc.push_str(&"\\end_deeper\n".repeat(depth));
            if marker {
                doc.push_str("\\change_unchanged\n");
            }
        }
        doc.push_str("\\end_body\n\\end_document\n");
        let path = env.write_file(
            "body.lyx",
            &if crlf { doc.replace('\n', "\r\n") } else { doc },
        );
        let full = format!("{selector}, absent[Missing] ~ layout");
        let read = |selector| {
            let mut args = vec!["read", path_arg(&path), selector, "--text-only"];
            if count {
                args.push("--count");
            }
            env.run(&args)
        };
        let expected = read(&full);
        prop_assert!(expected.get("code").is_none(), "{}", expected);
        prop_assert_eq!(read(selector), expected, "{}", selector);
    }
}
