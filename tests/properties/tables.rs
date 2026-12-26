//! Generate physical cells independently of row/column metadata and the
//! production grid parser. Coordinates in the CLI are one-based.
use super::*;
use proptest::prelude::*;

fn grid(rows: usize, cols: usize, metadata: usize) -> (String, Vec<Vec<String>>) {
    let data: Vec<Vec<String>> = (0..rows)
        .map(|r| (0..cols).map(|c| format!("v{r}é{c}")).collect())
        .collect();
    let mut raw = format!(
        "<lyxtabular version=\"3\" rows=\"{rows}\" columns=\"{cols}\">\n\
         <features tabularvalignment=\"middle\" booktabs=\"true\">\n"
    );
    raw.push_str(&"<column alignment=\"left\" valignment=\"top\">\n".repeat(metadata));
    for row in &data {
        raw.push_str("<row>\n");
        for item in row {
            raw.push_str(&cell(item));
        }
        raw.push_str("</row>\n");
    }
    raw.push_str("</lyxtabular>\n");
    (wrap_tabular(&raw), data)
}

// 0 = unchanged, 1/2 = Alice inserted/deleted, 3/4 = Bob inserted/deleted.
fn marked_grid(rows: &[u8], cols: &[u8]) -> (String, Vec<Vec<String>>) {
    let (body, data) = grid(rows.len(), cols.len(), cols.len());
    let mut rows = rows.iter();
    let mut cols = cols.iter();
    let mut marked = String::new();
    for line in body.lines() {
        let state = if line.starts_with("<column ") {
            *cols.next().unwrap()
        } else if line == "<row>" {
            *rows.next().unwrap()
        } else {
            0
        };
        if state == 0 {
            marked.push_str(line);
        } else {
            let kind = if state % 2 == 1 {
                "inserted"
            } else {
                "deleted"
            };
            let author = if state <= 2 { 1 } else { 2 };
            marked.push_str(line.trim_end_matches('>'));
            marked.push_str(&format!(" change=\"{kind} {author} 123\">"));
        }
        marked.push('\n');
    }
    (marked, data)
}

proptest! {
    #![proptest_config(crate::common::property_cases(12))]

    #[test]
    fn line_edits_and_replay_obey_physical_coordinates(
        rows in 1..6usize,
        cols in 1..6usize,
        offset in 0..10usize,
        horizontal in any::<bool>(),
        with_data in any::<bool>(),
        blanks in any::<u8>(),
        tracked in any::<bool>(),
        add in any::<bool>(),
    ) {
        let (body, mut data) = grid(rows, cols, cols);
        let original = json!(data);
        let env = if tracked {
            MutationSession::tracked("Alice")
        } else {
            MutationSession::new()
        };
        let file = env.write_lyx("grid.lyx", &body, HEADER);
        let path = path_arg(&file);
        let (length, width, axis) = if horizontal {
            (rows, cols, "row")
        } else {
            (cols, rows, "column")
        };
        let pos = offset % (length + usize::from(add));
        let index = (pos + 1).to_string();
        let op = format!("{}-{axis}", if add { "add" } else { "delete" });
        let mut args = vec!["table", path, &op, "--index", &index];
        let mut changes = Vec::new();
        let entries: Vec<_> = (0..width)
            .map(|i| {
                if !with_data || blanks & (1 << i) != 0 {
                    return String::new();
                }
                let text = format!("π,{i}");
                let (r, c) = if horizontal {
                    (pos + 1, i + 1)
                } else {
                    (i + 1, pos + 1)
                };
                changes.push(json!({"r":r,"c":c,"inserted":text}));
                text
            })
            .collect();
        let payload = json!(entries).to_string();
        if add && with_data {
            args.extend(["--data", &payload]);
        }
        let before = fs::read(&file).unwrap();
        let result = env.run(&args);
        if !add && length == 1 {
            prop_assert!(!code(&result).is_empty(), "{}", result);
            prop_assert_eq!(fs::read(&file).unwrap(), before);
            return Ok(());
        }
        prop_assert_eq!(&result["index"], pos + 1, "{}", result);
        if add {
            if horizontal {
                data.insert(pos, entries);
            } else {
                for (row, item) in data.iter_mut().zip(entries) {
                    row.insert(pos, item);
                }
            }
        } else if !tracked {
            if horizontal {
                data.remove(pos);
            } else {
                for row in &mut data {
                    row.remove(pos);
                }
            }
        }
        let read = env.run(&["table", path]);
        prop_assert_eq!(&read["data"], &json!(data));
        prop_assert_eq!(&read["rows"], data.len());
        prop_assert_eq!(&read["columns"], data[0].len());
        if tracked {
            let region = if add { "inserted" } else { "deleted" };
            prop_assert_eq!(
                &read[format!("{axis}_changes")],
                &json!([{"index":pos+1,"region":region}])
            );
            let expected = if add && !changes.is_empty() {
                json!(changes)
            } else {
                Value::Null
            };
            prop_assert_eq!(&read["cell_changes"], &expected);
            if !add {
                let once = fs::read(&file).unwrap();
                let again = env.run(&args);
                prop_assert!(!json_warnings(&again).is_empty());
                prop_assert_eq!(fs::read(&file).unwrap(), once);
            }
            let replay = env.run(&["undo", path, read["grid_at"].as_str().unwrap()]);
            prop_assert_eq!(&replay["method"], "replay", "{}", replay);
            let restored = env.run(&["table", path]);
            prop_assert_eq!(&restored["data"], &original);
            for field in ["row_changes", "column_changes", "cell_changes"] {
                prop_assert!(restored.get(field).is_none(), "{}", restored);
            }
        } else {
            prop_assert!(read.get("cell_changes").is_none());
            let undo = env.run(&["undo", path]);
            prop_assert_eq!(&undo["method"], "snapshot", "{}", undo);
            prop_assert_eq!(fs::read(&file).unwrap(), before);
        }
    }

    #[test]
    fn sparse_and_dense_sets_preserve_physical_dimensions_and_last_effective_undo(
        rows in 1..5usize,
        cols in 1..5usize,
        metadata in 0..7usize,
        i in any::<usize>(),
        j in any::<usize>(),
        dense in any::<bool>(),
        tracked in any::<bool>(),
    ) {
        let (body, mut data) = grid(rows, cols, metadata);
        let env = if tracked {
            MutationSession::tracked("Alice")
        } else {
            MutationSession::new()
        };
        let file = env.write_lyx("grid.lyx", &body, HEADER);
        let path = path_arg(&file);
        let before = fs::read(&file).unwrap();
        let (r, c) = (i % rows, j % cols);
        let replacement = format!("τ{r},{c}中");
        data[r][c] = replacement.clone();
        let input = if dense {
            json!(data)
        } else {
            json!({format!("{},{}",r+1,c+1):replacement})
        };
        let result = env.run_stdin(
            &["table", path, "set", "--data-file", "-"],
            &input.to_string(),
        );
        prop_assert_eq!(&result["op"], "set", "{}", result);
        let read = env.run(&["table", path]);
        prop_assert_eq!(&read["data"], &json!(data));
        let saved = fs::read(&file).unwrap();
        prop_assert!(read_file(&file).contains("booktabs=\"true\""));
        let same = env.run(&["table", path, "set", "--data", &read["data"].to_string()]);
        prop_assert_eq!(&same["op"], "set");
        prop_assert_eq!(fs::read(&file).unwrap(), saved.clone());
        let invalid = json!({"1,1":"changed",format!("{},{}",rows,cols+1):"out"});
        let failed = env.run(&["table", path, "set", "--data", &invalid.to_string()]);
        prop_assert_eq!(code(&failed), "INVALID_DATA", "{}", failed);
        prop_assert_eq!(fs::read(&file).unwrap(), saved);
        let undo = env.run(&["undo", path]);
        prop_assert_eq!(&undo["method"], "snapshot", "{}", undo);
        prop_assert_eq!(fs::read(&file).unwrap(), before);
    }

    #[test]
    fn repeated_cell_edits_keep_original_breaks_rejectable(
        paragraphs in prop::collection::vec("[a-zé中]{1,10}", 1..5),
        edits in prop::collection::vec(prop::collection::vec("[A-Za-zé中]{1,10}", 1..5), 1..6),
    ) {
        let env = MutationSession::tracked("Alice");
        let raw = paragraphs.join("\n\\end_layout\n\\begin_layout Plain Layout\n");
        let file = env.write_lyx("cell.lyx", &single_cell(&raw), HEADER);
        let original = paragraphs.join("\n");
        for lines in edits {
            let expected = lines.join("\n");
            let patch = json!({"1,1":expected});
            let result = env.run(&[
                "table",
                path_arg(&file),
                "set",
                "--data",
                &patch.to_string(),
            ]);
            prop_assert_eq!(&result["op"], "set", "{}", result);
            prop_assert_eq!(
                projected_cell(&file, true),
                original.clone(),
                "{}",
                read_file(&file)
            );
            let read = env.run(&["table", path_arg(&file)]);
            prop_assert_eq!(&read["data"], &json!([[expected]]), "{}", read_file(&file));
        }
    }

    #[test]
    fn omitted_footnotes_survive_reordering_and_keep_their_original_anchor(
        count in 1..5usize,
        with_formula in any::<bool>(),
        old in "[a-z]+",
        new in "[A-Z]+",
    ) {
        let math = if with_formula {
            "\n\\begin_inset Formula $x$\n\\end_inset"
        } else {
            ""
        };
        let feet = (0..count)
            .map(|i| FOOT.replace("Weights", &format!("note {i}")))
            .collect::<Vec<_>>()
            .join("\n");
        let env = MutationSession::tracked("Alice");
        let file = env.write_lyx(
            "cell.lyx",
            &single_cell(&format!("{old}\n{feet}\n{old}{math}")),
            HEADER,
        );
        let before = projected_cell(&file, true);
        let patch = if with_formula {
            json!({"1,1":[new,{"formula":"$x$"}]})
        } else {
            json!({"1,1":new})
        };
        let result = env.run(&[
            "table",
            path_arg(&file),
            "set",
            "--data",
            &patch.to_string(),
        ]);
        prop_assert_eq!(&result["op"], "set", "{}", result);
        prop_assert_eq!(json_warnings(&result).len(), count);
        prop_assert_eq!(projected_cell(&file, true), before);
        let prefix = if with_formula {
            format!("{new}$x$")
        } else {
            new
        };
        prop_assert_eq!(
            projected_cell(&file, false),
            prefix + &"[Foot]".repeat(count)
        );
        let read = env.run(&["table", path_arg(&file)]);
        let items = read["insets_with_status"].as_array().unwrap();
        prop_assert_eq!(items.len(), count);
        let doc = parse(&read_file(&file), false).unwrap();
        for item in items {
            prop_assert_eq!(query(&doc, item["at"].as_str().unwrap()).unwrap().len(), 1);
        }
    }

    #[test]
    fn replay_matches_original_lines_and_preserves_other_reviewers_and_the_last_line(
        rows in prop::collection::vec(0..5u8, 1..9),
        cols in prop::collection::vec(0..5u8, 1..9),
        point in prop::option::of((any::<usize>(), any::<usize>())),
    ) {
        let env = MutationSession::tracked("Alice");
        let (body, data) = marked_grid(&rows, &cols);
        let file = env.write_lyx(
            "grid.lyx",
            &body,
            "\\textclass article\n\\author 1 \"Alice\"\n\\author 2 \"Bob\"\n",
        );
        let path = path_arg(&file);
        let before = fs::read(&file).unwrap();
        let mut args = vec!["undo", path, "inset[Tabular]"];
        let selected = point.map(|(r, c)| (r % rows.len(), c % cols.len()));
        if let Some((r, c)) = selected {
            args.push(&data[r][c]);
        }
        let replay = env.run(&args);
        let mine = |state| matches!(state, 1 | 2);
        let mixed = selected.is_some_and(|(r, c)| mine(rows[r]) && mine(cols[c]));
        let mut labels = Vec::new();
        let mut kept = Vec::new();
        for (axis, marks, pick) in [
            ("row", &rows, selected.map(|p| p.0)),
            ("column", &cols, selected.map(|p| p.1)),
        ] {
            let mut remaining: Vec<_> = (0..marks.len()).collect();
            for (i, &mark) in marks.iter().enumerate().rev() {
                if mixed || !mine(mark) || pick.is_some_and(|p| p != i) {
                    continue;
                }
                if mark == 1 {
                    if remaining.len() == 1 {
                        continue;
                    }
                    remaining.remove(i);
                }
                let region = if mark == 1 { "inserted" } else { "deleted" };
                let prose = if axis == "row" {
                    data[i].join(",")
                } else {
                    data.iter()
                        .map(|row| row[i].as_str())
                        .collect::<Vec<_>>()
                        .join(",")
                };
                labels.push(json!({"label": format!("{axis}_{region}{{{prose}}}")}));
            }
            kept.push(remaining);
        }
        prop_assert_eq!(&replay["undone_changes"], labels.len(), "{}", replay);
        prop_assert_eq!(&replay["changes"], &json!(labels));
        let expected: Vec<Vec<_>> = kept[0]
            .iter()
            .map(|&r| kept[1].iter().map(|&c| &data[r][c]).collect())
            .collect();
        let read = env.run(&["table", path]);
        prop_assert_eq!(&read["data"], &json!(expected));
        let saved = read_file(&file);
        prop_assert_eq!(
            saved.matches(" 2 123\"").count(),
            rows.iter().chain(&cols).filter(|&&n| n >= 3).count()
        );
        if !labels.is_empty() {
            let undo = env.run(&["undo", path]);
            prop_assert_eq!(&undo["method"], "snapshot");
        } else {
            prop_assert!(!json_warnings(&replay).is_empty());
        }
        prop_assert_eq!(fs::read(&file).unwrap(), before);
    }

    #[test]
    fn addresses_keep_equal_graphics_attached_to_their_own_crops(
        offset in 1..50usize,
        step in 1..10usize,
        count in 2..7usize,
        pick in any::<usize>(),
    ) {
        let env = MutationSession::new();
        let images = (0..count)
            .map(|i| {
                format!(
                    "\\begin_inset Graphics\n\tfilename fig.png\n\tscale {}\n\\end_inset",
                    offset + i * step
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        let file = env.write_lyx("images.lyx", &single_cell(&images), HEADER);
        let path = path_arg(&file);
        let read = env.run(&["table", path]);
        let runs = read["data"][0][0].as_array().unwrap();
        let before = fs::read(&file).unwrap();
        for ambiguous in [json!({"graphics":"fig.png"}), json!([runs[0], runs[0]])] {
            let patch = json!({"1,1":ambiguous});
            let failed = env.run(&["table", path, "set", "--data", &patch.to_string()]);
            prop_assert_eq!(code(&failed), "INVALID_CONTEXT");
            prop_assert_eq!(fs::read(&file).unwrap(), before.clone());
        }
        let index = pick % count;
        let patch = json!({"1,1":runs[index]});
        let result = env.run(&["table", path, "set", "--data", &patch.to_string()]);
        prop_assert_eq!(&result["op"], "set");
        let saved = read_file(&file);
        prop_assert_eq!(saved.matches("\\begin_inset Graphics").count(), 1);
        prop_assert!(
            saved.contains(&format!("scale {}\n", offset + index * step)),
            "{}",
            saved
        );
    }

    #[test]
    fn merging_rejects_content_in_continuations_and_only_extends_inside_the_span(
        vertical in any::<bool>(),
        extensions in 1..5usize,
        value in "[a-zA-Zπ]{1,8}",
    ) {
        let env = MutationSession::new();
        let body = if vertical {
            multirow_table()
        } else {
            merge_header_table()
        };
        let file = env.write_lyx("merge.lyx", &body, HEADER);
        let path = path_arg(&file);
        let patch = json!({if vertical {"2,1"} else {"1,2"}:value});
        let before = fs::read(&file).unwrap();
        let rejected = env.run(&["table", path, "set", "--data", &patch.to_string()]);
        prop_assert_eq!(code(&rejected), "INVALID_DATA");
        prop_assert_eq!(fs::read(&file).unwrap(), before);
        for _ in 0..extensions {
            let result = env.run(&["table", path, "add-row", "--index", "2"]);
            prop_assert_eq!(&result["op"], "add-row", "{}", result);
        }
        let read = env.run(&["table", path]);
        prop_assert_eq!(&read["rows"], 2 + extensions);
        let merges = read["merges"].as_array().unwrap();
        prop_assert_eq!(merges.len(), 1);
        if vertical {
            prop_assert_eq!(&merges[0]["rowspan"], 2 + extensions);
        } else {
            prop_assert_eq!(&merges[0]["colspan"], 2);
        }
    }

    #[test]
    fn inline_runs_round_trip_and_unbalanced_formulae_fail_atomically(
        n in 1..500u32,
        stem in "[a-zA-Z]{1,8}",
        inline in 0..5usize,
        stdin in any::<bool>(),
    ) {
        let env = MutationSession::new();
        let file = env.write_lyx("inline.lyx", PARA, HEADER);
        let path = path_arg(&file);
        let formula = format!(r"$x_{n}=\$$");
        let label = format!("eq:{stem}{n}");
        let run = [
            json!({"ref":label,"cmd":"eqref"}),
            json!({"citation":format!("{stem},More"),"cmd":"citep","before":"see","after":format!("p. {n}")}),
            json!({"label":label}),
            json!({"subscript":stem}),
            json!({"superscript":stem}),
        ][inline].clone();
        let data = json!([[format!("a,\"{stem}\"\t{n}"),["[",{"formula":formula},"]",run]]]);
        let payload = data.to_string();
        let created = if stdin {
            env.run_stdin(
                &["insert", path, "layout", "after", "--table-file", "-"],
                &payload,
            )
        } else {
            env.run(&["insert", path, "layout", "after", "--table", &payload])
        };
        prop_assert_eq!(&created["matched_nodes"], 1, "{}", created);
        let saved = fs::read(&file).unwrap();
        let read = env.run(&["table", path, "--number", "1"]);
        prop_assert_eq!(&read["data"], &data, "{}", read);
        let at = read["grid_at"].as_str().unwrap();
        let same = env.run(&["table", path, at, "set", "--data", &payload]);
        prop_assert_eq!(&same["op"], "set");
        prop_assert_eq!(fs::read(&file).unwrap(), saved.clone());
        let invalid = json!({"1,1":"would change","1,2":{"formula":&formula[..formula.len()-1]}});
        let failed = env.run(&["table", path, at, "set", "--data", &invalid.to_string()]);
        prop_assert_eq!(code(&failed), "INVALID_DATA");
        prop_assert_eq!(&failed["c"], 2);
        prop_assert_eq!(fs::read(&file).unwrap(), saved);
    }

    #[test]
    fn replay_promotes_the_first_remaining_continuation_of_a_merged_cell(
        vertical in any::<bool>(),
        removed in 1..7usize,
        remaining in 1..5usize,
    ) {
        let env = MutationSession::tracked("Alice");
        let length = removed + remaining;
        let (rows, cols) = if vertical { (length, 1) } else { (1, length) };
        let mut marks = vec![1; removed];
        marks.resize(length, 0);
        let (mut raw, _) = if vertical {
            marked_grid(&marks, &[0])
        } else {
            marked_grid(&[0], &marks)
        };
        let (axis, begin, part) = if vertical {
            ("multirow", 3, 4)
        } else {
            ("multicolumn", 1, 2)
        };
        raw = raw.replace("<cell ", &format!("<cell {axis}=\"{part}\" "));
        raw = raw.replacen(
            &format!("{axis}=\"{part}\""),
            &format!("{axis}=\"{begin}\""),
            1,
        );
        let file = env.write_lyx("spans.lyx", &raw, AUTHOR_ALICE);
        let path = path_arg(&file);
        let undone = env.run(&["undo", path, "inset[Tabular]"]);
        prop_assert_eq!(&undone["undone_changes"], removed, "{}", undone);
        let saved = read_file(&file);
        prop_assert_eq!(saved.matches(&format!("{axis}=\"{begin}\"")).count(), 1);
        prop_assert_eq!(
            saved.matches(&format!("{axis}=\"{part}\"")).count(),
            remaining - 1
        );
        let read = env.run(&["table", path]);
        prop_assert_eq!(&read["rows"], if vertical { remaining } else { rows });
        prop_assert_eq!(&read["columns"], if vertical { cols } else { remaining });
    }

    // LyX 2.5.0 XHTML shows both cells aligned right/top when those
    // are the column settings. Never copy "top" into horizontal alignment
    // when the cell's vertical attribute happens to be written first.
    #[test]
    fn new_cells_keep_horizontal_and_vertical_alignment_independent(
        horizontal in prop::sample::select(vec!["left", "center", "right"]),
        vertical in prop::sample::select(vec!["top", "middle", "bottom"]),
        reversed in any::<bool>(),
        row in any::<bool>(),
        tracked in any::<bool>(),
    ) {
        let env = if tracked {
            MutationSession::tracked("Alice")
        } else {
            MutationSession::new()
        };
        let (source, _) = grid(1, 1, 1);
        let ordered = format!("alignment=\"{horizontal}\" valignment=\"{vertical}\"");
        let attrs = if reversed {
            format!("valignment=\"{vertical}\" alignment=\"{horizontal}\"")
        } else {
            ordered.clone()
        };
        let body = source
            .replace(
                "<column alignment=\"left\" valignment=\"top\"",
                &format!("<column {ordered}"),
            )
            .replace(
                "<cell alignment=\"left\" valignment=\"top\"",
                &format!("<cell {attrs}"),
            );
        let path = env.write_lyx("align.lyx", &body, AUTHOR_ALICE);
        let op = if row { "add-row" } else { "add-column" };
        let result = env.run(&[
            "table",
            path_arg(&path),
            op,
            "--data",
            r#"["Another cell"]"#,
        ]);
        prop_assert_eq!(&result["op"], op, "{}", result);
        let after = fs::read_to_string(&path).unwrap();
        let cells: Vec<_> = after
            .lines()
            .filter(|line| line.starts_with("<cell "))
            .collect();
        prop_assert_eq!(cells.len(), 2);
        prop_assert!(cells[0].contains(&attrs));
        prop_assert!(cells[1].contains(&ordered), "{:?}", cells);
        let preview = env.run(&["preview", path_arg(&path)]);
        let html = preview["html"].as_str().unwrap();
        let tag = html
            .split("<td ")
            .nth(2)
            .unwrap()
            .split_once('>')
            .unwrap()
            .0;
        prop_assert!(
            tag.contains(&format!("text-align: {horizontal}")),
            "{}",
            tag
        );
        prop_assert!(
            tag.contains(&format!("vertical-align: {vertical}")),
            "{}",
            tag
        );
    }

    #[test]
    fn selectors_report_each_visible_grid_once_in_outline_order_or_pick_its_only_match(
        sizes in prop::collection::vec((0..4usize, any::<bool>()), 1..7),
        nth in 0usize..15,
        lines in any::<bool>(),
    ) {
        let env = MutationSession::with_config(json!({"sourceLines": lines}));
        let mut body = String::new();
        let mut visible = Vec::new();
        let mut index = 0;
        for (count, note) in sizes {
            if note {
                body.push_str(&note_table());
                index += 1;
            }
            body.push_str(PARA);
            let repeated = ab_cd_table().repeat(count.max(1));
            if count == 0 {
                body.push_str(&repeated);
            } else {
                index += 1;
                body.push_str(&numbered_float(&repeated, &format!("Panel {index}")));
            }
            for _ in 0..count.max(1) {
                index += 1;
                visible.push(index);
            }
        }
        let file = env.write_lyx("tables.lyx", &body, HEADER);
        let path = path_arg(&file);
        let before = fs::read(&file).unwrap();
        let selected = visible[nth % visible.len()];
        let direct = env.run(&["table", path, "--nth", &selected.to_string()]);
        prop_assert_eq!(&direct["nth"], selected, "{}", direct);
        let at = direct["grid_at"].as_str().unwrap();
        prop_assert_eq!(env.run(&["table", path, at]), direct.clone());
        let inner = format!("{at} inset[Text]");
        prop_assert_eq!(env.run(&["table", path, &inner]), direct.clone());
        for selector in [
            "layout[Standard]",
            "layout, inset[Tabular], inset[Text]",
            "inset[Caption], layout[Standard], inset[Float table]",
        ] {
            let result = env.run(&["table", path, selector]);
            if visible.len() == 1 {
                prop_assert_eq!(result, direct.clone(), "{}", selector);
                continue;
            }
            prop_assert_eq!(code(&result), "INVALID_CONTEXT", "{}: {}", selector, result);
            let candidates = result["candidates"].as_array().unwrap();
            let actual = candidates
                .iter()
                .map(|v| v["nth"].as_u64().unwrap() as usize)
                .collect::<Vec<_>>();
            prop_assert_eq!(&actual, &visible, "{}", selector);
            prop_assert_eq!(
                candidates[nth % visible.len()]["grid_at"].as_str(),
                Some(at)
            );
            prop_assert!(candidates.iter().all(|v| v["line"].is_number() == lines));
        }
        prop_assert_eq!(fs::read(file).unwrap(), before);
    }

    #[test]
    fn ambiguous_numbers_and_conflicting_or_unused_grid_flags_never_mutate(
        count in 2..6usize,
        name in "Table[A-Za-z]{1,8}",
        payload in "[a-zéλ]{1,12}",
        tracked in any::<bool>(),
        axis in prop::sample::select(vec!["delete-row", "delete-column"]),
        switch in prop::sample::select(vec!["--data", "--data-file"]),
        invalid in
            prop::sample::select(vec!["0", "1.5", "-1", "2x", "99999999999999999999999999"]),
    ) {
        let env = MutationSession::new();
        env.write_file(
            "fixed.layout",
            &format!("Format 111\nCounter table\n LabelString \"{name}\"\nEnd\n"),
        );
        fs::write(
            env.home.path().join(".lq/config.json"),
            json!({
                "layoutsDir":env.work.path(),"trackChanges":tracked,"refresh":"none"
            })
            .to_string(),
        )
        .unwrap();
        let body = numbered_float(&ab_cd_table(), &payload).repeat(count);
        let file = env.write_lyx("duplicate.lyx", &body, "\\textclass fixed\n");
        let path = path_arg(&file);
        let before = fs::read(&file).unwrap();
        let ambiguous = env.run(&["table", path, "--number", &name, axis, "--index", "1"]);
        prop_assert_eq!(code(&ambiguous), "INVALID_CONTEXT", "{}", ambiguous);
        let candidates = ambiguous["candidates"].as_array().unwrap();
        prop_assert_eq!(candidates.len(), count * 2);
        for (i, entry) in candidates.iter().enumerate() {
            prop_assert_eq!(&entry["nth"], i + 1);
            prop_assert!(
                entry[if i % 2 == 0 { "float_at" } else { "grid_at" }].is_string(),
                "{}",
                entry
            );
        }
        for (args, expected) in [
            (vec!["table", path, switch, &payload], "INVALID_FLAG"),
            (
                vec![
                    "table", path, "--nth", "2", axis, "--index", "1", switch, &payload,
                ],
                "INVALID_FLAG",
            ),
            (
                vec!["table", path, "--nth", "2", axis, "--index", invalid],
                "INVALID_FLAG",
            ),
            (
                vec!["table", path, "inset[Tabular]:first", "--nth", "1"],
                "FLAG_CONFLICT",
            ),
            (
                vec!["table", path, "--nth", "1", "--number", &name],
                "FLAG_CONFLICT",
            ),
            (vec!["table", path, "--nth", "2", axis], "MISSING_ARGS"),
        ] {
            let result = env.run(&args);
            prop_assert_eq!(code(&result), expected, "{:?}: {}", args, result);
            prop_assert!(json_warnings(&result).is_empty());
            prop_assert_eq!(&fs::read(&file).unwrap(), &before);
        }
    }

    #[test]
    fn reordering_rich_cells_preserves_each_image_setting_and_only_needs_addresses_for_ties(
        items in prop::collection::vec((any::<bool>(), 0..4u8, 1..5u8, any::<u8>()), 1..32),
        prefix in "[a-zλ字]{1,8}",
        tracked in any::<bool>(),
    ) {
        let env = if tracked {
            MutationSession::tracked("Alice")
        } else {
            MutationSession::new()
        };
        let raw = items.iter().map(|&(graphics, key, scale, _)| {
            if graphics {
                format!("\\begin_inset Graphics\n\tfilename fig{key}.png\n\tscale {scale}\n\\end_inset")
            } else {
                format!("\\begin_inset Formula $x_{key}$\n\\end_inset")
            }
        }).collect::<Vec<_>>().join("\n");
        let file = env.write_lyx("mixed.lyx", &single_cell(&raw), HEADER);
        let path = path_arg(&file);
        let bytes = fs::read(&file).unwrap();
        let read = env.run(&["table", path]);
        let runs = read["data"][0][0].as_array().unwrap();
        prop_assert_eq!(runs.len(), items.len());
        for (run, &(graphics, key, scale, _)) in runs.iter().zip(&items) {
            let differs = graphics
                && items
                    .iter()
                    .any(|&(g, k, s, _)| g && k == key && s != scale);
            prop_assert_eq!(run["at"].is_string(), differs, "{}", read);
        }
        let mut order: Vec<_> = (0..items.len()).collect();
        order.sort_by_key(|&i| items[i].3);
        let mut desired = vec![json!(prefix)];
        desired.extend(order.iter().map(|&i| runs[i].clone()));
        let patch = json!({"1,1":desired});
        let result = env.run_stdin(
            &["table", path, "set", "--data-file", "-"],
            &patch.to_string(),
        );
        prop_assert_eq!(&result["op"], "set", "{}", result);
        let after = env.run(&["table", path]);
        let mut actual = after["data"][0][0].as_array().unwrap().clone();
        for run in actual.iter_mut().chain(desired.iter_mut()) {
            if let Some(fields) = run.as_object_mut() {
                fields.remove("at");
            }
        }
        prop_assert_eq!(actual, desired);
        if !tracked {
            let expected: Vec<_> = order
                .iter()
                .filter(|&&i| items[i].0)
                .map(|&i| items[i].2)
                .collect();
            let saved: Vec<_> = read_file(&file)
                .lines()
                .filter_map(|line| {
                    line.trim()
                        .strip_prefix("scale ")
                        .map(|s| s.parse::<u8>().unwrap())
                })
                .collect();
            prop_assert_eq!(saved, expected);
        }
        let undo = env.run(&["undo", path]);
        prop_assert_eq!(&undo["method"], "snapshot", "{}", undo);
        prop_assert_eq!(fs::read(&file).unwrap(), bytes);
    }

    #[test]
    fn equal_insets_with_different_reviewers_need_an_explicit_choice_even_across_paragraphs(
        authors in prop::collection::vec(0..4u8, 2..16),
        breaks in any::<u16>(),
        selection in any::<usize>(),
    ) {
        let env = MutationSession::new();
        let mut raw = String::new();
        for (index, &author) in authors.iter().enumerate() {
            if index > 0 && breaks & (1 << index) != 0 {
                raw.push_str("\\end_layout\n\\begin_layout Plain Layout\n");
            }
            if author > 0 {
                raw.push_str(&format!("\\change_inserted {author} 123\n"));
            }
            raw.push_str("\\begin_inset Formula $x$\n\\end_inset\n");
            if author > 0 {
                raw.push_str("\\change_unchanged\n");
            }
        }
        let header =
            "\\textclass article\n\\author 1 \"Alice\"\n\\author 2 \"Bob\"\n\\author 3 \"Carol\"\n";
        let file = env.write_lyx("review.lyx", &single_cell(raw.trim_end()), header);
        let path = path_arg(&file);
        let bytes = fs::read(&file).unwrap();
        let read = env.run(&["table", path]);
        let runs: Vec<_> = read["data"][0][0]
            .as_array()
            .unwrap()
            .iter()
            .filter(|run| run.is_object())
            .collect();
        prop_assert_eq!(runs.len(), authors.len());
        let ambiguous = authors.iter().any(|a| *a != authors[0]);
        prop_assert!(
            runs.iter().all(|run| run["at"].is_string() == ambiguous),
            "{}",
            read
        );
        if ambiguous {
            let plain = json!({"1,1":{"formula":"$x$"}});
            let result = env.run(&["table", path, "set", "--data", &plain.to_string()]);
            prop_assert_eq!(code(&result), "INVALID_CONTEXT", "{}", result);
            prop_assert_eq!(fs::read(&file).unwrap(), bytes);
        }
        let chosen = selection % authors.len();
        let patch = json!({"1,1":runs[chosen]});
        let result = env.run(&["table", path, "set", "--data", &patch.to_string()]);
        prop_assert_eq!(&result["op"], "set", "{}", result);
        let saved = read_file(&file);
        prop_assert_eq!(saved.matches("\\begin_inset Formula").count(), 1);
        prop_assert_eq!(
            saved.matches("\\change_inserted").count(),
            usize::from(authors[chosen] != 0)
        );
        if authors[chosen] != 0 {
            prop_assert!(
                saved.contains(&format!("\\change_inserted {} 123", authors[chosen])),
                "{}",
                saved
            );
        }
    }

    #[test]
    fn special_characters_resolve_to_their_source_line_after_nested_notes_and_footnotes(
        pieces in prop::collection::vec((0..4u8, any::<bool>()), 1..20),
        hidden in any::<bool>(),
    ) {
        let mut body = String::new();
        let mut expected = Vec::new();
        for (i, &(kind, alone)) in pieces.iter().enumerate() {
            match kind {
                1 => body.push_str(&format!("{FOOT}\n")),
                2 => body.push_str("\\begin_inset Note Note\nstatus open\n\\begin_layout Plain Layout\nprivate\\SpecialChar LaTeX\n\\SpecialChar TeX\n\\end_layout\n\\end_inset\n"),
                3 => body.push_str("\\begin_inset Formula $x$\n\\end_inset\n"),
                _ => body.push_str("ordinary text\n"),
            };
            let symbol = ["LaTeX", "LyX", "ldots", "slash"][i % 4];
            expected.push((body.lines().count(), symbol));
            if !alone {
                body.push_str(&format!("inline {i}"));
            }
            body.push_str(&format!("\\SpecialChar {symbol}\n"));
        }
        let cell = single_cell(body.trim_end());
        let content = if hidden {
            format!(
                "\\begin_layout Standard\n\\begin_inset Note Note\nstatus collapsed\n{cell}\\end_inset\n\\end_layout\n"
            )
        } else {
            cell
        };
        let env = MutationSession::new();
        let file = env.write_lyx("symbols.lyx", &content, HEADER);
        let path = path_arg(&file);
        let raw = read_file(&file);
        let doc = parse(&raw, false).unwrap();
        let start = raw[..raw.find(body.trim_end()).unwrap()].lines().count() + 1;
        let grid = if hidden {
            env.run(&["table", path, "--scope", "inset[Note Note]"])
        } else {
            env.run(&["table", path])
        };
        let runs: Vec<_> = grid["data"][0][0]
            .as_array()
            .unwrap()
            .iter()
            .filter(|run| {
                run["inset"]
                    .as_str()
                    .is_some_and(|s| s.starts_with("SpecialChar "))
            })
            .collect();
        prop_assert_eq!(runs.len(), expected.len(), "{}", grid);
        for (run, (offset, symbol)) in runs.iter().zip(expected) {
            prop_assert_eq!(&run["inset"], &json!(format!("SpecialChar {symbol}")));
            let at = run["at"].as_str().unwrap();
            let matches = query(&doc, at).unwrap();
            prop_assert_eq!(matches.len(), 1, "{}", at);
            prop_assert_eq!(
                doc.line(matches[0]),
                Some((start + offset) as u32),
                "{}\n{}",
                at,
                raw
            );
        }
    }

    #[test]
    fn footnotes_in_unchanged_suffixes_follow_their_text_between_formulas(
        contents in prop::collection::vec(prop::collection::vec("[a-zλ字]{1,6}", 1..7), 1..8),
        prefix in "[A-Zé]{1,6}",
        tracked in any::<bool>(),
    ) {
        let env = if tracked {
            MutationSession::tracked("Alice")
        } else {
            MutationSession::new()
        };
        let mut input = String::new();
        let mut runs = Vec::new();
        let mut expected = String::new();
        for (i, pieces) in contents.iter().enumerate() {
            let formula = format!("$x_{i}$");
            input.push_str(&format!("\\begin_inset Formula {formula}\n\\end_inset\n"));
            runs.push(json!({"formula":formula}));
            runs.push(json!(format!("{prefix}{}.", pieces.concat())));
            expected.push_str(&formula);
            expected.push_str(&prefix);
            for piece in pieces {
                input.push_str(&format!("{piece}\n{FOOT}\n"));
                expected.push_str(piece);
                expected.push_str("[Foot]");
            }
            input.push_str(".\n");
            expected.push('.');
        }
        let file = env.write_lyx("anchors.lyx", &single_cell(input.trim_end()), HEADER);
        let path = path_arg(&file);
        let rejected = projected_cell(&file, true);
        let result = env.run(&[
            "table",
            path,
            "set",
            "--data",
            &json!({"1,1":runs}).to_string(),
        ]);
        prop_assert_eq!(&result["op"], "set", "{}", result);
        prop_assert!(json_warnings(&result).is_empty(), "{}", result);
        prop_assert_eq!(projected_cell(&file, false), expected);
        if tracked {
            prop_assert_eq!(projected_cell(&file, true), rejected);
        }
    }
}
