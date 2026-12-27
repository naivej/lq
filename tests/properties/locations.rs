use super::*;
use proptest::prelude::*;

fn lines(path: &Path, tag: &str) -> Vec<usize> {
    fs::read_to_string(path)
        .unwrap()
        .lines()
        .enumerate()
        .filter_map(|(i, row)| row.starts_with(tag).then_some(i + 1))
        .collect()
}

fn records(rows: &serde_json::Value) -> Vec<usize> {
    rows.as_array()
        .unwrap()
        .iter()
        .map(|row| row["line"].as_u64().unwrap() as usize)
        .collect()
}

fn line_endings(path: &Path, crlf: bool) {
    if crlf {
        let contents = fs::read_to_string(path).unwrap();
        fs::write(path, contents.replace('\n', "\r\n")).unwrap();
    }
}

fn assert_stream_matches_columns(env: &MutationSession, args: &[&str]) {
    let columns = ("LQ_PREVIEW_FORMAT", "lyx-preview/columns-1");
    let assets = ("LQ_PREVIEW_ASSET_DIR", path_arg(env.work.path()));
    let stream = ("LQ_PREVIEW_HTML", "raw-1");
    let expected = env.run_env(args, &[assets, columns]);
    let transfer = crate::common::run_cli_with_env(
        args,
        &env.home,
        env.work.path(),
        &[assets, columns, stream],
    );
    assert_eq!(transfer.code, 0);
    let (html, trailer) = transfer.stdout.rsplit_once('\0').unwrap();
    let mut decoded: serde_json::Value = serde_json::from_str(trailer).unwrap();
    assert_eq!(decoded["html"].as_str(), Some(""));
    let length = decoded.as_object_mut().unwrap().remove("htmlBytes");
    assert_eq!(length, Some(json!(html.len())));
    decoded["html"] = html.into();
    assert_eq!(decoded, expected);
}

proptest! {
    #![proptest_config(crate::common::property_cases(12))]

    // There may be a long span of unchanged bytes between two writes,
    // even when their paragraphs are next to one another in the selector.
    #[test]
    fn separated_writes_keep_intervening_batches_and_seek_to_each_changed_span(
        before in 0usize..37,
        width in prop::sample::select(vec![65535usize, 131072, 262145]),
        gap in 0usize..10,
        unit in prop::sample::select(vec!["x", "é", "字", "😀"]),
        replacement in prop::sample::select(vec!["NEW", "é!", "字", "A", "longer"]),
        trailing in any::<bool>(),
    ) {
        let env = MutationSession::new();
        let paragraph = |text: &str| format!("\\begin_layout Standard\n{text}\n\\end_layout\n");
        let spacer = paragraph(&unit.repeat(width / unit.len() + gap));
        let mut body = paragraph(&"p".repeat(before));
        for _ in 0..2 {
            body.push_str(&paragraph("OLD"));
            body.push_str(&spacer);
        }
        body.push_str(&paragraph("OLD"));
        if trailing {
            body.push_str(&spacer);
        }
        let file = env.write_lyx("batch.lyx", &body, "");
        let input = path_arg(&file);
        let initial = fs::read_to_string(&file).unwrap();
        let edit = env.run(&["set", input, "layout", replacement, "--find", "OLD"]);
        prop_assert_eq!(&edit["modified_nodes"], 3, "{}", edit);
        let expected = initial.replace("OLD", replacement);
        let path = env
            .home
            .path()
            .join(".lq/undo")
            .join(format!("{}.json", lq::hash_text(&expected)));
        prop_assert!(path.is_file());
        prop_assert!(fs::read_to_string(&file).unwrap() == expected);
        let undo = env.run(&["undo", input]);
        prop_assert_eq!(&undo["method"], "snapshot", "{}", undo);
        prop_assert!(fs::read_to_string(&file).unwrap() == initial);
    }

    // Flushes can separate a directive from its value, a UTF-8 run
    // from the next separator or a layout from its closing marker.
    #[test]
    fn large_saved_revisions_share_the_same_bytes_hash_and_reported_lines(
        boundary in prop::sample::select(vec![65536usize, 131072, 262144, 524288]),
        delta in 0..15usize,
        unit in prop::sample::select(vec!["a", "é", "字", "🗒", "The first line\n"]),
        crlf in any::<bool>(),
        trailing in 0..5usize,
        tracking in any::<bool>(),
    ) {
        let env = MutationSession::with_config(json!({
            "trackChanges": tracking, "authorName": "Alice", "sourceLines": true
        }));
        let prefix = unit.repeat(boundary / unit.len() + delta - 7);
        let body = format!(
            "\\begin_layout Standard\n{prefix}\n\\end_layout\n\n\\begin_layout Standard\nold\n\\end_layout\n"
        );
        let file = env.write_lyx("buffer.lyx", &body, "\\textclass article\n");
        let mut text = fs::read_to_string(&file).unwrap();
        text = text.trim_end().to_owned() + &"\n".repeat(trailing);
        fs::write(&file, &text).unwrap();
        line_endings(&file, crlf);
        let input = path_arg(&file);
        let set = env.run(&["set", input, "layout:last", "new\nsecond line"]);
        prop_assert_eq!(&set["modified_nodes"], 1, "{}", set);
        let saved = fs::read_to_string(&file).unwrap();
        prop_assert!(saved.contains(&prefix));
        prop_assert!(saved.contains("second line"));
        prop_assert_eq!(lq::serialize(&lq::parse(&saved,false).unwrap()), saved.clone());
        let key = format!("{}.json", lq::hash_text(&saved));
        prop_assert!(env.home.path().join(".lq/undo").join(key).is_file());
        let line = *lines(&file, "\\begin_layout Standard").last().unwrap();
        prop_assert_eq!(records(&set["changes"]), vec![line]);
        let reverted = env.run(&["undo",input]);
        prop_assert_eq!(&reverted["method"], "snapshot", "{}", reverted);
        prop_assert_eq!(fs::read_to_string(&file).unwrap(), text);
    }

    #[test]
    fn overlapping_union_edits_and_undo_point_at_distinct_saved_lines(
        pads in prop::collection::vec(0usize..5, 1..8),
        extra in 1usize..6,
        crlf in any::<bool>(),
        reversed in any::<bool>(),
    ) {
        let env = MutationSession::with_config(json!({"sourceLines":true}));
        let mut body = String::new();
        for (i, count) in pads.iter().enumerate() {
            body.push_str(&format!(
                "{}\\begin_layout Standard\nbefore {i}\n\\end_layout\n",
                "\n".repeat(*count)
            ));
        }
        let file = env.write_lyx("overlap.lyx", &body, "\\textclass article\n");
        line_endings(&file, crlf);
        let path = path_arg(&file);
        let original = fs::read_to_string(&file).unwrap().replace("\r\n", "\n");
        let selector = if reversed {
            "layout:last, layout:nth-match(even), layout:first, layout:nth-match(odd)"
        } else {
            "layout:nth-match(odd), layout:nth-match(even), layout:last"
        };
        let expected = lines(&file, "\\begin_layout Standard");
        let read = env.run(&["read", path, selector]);
        prop_assert_eq!(records(&read["data"]), expected.clone());
        // Structural reads merge arms in saved order. Edits and their
        // same-depth snapshots retain the first occurrence in selector order.
        let n = pads.len();
        let odds = (0..n).step_by(2);
        let evens = (1..n).step_by(2);
        let order: Vec<_> = if reversed {
            std::iter::once(n - 1)
                .chain(evens.chain(odds).filter(|&i| i != n - 1))
                .collect()
        } else {
            odds.chain(evens).collect()
        };
        let report = |lines: &[usize]| order.iter().map(|&i| lines[i]).collect::<Vec<_>>();
        let replacement = format!("Changed\n{}", "second line\n".repeat(extra).trim_end());
        let edit = env.run(&["set", path, selector, "--replace-all", &replacement]);
        prop_assert_eq!(&edit["modified_nodes"], pads.len());
        prop_assert_eq!(
            records(&edit["changes"]),
            report(&lines(&file, "\\begin_layout Standard"))
        );
        let restored = env.run(&["undo", path]);
        prop_assert_eq!(&restored["method"], "snapshot");
        prop_assert_eq!(records(&restored["changes"]), report(&expected));
        prop_assert_eq!(
            fs::read_to_string(&file).unwrap().replace("\r\n", "\n"),
            original
        );
    }

    #[test]
    fn change_markers_and_replay_keep_their_surviving_owners(
        selected in 1usize..6,
        after in 0usize..6,
        crlf in any::<bool>(),
        word in "[A-Z]{1,20}",
    ) {
        let env = MutationSession::with_config(
            json!({"sourceLines":true, "trackChanges":true, "authorName":"Alice"}),
        );
        let body = "\\begin_layout Standard\nold\n\\end_layout\n".repeat(selected + after);
        let path = env.write_lyx("changes.lyx", &body, "\\textclass article\n");
        line_endings(&path, crlf);
        let file = path_arg(&path);
        let owner = format!("layout:nth-match({selected})");
        let set = env.run(&["set", file, &format!("{owner} text"), &word]);
        prop_assert_eq!(&set["modified_nodes"], 1);
        prop_assert!(set["changes"][0].get("line").is_none());
        let changes = env.run(&["outline", file, "change"]);
        let markers: Vec<_> = ["\\change_deleted ", "\\change_inserted "]
            .iter()
            .flat_map(|tag| lines(&path, tag))
            .collect();
        prop_assert_eq!(markers.len(), 2);
        prop_assert_eq!(records(&changes["items"]), markers);
        let undo = env.run(&["undo", file, &owner]);
        prop_assert_eq!(&undo["method"], "replay");
        let line = lines(&path, "\\begin_layout Standard")[selected - 1];
        prop_assert_eq!(records(&undo["changes"]), vec![line, line]);
        let inserted = env.run(&[
            "insert", file, &owner, "before", "--layout", "Standard", "--text", "inserted",
        ]);
        let shifted = lines(&path, "\\begin_layout Standard")[selected];
        prop_assert_eq!(&inserted["changes"][0]["line"], shifted);
    }

    #[test]
    fn aligned_row_starts_can_share_a_line_and_labels_keep_their_own_lines(
        splits in prop::collection::vec((any::<bool>(), any::<bool>()), 2..9),
        crlf in any::<bool>(),
        pads in 0usize..8,
    ) {
        let env = MutationSession::with_config(json!({"sourceLines":true}));
        let head = "\\begin_inset Formula \\begin{align}";
        let mut body = format!("{}\\begin_layout Standard\n{head}\n", "\n".repeat(pads));
        for (i, &(label_break, row_break)) in splits.iter().enumerate() {
            body.push_str(&format!("x_{{{i}}}&={i}"));
            if label_break {
                body.push('\n');
            }
            body.push_str(&format!("\\label{{eq:r{i}}}"));
            if i + 1 < splits.len() {
                body.push_str("\\\\");
                if row_break {
                    body.push('\n');
                }
            }
        }
        body.push_str("\n\\end{align}\n\\end_inset\n\\end_layout\n");
        let path = env.write_lyx("align.lyx", &body, "\\textclass article\n");
        line_endings(&path, crlf);
        let saved = fs::read_to_string(&path).unwrap();
        let locate = |key: &str| saved.lines().position(|line| line.contains(key)).unwrap() + 1;
        let file = path_arg(&path);
        let equations = env.run(&["outline", file, "equation"]);
        prop_assert_eq!(&equations["items"][0]["line"], locate(head));
        let rows = records(&equations["items"][0]["children"]);
        prop_assert_eq!(rows.len(), splits.len());
        let audit = env.run(&["outline", file, "label"]);
        let labels = audit["labels"].as_array().unwrap();
        for (i, line) in rows.into_iter().enumerate() {
            let key = format!("eq:r{i}");
            prop_assert_eq!(line, locate(&format!("x_{{{i}}}")));
            let label = labels.iter().find(|l| l["key"] == key).unwrap();
            prop_assert_eq!(&label["line"], locate(&key));
        }
    }

    #[test]
    fn repeated_input_uses_occurrence_specific_numbers_ids_and_parent_lines(
        count in 2usize..7,
        crlf in any::<bool>(),
        recurse in any::<bool>(),
        gap in 0usize..5,
    ) {
        use std::collections::HashSet;
        let env = MutationSession::with_config(json!({"sourceLines":true}));
        let layout = env.write_file("layouts/article.layout",
            "Style Standard\n Align Block\nEnd\nStyle Section\n LabelType Counter\n LabelCounter section\n TocLevel 1\nEnd\n");
        env.run(&[
            "init",
            "--global",
            "--layouts-dir",
            path_arg(layout.parent().unwrap()),
        ]);
        let input = |file: &str| {
            format!(
                "\\begin_layout Standard\n\\begin_inset CommandInset include\nLatexCommand input\nfilename \"{file}\"\n\\end_inset\n\\end_layout\n"
            )
        };
        let header = "\\textclass article\n";
        let mut child_body = format!(
            "{}\\begin_layout Section\nShared heading\n\\end_layout\n",
            "\n".repeat(gap)
        );
        child_body.push_str("\\begin_layout Standard\nBefore revision\n\\end_layout\n");
        if recurse {
            child_body.push_str(&input("master.lyx"));
        }
        let child = env.write_lyx("shared.lyx", &child_body, header);
        line_endings(&child, crlf);
        let root_body: String = (0..count)
            .map(|i| {
                input(if i % 2 == 0 {
                    "shared.lyx"
                } else {
                    "./shared.lyx"
                })
            })
            .collect();
        let root = env.write_lyx("master.lyx", &root_body, header);
        line_endings(&root, !crlf);
        let via = lines(&root, "\\begin_inset CommandInset include");
        for revision in ["Before revision", "After revision"] {
            let saved = fs::read_to_string(&child)
                .unwrap()
                .replace("Before revision", revision);
            fs::write(&child, &saved).unwrap();
            let hash = lq::hash_text(&saved);
            let result = env.run(&["preview", path_arg(&root)]);
            validate_live_response(&result).unwrap();
            let html = result["html"].as_str().unwrap();
            prop_assert_eq!(html.matches(revision).count(), count);
            let mut ids = HashSet::new();
            let mut pointers = Vec::new();
            for token in result["tokens"].as_array().unwrap() {
                prop_assert!(ids.insert(token["id"].as_str().unwrap()));
                let bundle = &token["bundle"];
                if bundle.get("file").is_none() {
                    continue;
                }
                prop_assert_eq!(&bundle["diskHash"], hash.as_str());
                if bundle["selector"]
                    .as_str()
                    .unwrap()
                    .starts_with("layout[Section]")
                {
                    prop_assert_eq!(
                        &bundle["line"],
                        saved_line(&child, "\\begin_layout Section")
                    );
                    let pos = pointers.len() + 1;
                    let owner = format!("inset[CommandInset include]:nth-match({pos})");
                    prop_assert_eq!(&bundle["via"]["selector"], owner.as_str());
                    pointers.push(bundle["via"]["line"].as_u64().unwrap() as usize);
                }
            }
            prop_assert_eq!(&pointers, &via);
            for number in 1..=count {
                let numbered =
                    format!("<span class=\"heading-number\">{number} </span>Shared heading");
                prop_assert!(html.contains(&numbered), "{}", html);
            }
        }
    }

    #[test]
    fn each_change_uses_the_author_table_of_the_file_that_contains_it(
        id in 1i32..99999,
        shared_id in any::<bool>(),
        repeated in 1usize..4,
        ambiguous in any::<bool>(),
    ) {
        // LyX 2.5.0 exports each input with its own \lyxadded{author},
        // even where the same number is declared differently in the master.
        let env = MutationSession::with_config(json!({"sourceLines":true}));
        let child_id = if shared_id { id } else { id + 1 };
        let mut header = format!("\\textclass article\n\\author {child_id} \"Carol\"\n");
        if ambiguous {
            header.push_str(&format!("\\author {child_id} \"Dan\"\n"));
        }
        let change = |who, what: &str| {
            format!(
                "\\begin_layout Standard\n\\change_inserted {who} 1700000000\n{what}\n\\change_unchanged\n\\end_layout\n"
            )
        };
        let leaf = env.write_lyx("leaf.lyx", &change(child_id, "child"), &header);
        let input = "\\begin_layout Standard\n\\begin_inset CommandInset include\nLatexCommand input\nfilename \"leaf.lyx\"\n\\end_inset\n\\end_layout\n";
        let root = env.write_lyx(
            "master.lyx",
            &(change(id, "before") + &input.repeat(repeated) + &change(id, "after")),
            &format!("\\textclass article\n\\author {id} \"Alice\"\n"),
        );
        let result = env.run(&["preview", path_arg(&root)]);
        let live = validate_live_response(&result).unwrap();
        prop_assert_eq!(live.changes.len(), repeated + 2);
        let author = if ambiguous {
            format!("Author {child_id}")
        } else {
            "Carol".into()
        };
        for (i, entry) in live.changes.iter().enumerate() {
            let child = (1..=repeated).contains(&i);
            let expected = if child { author.as_str() } else { "Alice" };
            prop_assert_eq!(&entry.author, expected);
            let token = live
                .tokens
                .iter()
                .find(|token| token.id == entry.anchor_id)
                .unwrap();
            if child {
                prop_assert_eq!(token.bundle.file.as_deref(), leaf.to_str());
            } else {
                prop_assert!(token.bundle.file.is_none());
            }
        }
        prop_assert_eq!(live.html.matches("change-author-0").count(), 2);
        prop_assert_eq!(live.html.matches("change-author-1").count(), repeated);
    }

    // The host can request columns. Expanding them in order must reconstruct
    // every public token, including nested and repeated Include boundaries.
    #[test]
    fn preview_columns_round_trip_every_owner_and_its_immediate_parent(
        enabled in any::<bool>(),
        order in prop::collection::vec(0..6u8, 1..10),
        paragraphs in 1..8usize,
    ) {
        let env = MutationSession::with_config(json!({"sourceLines":enabled}));
        let parent = "\\begin_layout Standard\nMaster\n\\end_layout\n";
        let line = "\\begin_layout Itemize\n\\change_inserted 3 7\nEntry\n\\change_unchanged\n\\end_layout\n";
        let include = |name| {
            format!(
                "\\begin_layout Standard\n\\begin_inset CommandInset include\nLatexCommand input\nfilename \"{name}.lyx\"\n\\end_inset\n\\end_layout\n"
            )
        };
        let header = "\\textclass article\n\\author 3 \"Carol\"\n";
        env.write_lyx("文 é.lyx", &line.repeat(paragraphs), header);
        env.write_lyx(
            "chapter.lyx",
            &(parent.to_owned() + &include("文 é") + line),
            header,
        );
        let pieces = [
            parent.to_owned(),
            line.to_owned(),
            include("chapter"),
            include("文 é"),
            "\\begin_layout Standard\n\\change_deleted 3 0\nRemoved\n\\end_layout\n".to_owned(),
            "\\begin_layout Standard\n\\change_inserted 4 9223372036854775807\n\\begin_inset Foot\n\\begin_layout Plain Layout\n\\change_deleted 3 12\nNote\n\\end_layout\n\\end_inset\nmore\n\\end_layout\n".to_owned(),
        ];
        let body = order
            .into_iter()
            .map(|i| pieces[i as usize].as_str())
            .collect::<String>();
        let file = env.write_lyx(
            "master.lyx",
            &body,
            "\\textclass article\n\\author 3 \"张\"\n",
        );
        let args = ["preview", path_arg(&file)];
        let expected = env.run(&args);
        let directory = path_arg(env.work.path());
        let requested = ("LQ_PREVIEW_FORMAT", "lyx-preview/columns-1");
        let output = ("LQ_PREVIEW_ASSET_DIR", directory);
        // Existing extensions only set the directory. A stray format variable
        // alone must also leave the public response untouched.
        prop_assert_eq!(env.run_env(&args, &[output]), expected.clone());
        prop_assert_eq!(env.run_env(&args, &[requested]), expected.clone());
        let mut compact = env.run_env(&args, &[output, requested]);
        prop_assert_eq!(&compact["contract"], requested.1);
        let columns = &compact["tokens"];
        let ids = columns["ids"].as_array().unwrap();
        let selectors = columns["selectors"].as_array().unwrap();
        prop_assert_eq!(ids.len(), selectors.len());
        prop_assert!(ids.iter().any(serde_json::Value::is_number));
        prop_assert_eq!(columns.get("lines").is_some(), enabled);
        let mut literal = "";
        let mut tokens: Vec<_> = ids
            .iter()
            .zip(selectors)
            .enumerate()
            .map(|(i, (id, selector))| {
                let id = match id.as_i64() {
                    Some(code) if code < 0 => format!("change-{}", -code),
                    Some(code) => format!("tok-{code}"),
                    None => id.as_str().unwrap().to_owned(),
                };
                let selector = match selector.as_u64() {
                    None => {
                        literal = selector.as_str().unwrap();
                        literal.to_owned()
                    }
                    Some(0) => literal.to_owned(),
                    Some(n) => format!(
                        "{}:nth-match({n})",
                        literal.rsplit_once(":nth-match(").unwrap().0
                    ),
                };
                let mut bundle = json!({"selector":selector});
                if let Some(line) = columns["lines"][i].as_u64() {
                    bundle["line"] = line.into();
                }
                json!({"id": id, "bundle":bundle})
            })
            .collect();
        let mut previous_end = 0;
        for range in columns["includes"].as_array().unwrap() {
            let start = range["start"].as_u64().unwrap() as usize;
            let end = range["end"].as_u64().unwrap() as usize;
            prop_assert!(start >= previous_end && start < end);
            previous_end = end;
            for row in &mut tokens[start..end] {
                for key in ["file", "via", "diskHash"] {
                    row["bundle"][key] = range[key].clone();
                }
            }
        }
        compact["tokens"] = tokens.into();
        let marks = &compact["changes"];
        prop_assert_eq!(&marks["markedDisclosures"], &json!(true));
        let by = marks["by"].as_array().unwrap();
        let breaks = marks["breaks"].as_array().unwrap();
        let authors = marks["authors"].as_array().unwrap();
        prop_assert_eq!(marks["ts"].as_array().unwrap().len(), by.len());
        prop_assert_eq!(marks["snippets"].as_array().unwrap().len(), by.len());
        let mut changes = Vec::new();
        for (i, slot) in by.iter().enumerate() {
            let code = slot.as_i64().unwrap();
            let ordinal = i + 1;
            let mut change = json!({
                "ordinal":ordinal, "anchorId":format!("change-{ordinal}"),
                "author": authors[code.unsigned_abs() as usize - 1],
                "type": if code < 0 { "deleted" } else { "inserted" },
                "ts":marks["ts"][i], "snippet":marks["snippets"][i],
            });
            if breaks.contains(&json!(ordinal)) {
                change["paragraph_break"] = true.into();
            }
            changes.push(change);
        }
        compact["changes"] = changes.into();
        compact["contract"] = expected["contract"].clone();
        prop_assert_eq!(compact, expected);
    }

    #[test]
    fn streamed_body_and_metadata_reassemble_exactly_across_open_lists_and_child_files(
        rows in 10..420usize,
        section in 1..22usize,
        text in prop::collection::vec(
            prop::sample::select(vec!["\0", "æ", "𝔸", "<&'\"", " ", "typography", "{json}"]),
            1..9,
        ),
        locations in any::<bool>(),
    ) {
        let env = MutationSession::with_config(json!({"sourceLines":locations}));
        let word = text.concat().repeat(5);
        let mut body = String::new();
        for i in 0..rows {
            if i.is_multiple_of(section) {
                body.push_str(&format!(
                    "\\begin_layout Section\nHeading {i}\n\\end_layout\n"
                ));
            }
            body.push_str(&format!("\\begin_layout Itemize\nLabel {i}\n\\change_inserted 1 42\nA{word}B\n\\change_unchanged\n\\end_layout\n"));
        }
        let header = "\\textclass article\n\\author 1 \"Alice\"\n";
        env.write_lyx("end.lyx", PARAGRAPHS, header);
        body.push_str("\\begin_layout Standard\n\\begin_inset CommandInset include\nLatexCommand input\nfilename \"end.lyx\"\n\\end_inset\n\\end_layout\n");
        let master = env.write_lyx("mixed.lyx", &body, header);
        let args = ["preview", path_arg(&master)];
        let columns = ("LQ_PREVIEW_FORMAT", "lyx-preview/columns-1");
        let assets = ("LQ_PREVIEW_ASSET_DIR", path_arg(env.work.path()));
        let stream = ("LQ_PREVIEW_HTML", "raw-1");
        assert_stream_matches_columns(&env, &args);

        // A stray request must never change the normal or older extension contracts.
        let old = env.run_env(&args, &[assets, stream]);
        prop_assert_eq!(old, env.run_env(&args, &[columns, stream]));
    }

    #[test]
    fn a_saved_preview_reuses_only_identical_index_columns(
        n in 1usize..85,
        change in 0u8..6,
        value in "[a-z字🦜]{1,8}",
        locations in any::<bool>(),
    ) {
        let env = MutationSession::with_config(json!({"sourceLines":locations}));
        let header = "\\textclass article\n\\author 1 \"Alice\"\n";
        let item = "\\begin_layout Standard\nFront\n\\change_inserted 1 99\nWord\n\\change_unchanged\n\\end_layout\n";
        let body = item.repeat(n);
        let path = env.write_lyx("preview.lyx", &body, header);
        let args = ["preview", path_arg(&path)];
        let columns = ("LQ_PREVIEW_FORMAT", "lyx-preview/columns-1");
        let assets = ("LQ_PREVIEW_ASSET_DIR", path_arg(env.work.path()));
        let stream = ("LQ_PREVIEW_HTML", "raw-1");
        let read = |offer: &str| {
            let frame = crate::common::run_cli_with_env(
                &args,
                &env.home,
                env.work.path(),
                &[assets, columns, stream, ("LQ_PREVIEW_INDEXES", offer)],
            );
            assert_eq!(frame.code, 0);
            let (html, tail) = frame.stdout.rsplit_once('\0').unwrap();
            let mut data: serde_json::Value = serde_json::from_str(tail).unwrap();
            assert_eq!(
                data.as_object_mut().unwrap().remove("htmlBytes"),
                Some(json!(html.len()))
            );
            data["html"] = html.into();
            let fields: std::collections::HashMap<&str, &serde_json::value::RawValue> =
                serde_json::from_str(tail).unwrap();
            let keys = ["tokens", "changes"].map(|field| lq::hash_text(fields[field].get()));
            (data, keys)
        };
        let (first, keys) = read("keys-1::");
        let offer = format!("keys-1:{}:{}", keys[0], keys[1]);
        let edited = match change {
            0 => body.replacen("Front", &value, 1),
            1 => body.replacen("Word", &value, 1),
            2 => body.replacen("99", "999", 1),
            3 => body.replacen("Standard", "Itemize", 1),
            4 => format!("{PARAGRAPHS}{body}"),
            _ => body.replacen("Front", "Front\nNew line", 1),
        };
        env.write_lyx("preview.lyx", &edited, header);
        let complete = env.run_env(&args, &[assets, columns]);
        let (mut next, _) = read(&offer);
        for (field, key) in ["tokens", "changes"].into_iter().zip(keys) {
            let same = first[field] == complete[field];
            prop_assert_eq!(next[field].get("reuse").is_some(), same);
            if same {
                prop_assert_eq!(next[field]["reuse"].as_str(), Some(key.as_str()));
                prop_assert_eq!(
                    next[field]["bytes"].as_u64().unwrap() as usize,
                    serde_json::to_vec(&complete[field]).unwrap().len()
                );
                next[field] = first[field].clone();
            }
        }
        prop_assert_eq!(next, complete);
        prop_assert_eq!(
            read("invalid").0,
            env.run_env(&args, &[assets, columns, ("LQ_PREVIEW_INDEXES", &offer)])
        );
    }

    #[test]
    fn nested_large_siblings_stream_in_order_and_preserve_change_boundaries(
        sizes in prop_oneof![
            prop::collection::vec(16384usize..21000, 2..5),
            (0..5usize, 0..5usize, 25_000usize..75_000).prop_map(|(before, after, large)| {
                let mut sizes = vec![50; before + after + 1];
                sizes[before] = large;
                sizes
            }),
        ],
        depth in 1usize..38,
        title in any::<bool>(),
    ) {
        let env = MutationSession::with_config(json!({"sourceLines":true}));
        let mut body = String::new();
        for (i, size) in sizes.into_iter().enumerate() {
            let text = "🦜".repeat(size);
            body.push_str(&format!(
                "Before{i}\n\\begin_inset Foot\nstatus open\n\n\\begin_layout Plain Layout\n\\change_inserted 1 123\nPart{i} {text} <&>\n\\change_unchanged\n\\end_layout\n\\end_inset\nAfter{i}\n"
            ));
        }
        let open = "\\begin_inset Box Frameless\nstatus open\n\n\\begin_layout Plain Layout\n"
            .repeat(depth);
        let close = "\\end_layout\n\\end_inset\n".repeat(depth);
        let outer = if title { "Title" } else { "Standard" };
        let document = env.write_lyx(
            "nested.lyx",
            &format!("\\begin_layout {outer}\n{open}{body}{close}\\end_layout\n{PARAGRAPHS}"),
            "\\textclass article\n\\author 1 \"Alice\"\n",
        );
        assert_stream_matches_columns(&env, &["preview", path_arg(&document)]);
    }

    // A generated owner can use its id directly. Named destinations and
    // secondary references in listings or Description keep their mapping.
    #[test]
    fn compact_page_owners_and_alignment_expand_to_the_original_markup(
        rows in prop::collection::vec(
            (
                prop::sample::select(vec!["Standard", "Itemize", "Section", "Description"]),
                prop::sample::select(vec!["left", "right", "block", "center", "layout"]),
                prop::sample::select(vec!["inserted", "deleted"]),
                any::<bool>(),
            ),
            1..15,
        ),
        indent in any::<bool>(),
        justify in any::<bool>(),
    ) {
        let env = MutationSession::with_config(json!({"sourceLines":true}));
        let mut body = String::new();
        for (i, (layout, align, kind, foot)) in rows.iter().enumerate() {
            let inner = if *foot {
                "\\begin_inset Foot\nstatus collapsed\n\\begin_layout Plain Layout\n\\change_inserted 1 9\nNested\n\\change_unchanged\n\\end_layout\n\\end_inset\n"
            } else {
                ""
            };
            body.push_str(&format!(
                "\\begin_layout {layout}\n\\align {align}\n\\change_{kind} 1 {i}\nTerm {i}\n{inner}\\change_unchanged\n\\end_layout\n"
            ));
        }
        let separation = if indent { "indent" } else { "skip" };
        let header = format!(
            "\\textclass article\n\\author 1 \"Reviewer\"\n\\paragraph_separation {separation}\n\\justification {justify}\n"
        );
        let file = env.write_lyx("compact.lyx", &body, &header);
        let args = ["preview", path_arg(&file)];
        let columns = ("LQ_PREVIEW_FORMAT", "lyx-preview/columns-1");
        let assets = ("LQ_PREVIEW_ASSET_DIR", path_arg(env.work.path()));
        let owners = ("LQ_PREVIEW_DOM", "owners-1");
        let raw = ("LQ_PREVIEW_HTML", "raw-1");
        let expected = env.run_env(&args, &[assets, columns]);
        prop_assert_eq!(&env.run_env(&args, &[assets, columns, owners]), &expected);
        let transfer = crate::common::run_cli_with_env(
            &args,
            &env.home,
            env.work.path(),
            &[assets, columns, raw, owners],
        );
        prop_assert_eq!(transfer.code, 0);
        let (html, trailer) = transfer.stdout.rsplit_once('\0').unwrap();
        prop_assert!(html.starts_with("<article data-lq-dom=\"owners-1\" "));
        let mut decoded: serde_json::Value = serde_json::from_str(trailer).unwrap();
        let length = decoded.as_object_mut().unwrap().remove("htmlBytes");
        prop_assert_eq!(length, Some(json!(html.len())));
        let html = html.replacen(" data-lq-dom=\"owners-1\"", "", 1);
        let ids = regex::Regex::new(
            r#"(<(?:div class="standard[^"]*"|(?:ins|del) class="change-[^"]*") id="((?:tok|change)-[1-9][0-9]*)")"#,
        )
        .unwrap();
        let expanded = ids.replace_all(&html, r#"$1 data-ref="$2""#);
        let para = regex::Regex::new(
            r#"<div class="standard( change-deleted)? lq-(justify|left|right|center)"( id="tok-[0-9]+" data-ref="tok-[0-9]+")>"#,
        )
        .unwrap();
        decoded["html"] = para
            .replace_all(
                &expanded,
                r#"<div class="standard$1"$3 style="text-align: $2">"#,
            )
            .into_owned()
            .into();
        prop_assert_eq!(decoded, expected);
    }

    #[test]
    fn streaming_handles_a_single_item_larger_than_the_page_buffer(
        layout in prop::sample::select(vec![
            "Standard",
            "Itemize",
            "Enumerate",
            "Section",
            "Description",
            "Quotation",
            "Abstract",
        ]),
        n in 16_300usize..24_000,
        symbols in prop::sample::select(vec!["🦜", "字é", "\0<&>", "abcd"]),
        tracked in any::<bool>(),
    ) {
        let env = MutationSession::new();
        let text = symbols.repeat(n);
        let (begin, end) = if tracked {
            ("\\change_inserted 1 123\n", "\n\\change_unchanged")
        } else {
            ("", "")
        };
        let item = format!("\\begin_layout {layout}\n{begin}Long {text}{end}\n\\end_layout\n");
        let document = env.write_lyx(
            "large.lyx",
            &format!("{PARAGRAPHS}{item}{PARAGRAPHS}"),
            "\\textclass article\n\\author 1 \"Alice\"\n",
        );
        let args = ["preview", path_arg(&document)];
        assert_stream_matches_columns(&env, &args);
    }
}

#[test]
fn oversized_children_remain_navigable_without_retaining_the_whole_book() {
    let env = MutationSession::with_config(json!({"sourceLines":true}));
    let input = |file: &str| {
        format!(
            "\\begin_layout Standard\n\\begin_inset CommandInset include\nLatexCommand input\nfilename \"{file}\"\n\\end_inset\n\\end_layout\n"
        )
    };
    let header = "\\textclass article\n";
    let mut body = String::new();
    let mut hashes = Vec::new();
    for (name, preamble) in [
        ("nodes.lyx", "%\n".repeat(33_000)),
        ("bytes.lyx", "%".repeat(2_100_000)),
    ] {
        let child = env.write_lyx(
            name,
            &format!("\\begin_layout Standard\n{name} content\n\\end_layout\n"),
            &format!("{header}\\begin_preamble\n{preamble}\n\\end_preamble\n"),
        );
        hashes.push(lq::hash_text(&fs::read_to_string(&child).unwrap()));
        body.push_str(&input(name));
    }
    let root = env.write_lyx("book.lyx", &body, header);
    let result = env.run(&["preview", path_arg(&root)]);
    let live = validate_live_response(&result).unwrap();
    let targets: Vec<_> = live
        .tokens
        .into_iter()
        .filter_map(|t| t.bundle.disk_hash)
        .collect();
    assert_eq!(targets, hashes);
    assert!(live.html.contains("nodes.lyx content"));
    assert!(live.html.contains("bytes.lyx content"));
}
