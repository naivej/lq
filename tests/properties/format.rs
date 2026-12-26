use crate::common::{MutationSession, path_arg};
use lq::{NodeKind, parse, parse_recovering, query, serialize};
use proptest::prelude::*;
use std::fs;

proptest! {
    #![proptest_config(crate::common::property_cases(256))]

    #[test]
    fn raw_preview_coordinates_count_only_line_feeds_even_after_trailing_cr(
        parts in prop::collection::vec(
            prop::sample::select(vec!["\n", "\r", "", "\r\n", "é", "\u{2028}🖉"]),
            0..150,
        ),
    ) {
        let text = parts.concat();
        let feeds = text.matches('\n').count();
        let pairs = text.matches("\r\n").count();
        let expected = if pairs == 0 {
            lq::LineEnding::Lf
        } else if pairs == feeds {
            lq::LineEnding::Crlf
        } else {
            lq::LineEnding::Mixed
        };
        prop_assert_eq!(lq::detect_line_ending(&text), expected);
        prop_assert_eq!(lq::count_lines(&text) as usize, feeds + 1);
    }

    // An opaque body may contain apparent commands and unbalanced delimiters.
    // Only its own terminator closes it. Preserve empty lines and trailing LF.
    #[test]
    fn round_trip_preserves_opaque_payloads_and_saved_line_numbers(
        opaque in prop::sample::select(vec!["preamble", "inset ERT", "inset Formula"]),
        content in prop::collection::vec(
            prop::sample::select(vec![
                "",
                "status open",
                "   ",
                "é字🙂",
                "\\series bold",
                "\\end_layout",
                "\\begin_body",
                "\\end_document",
                "\\begin_inset Foot",
                "\\change_deleted 8 72",
                "\\backslash",
            ]),
            1..14,
        ),
        spaces in 0..6usize,
        crlf in any::<bool>(),
        ends in 0..5usize,
        block in prop::sample::select(vec!["index Index", "branch Draft", "modules"]),
    ) {
        let key = block.split_whitespace().next().unwrap();
        let closer = opaque.split_whitespace().next().unwrap();
        let padding = "\n".repeat(spaces);
        let mut source = format!(
            "#LyX\n\\lyxformat 643\n\\begin_document\n\\begin_header\n\\{block}\nvalue\n\\end_{key}\n\\end_header\n\\begin_body\n{padding}\\begin_layout Standard\n\\begin_{opaque}\n"
        );
        let line = source.lines().count();
        source.push_str(&content.join("\n"));
        source.push_str(&format!(
            "\n\\end_{closer}\n\\end_layout\n\\end_body\n\\end_document{}",
            "\n".repeat(ends)
        ));
        let input = if crlf {
            source.replace('\n', "\r\n")
        } else {
            source.clone()
        };
        let doc = parse(&input, false).unwrap();
        let owner = query(&doc, closer).unwrap()[0];
        prop_assert_eq!(doc.line(owner), Some(line as u32));
        let children = &doc.node(owner).children;
        prop_assert_eq!(children.len(), content.len());
        for (i, &child) in children.iter().enumerate() {
            prop_assert_eq!(doc.line(child), Some((line + i + 1) as u32));
            let NodeKind::Text { text } = &doc.node(child).kind else {
                panic!("non-text opaque child")
            };
            prop_assert_eq!(text, content[i]);
        }
        prop_assert_eq!(serialize(&doc), source.clone());
        prop_assert_eq!(parse(&source, false).unwrap(), doc);
    }

    #[test]
    fn strict_and_preview_parsing_disagree_only_at_recoverable_boundaries(
        blanks in 0..15usize,
        header in any::<bool>(),
        crlf in any::<bool>(),
        extra in prop::sample::select(vec!["layout", "body", "deeper"]),
        depth in 1..6usize,
    ) {
        let mut source = if header {
            "#LyX\n".to_owned()
        } else {
            String::new()
        };
        source.push_str(&format!(
            "{}\\lyxformat 643\n\\begin_document\n\\begin_body\n{}",
            "\n".repeat(blanks),
            "\\begin_deeper\n".repeat(depth)
        ));
        let opener = source.lines().count() + 1;
        source.push_str("\\begin_layout Standard\nvisible\n");
        let missing_end = parse_recovering(&source).unwrap_err();
        prop_assert!(missing_end.message.contains("unexpectedly"));
        let bad = format!("{source}\\end_inset\n\\end_document");
        let error = parse_recovering(&bad).unwrap_err();
        prop_assert!(
            error.message.contains(&format!("line {}", opener + 2)),
            "{}",
            error.message
        );
        let full = format!("{source}\\end_document\nignored");
        let full = if crlf {
            full.replace('\n', "\r\n")
        } else {
            full
        };
        let error = parse(&full, false).unwrap_err();
        if header {
            prop_assert!(
                error.message.contains(&format!("line {}", opener + 2)),
                "{}",
                error.message
            );
        } else {
            prop_assert!(error.message.contains("header"));
        }
        let recovered = parse_recovering(&full).unwrap();
        prop_assert!(recovered.structure_recovered());
        prop_assert!(
            recovered
                .notes
                .iter()
                .any(|n| n.contains(&format!("line {opener})"))),
            "{:?}",
            recovered.notes
        );
        let canonical = serialize(&recovered.document);
        prop_assert!(canonical.contains("visible"));
        prop_assert!(!canonical.contains("ignored"));
        prop_assert_eq!(parse(&canonical, !header).unwrap(), recovered.document);
        let stray = format!("#LyX\n\\begin_document\n\\end_{extra}\n\\end_document");
        prop_assert!(parse(&stray, false).is_err());
        prop_assert!(parse_recovering(&stray).unwrap().structure_recovered());
    }

    // A clipped excerpt is a prefix even when a multi-byte character or a
    // paragraph boundary falls exactly across the budget.
    #[test]
    fn prefix_extraction_never_skips_a_character_to_fit_later_text(
        paragraphs in prop::collection::vec(
            prop::collection::vec(
                prop::sample::select(vec![
                    "字",
                    "🙂",
                    "x",
                    "é",
                    "                        ",
                    "a  ",
                    "\\change_inserted 1 100",
                    "\\change_deleted 2 111",
                    "\\change_unchanged",
                    "\\emph on",
                    "\\begin_inset Formula $é🙂$\n\\end_inset",
                    "\\begin_inset Foot\n\\begin_layout Plain Layout\n    🙂       x\n\\end_layout\n\\end_inset",
                    "\\begin_inset CommandInset ref\nreference \"é                 🙂\"\n\\end_inset",
                ]),
                1..9,
            ),
            1..5,
        ),
        open in any::<bool>(),
        limit in 0..140usize,
    ) {
        let mut source = String::from("\\begin_body\n");
        for paragraph in paragraphs {
            source.push_str("\\begin_layout Standard\n");
            for item in paragraph {
                source.push_str(item);
                source.push('\n');
            }
            source.push_str("\\end_layout\n");
        }
        source.push_str("\\end_body\n");
        let doc = parse(&source, true).unwrap();
        let body = query(&doc, "body").unwrap()[0];
        let full = lq::extract_all_text(&doc, body, usize::MAX, open);
        for budget in [
            limit,
            full.len() / 2,
            full.len(),
            full.len().saturating_sub(1),
        ] {
            let expected: String = full
                .chars()
                .scan(budget, |left, c| {
                    *left = left.checked_sub(c.len_utf8())?;
                    Some(c)
                })
                .collect();
            prop_assert_eq!(
                lq::extract_all_text(&doc, body, budget, open),
                expected,
                "{} @{} in {:?}",
                source,
                budget,
                full
            );
        }
    }
}

proptest! {
    #![proptest_config(crate::common::property_cases(12))]

    #[test]
    fn preview_identity_describes_the_saved_bytes_even_after_recovery(
        endings in prop::collection::vec(any::<bool>(), 1..12),
        blanks in 0usize..8,
        recover in any::<bool>(),
    ) {
        let env = MutationSession::new();
        let path = env.write_lyx(
            "mixed.lyx",
            "\\begin_layout Standard\nabc字\n\\end_layout\n",
            "\\textclass article\n",
        );
        let mut lines = fs::read_to_string(&path).unwrap();
        if recover {
            lines = lines.replace("\\end_layout\n", "");
        }
        let mut saved = String::new();
        for (line, pair) in lines
            .lines()
            .chain(std::iter::repeat_n("", blanks))
            .zip(endings.iter().cycle())
        {
            saved.push_str(line);
            saved.push_str(if *pair { "\r\n" } else { "\n" });
        }
        fs::write(&path, &saved).unwrap();
        let preview = env.run(&["preview", path_arg(&path)]);
        let source = &preview["source"];
        let hash = lq::hash_text(&saved);
        prop_assert_eq!(&source["diskHash"], hash.as_str(), "{}", preview);
        prop_assert_eq!(
            source["lineCount"].as_u64().unwrap() as usize,
            saved.split('\n').count()
        );
        let pairs = saved.matches("\r\n").count();
        let kind = if pairs == 0 {
            "lf"
        } else if pairs == saved.matches('\n').count() {
            "crlf"
        } else {
            "mixed"
        };
        prop_assert_eq!(&source["lineEnding"], kind);
        let recovered = preview["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["code"] == "PREVIEW_RECOVERED");
        prop_assert_eq!(recovered, recover);
        prop_assert_eq!(fs::read_to_string(&path).unwrap(), saved);
    }

    #[test]
    fn unreadable_utf8_and_unclosed_blocks_are_errors_without_partial_writes(
        lines in 0..12usize,
        invalid in any::<bool>(),
        byte in 0xf5..=0xffu8,
    ) {
        let env = MutationSession::new();
        let mut bytes =
            format!("#LyX\n{}\\begin_layout Standard\nbody", "\n".repeat(lines)).into_bytes();
        if invalid {
            bytes.push(byte);
        }
        let file = env.work.path().join("corrupted.lyx");
        fs::write(&file, &bytes).unwrap();
        let path = path_arg(&file);
        for command in [
            vec!["read", path, "layout"],
            vec!["delete", path, "layout"],
            vec!["set", path, "layout", "new"],
        ] {
            let result = env.run(&command);
            prop_assert_eq!(result["code"].as_str(), Some("PARSE_ERROR"));
            let expected = if invalid {
                "UTF-8".into()
            } else {
                format!("line {}", lines + 2)
            };
            prop_assert!(result["message"].as_str().unwrap().contains(&expected));
            prop_assert_eq!(fs::read(&file).unwrap(), bytes.clone());
        }
    }

    // The source scanner serves both the streaming commands and editable
    // trees. It must stop before any command walks an unsafe nesting depth.
    #[test]
    fn excessive_nesting_is_rejected_before_any_walk_or_save(
        depth in 257..3200usize,
        tag in prop::sample::select(vec![
            "\\begin_deeper",
            "\\branch Draft",
            "\\begin_inset Box Frameless",
        ]),
    ) {
        let env = MutationSession::new();
        let close = match tag {
            "\\begin_deeper" => "\\end_deeper",
            "\\branch Draft" => "\\end_branch",
            _ => "\\end_inset",
        };
        let body = format!(
            "{}\\begin_layout Standard\nkept\n\\end_layout\n{}",
            format!("{tag}\n").repeat(depth),
            format!("{close}\n").repeat(depth)
        );
        let file = env.write_lyx("deep.lyx", &body, "");
        let path = path_arg(&file);
        let before = fs::read(&file).unwrap();
        for args in [
            vec!["read", path, "layout", "--count"],
            vec!["preview", path],
            vec!["delete", path, "layout"],
        ] {
            let result = env.run(&args);
            prop_assert_eq!(&result["code"], "PARSE_ERROR", "{:?} {}", args, result);
            prop_assert!(result["message"].as_str().unwrap().contains("nested"));
            prop_assert_eq!(&fs::read(&file).unwrap(), &before);
        }
    }

    #[test]
    fn deep_but_supported_previews_render_the_innermost_paragraph(
        depth in 32..127usize,
        word in "[a-z]{8,14}",
    ) {
        let env = MutationSession::new();
        let body = format!(
            "\\begin_layout Standard\n{}{word}\n{}\\end_layout\n",
            "\\begin_inset Box Frameless\nstatus open\n\n\\begin_layout Plain Layout\n"
                .repeat(depth),
            "\\end_layout\n\n\\end_inset\n".repeat(depth)
        );
        let file = env.write_lyx("many.lyx", &body, "");
        let result = env.run(&["preview", path_arg(&file)]);
        prop_assert!(
            result["html"].as_str().is_some_and(|s| s.contains(&word)),
            "{}",
            result["message"]
        );
    }

    #[test]
    fn never_save_a_footnote_that_would_make_the_paragraph_unreadable(
        text in "[a-zé字]{1,15}",
        tracking in any::<bool>(),
        position in prop::sample::select(vec!["append", "prepend"]),
    ) {
        let env = if tracking {
            MutationSession::tracked("Alice")
        } else {
            MutationSession::new()
        };
        // Document, body, Standard and 126 box/paragraph pairs make 255.
        let body = format!(
            "\\begin_layout Standard\n{}inside\n{}\\end_layout\n",
            "\\begin_inset Box Frameless\nstatus open\n\n\\begin_layout Plain Layout\n".repeat(126),
            "\\end_layout\n\n\\end_inset\n".repeat(126)
        );
        let file = env.write_lyx("limit.lyx", &body, "");
        let path = path_arg(&file);
        let original = fs::read(&file).unwrap();
        let set = env.run(&["set", path, "layout:last", "kept"]);
        prop_assert_eq!(&set["modified_nodes"], 1, "{}", set);
        let before = fs::read(&file).unwrap();
        let result = env.run(&["insert", path, "layout:last", position, "--footnote", &text]);
        prop_assert_eq!(&result["code"], "WRITE_ERROR", "{}", result);
        prop_assert!(result["message"].as_str().unwrap().contains("nested"));
        prop_assert_eq!(fs::read(&file).unwrap(), before);
        let restored = env.run(&["undo", path]);
        prop_assert_eq!(&restored["method"], "snapshot", "{}", restored);
        prop_assert_eq!(fs::read(&file).unwrap(), original);
    }
}
