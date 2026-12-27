//! Outline discovery uses the same saved positions as individual lists,
//! including hidden records, custom list names and multi-row entries.
use super::*;
use std::collections::BTreeMap;

fn summary(report: &Value) -> BTreeMap<&str, usize> {
    let rows = report["lists"].as_array().unwrap();
    let counts: BTreeMap<_, _> = rows
        .iter()
        .map(|r| {
            assert!(!r["name"].as_str().unwrap().is_empty());
            (
                r["key"].as_str().unwrap(),
                r["count"].as_u64().unwrap() as usize,
            )
        })
        .collect();
    assert_eq!(rows.len(), counts.len());
    counts
}

pub(super) fn table_change(n: usize) -> String {
    inset(
        "Tabular",
        &format!(
            "<lyxtabular version=\"3\" rows=\"1\" columns=\"1\">\n<features>\n<column change=\"inserted 1 {n}\">\n<row change=\"deleted 2 {n}\">\n<cell>\n</cell>\n</row>\n</lyxtabular>\n"
        ),
    )
}

pub(super) const HEADER: &str = r#"\textclass article
\author 1 "Alice"
\author 2 "Bob"
\branch draft
\selected 0
\end_branch
\begin_local_layout
Format 111
OutlinerName cases "Case Studies"
Style Case
  AddToToc cases
End
InsetLayout Flex:Example
  AddToToc cases
End
InsetLayout Foot
  AddToToc footnote
End
Float
  Type algorithm
  GuiName Algorithm
  ListName Algorithms
End
\end_local_layout
"#;

proptest! {
    #![proptest_config(crate::common::property_cases(12))]

    // DL v0.9.6. A display with more than one row has a parent and
    // one entry per row. An Index entry belongs to two separate lists.
    #[test]
    fn discovery_counts_exactly_the_generated_members_of_each_list(
        choices in prop::collection::vec((0..18usize, 1..5usize, 0..3usize), 3..42),
        hidden_only in any::<bool>(),
        selected in any::<bool>(),
    ) {
        let session = MutationSession::new();
        let mut counts = BTreeMap::<&str, usize>::new();
        let mut body = String::new();
        for (i, (which, n, where_)) in choices.into_iter().enumerate() {
            let name = format!("Entry{i}");
            let text = layout("Plain Layout", &format!("{name}\n"));
            let mut keys = Vec::new();
            let value = match which {
                0 => {
                    keys.push("footnote");
                    inset("Foot", &text)
                }
                1 => {
                    keys.push("note");
                    inset("Note Greyedout", &text)
                }
                2 => {
                    keys.push("marginalnote");
                    inset("Marginal", &text)
                }
                3 => {
                    keys.extend(["index", "index:subject"]);
                    inset("Index subject", &text)
                }
                4 => {
                    keys.extend(["index", "index:idx"]);
                    inset("Index idx", &text)
                }
                5 => {
                    keys.push("cases");
                    inset("Flex Example", &text)
                }
                6 => {
                    keys.extend(["change", "change", "table"]);
                    table_change(i + 111)
                }
                7 => {
                    keys.extend(["figure", "figure"]);
                    float("figure", &(graphics("file.png") + &caption(&name)))
                }
                8 => {
                    keys.push("algorithm");
                    float("algorithm", &caption(&name))
                }
                9 => {
                    keys.push("listing");
                    inset("listings", &text)
                }
                10 => {
                    keys.push("external");
                    inset("External", "filename data.csv\n")
                }
                11 => {
                    keys.push("nomencl");
                    inset(
                        "CommandInset nomencl",
                        "LatexCommand nomenclature\nsymbol \"A\"\ndescription \"B\"\n",
                    )
                }
                12 => {
                    keys.push("math-macro");
                    inset("FormulaMacro \\newcommand{\\x}{1}", "")
                }
                13 => {
                    keys.extend(std::iter::repeat_n("equation", n + usize::from(n > 1)));
                    let rows = vec!["a&=b"; n].join("\\\\\n");
                    inset(
                        "Formula",
                        &format!("\\begin{{align}}\n{rows}\n\\end{{align}}\n"),
                    )
                }
                14 => inset("Formula $x$", ""),
                15 => {
                    keys.push("change");
                    format!("\\change_inserted 1 {i}\n{name}\n\\change_unchanged\n")
                }
                16 => {
                    keys.push("cases");
                    format!("{name}\n")
                }
                _ => {
                    keys.push("tableofcontents");
                    format!("{name}\n")
                }
            };
            let paragraph = layout(
                match which {
                    16 => "Case",
                    17 => "Section",
                    _ => "Standard",
                },
                &value,
            );
            let container = where_ != 0;
            let inverted = where_ == 2;
            let included = if hidden_only {
                container
            } else {
                !container || selected != inverted
            };
            if included {
                for key in keys {
                    *counts.entry(key).or_default() += 1;
                }
            }
            if container {
                *counts.entry("branch").or_default() += 1;
                let branch = inset(
                    "Branch draft",
                    &format!(
                        "inverted {}\nstatus open\n{paragraph}",
                        usize::from(inverted)
                    ),
                );
                body.push_str(&layout("Standard", &branch));
            } else {
                body.push_str(&paragraph);
            }
        }
        let header = HEADER.replace(
            "\\selected 0",
            &format!("\\selected {}", usize::from(selected)),
        );
        let file = session.write_lyx("lists.lyx", &body, &header);
        let report = if hidden_only {
            outline(
                &session,
                &file,
                &["--lists", "--scope", "inset[Branch draft]"],
            )
        } else {
            outline(&session, &file, &["--lists"])
        };
        prop_assert_eq!(summary(&report), counts, "{} in {}", report, body);
        if let Some(custom) = report["lists"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["key"] == "cases")
        {
            prop_assert_eq!(&custom["name"], "Case Studies");
        }
    }

    #[test]
    fn change_positions_include_table_axes_and_hidden_drafts_without_renumbering(
        choices in prop::collection::vec((any::<bool>(), any::<bool>(), any::<bool>()), 1..16),
        scope in any::<bool>(),
        nth in 1..24usize,
        enabled in any::<bool>(),
    ) {
        let session = MutationSession::with_config(json!({"sourceLines":enabled}));
        let mut body = String::new();
        let mut expected = Vec::new();
        let mut ordinal = 0;
        for (i, (table, hidden, del)) in choices.into_iter().enumerate() {
            let time = 1700000000 + i;
            let kind = if del { "deleted" } else { "inserted" };
            let name = if del { "Bob" } else { "Alice" };
            let id = if del { 2 } else { 1 };
            let content = if table {
                table_change(time)
            } else {
                format!("\\change_{kind} {id} {time}\nWord{i}\n\\change_unchanged\n")
            };
            let mut record = |kind: &'static str, name: &'static str, text: String| {
                ordinal += 1;
                if scope == hidden {
                    expected.push((ordinal, kind, name, time.to_string(), text));
                }
            };
            if table {
                record("inserted", "Alice", "Table column 1".into());
                record("deleted", "Bob", "Table row 1".into());
            } else {
                record(kind, name, format!("Word{i}"));
            }
            let item = if hidden {
                inset("Branch draft", &layout("Plain Layout", &content))
            } else {
                content
            };
            body.push_str(&layout("Standard", &item));
        }
        let file = session.write_lyx("changes.lyx", &body, HEADER);
        let mut args = vec!["change"];
        if scope {
            args.extend(["--scope", "inset[Branch draft]"]);
        }
        let all = outline(&session, &file, &args);
        let entries = all["items"].as_array().unwrap();
        prop_assert_eq!(entries.len(), expected.len(), "{}", all);
        for (row, (pos, k, name, ts, snippet)) in entries.iter().zip(expected) {
            prop_assert_eq!(&row["nth"], pos);
            prop_assert_eq!(&row["kind"], k);
            prop_assert_eq!(&row["author_name"], name);
            prop_assert_eq!(&row["ts"], &ts);
            prop_assert_eq!(&row["snippet"], &snippet);
            prop_assert_eq!(row.get("line").is_some(), enabled);
            prop_assert!(row["at"].is_string());
        }
        let pick = nth.to_string();
        args.extend(["--nth", &pick]);
        let single = outline(&session, &file, &args);
        let wanted = entries
            .iter()
            .filter(|v| v["nth"] == nth)
            .collect::<Vec<_>>();
        prop_assert_eq!(&single["items"], &json!(wanted));
    }

    #[test]
    fn discovery_keeps_change_state_at_nested_labels_references_and_tex(
        actions in prop::collection::vec((0..5usize, 0..8usize, any::<bool>()), 3..38),
        crlf in any::<bool>(),
    ) {
        let session = MutationSession::new();
        let mut body = String::new();
        let mut changes = 0;
        let mut current = String::new();
        for (i, (mark, item, wrap)) in actions.into_iter().enumerate() {
            current.push_str(match mark {
                1 => {
                    changes += 1;
                    "\\change_inserted 1 101\n"
                }
                2 => {
                    changes += 1;
                    "\\change_deleted 2 202\n"
                }
                3 => "\\change_unchanged\n",
                _ => "",
            });
            current.push_str(&format!("\\emph on\nWords{i}\n\\emph default\n"));
            let key = format!("key:{}", i % 4);
            let value = match item {
                0 => label(&key),
                1 => reference(&key),
                2 => inset(
                    "ERT",
                    &layout("Plain Layout", &format!("\\backslash\nref{{{key}}}\n")),
                ),
                3 => inset(
                    "Formula",
                    &format!("\\begin{{equation}}\na=1\\label{{{key}}}\n\\end{{equation}}\n"),
                ),
                4 => inset(
                    "CommandInset citation",
                    &format!("LatexCommand cite\nkey \"{key}\"\n"),
                ),
                5 => {
                    changes += 1;
                    inset(
                        "Foot",
                        &layout(
                            "Plain Layout",
                            "\\change_inserted 2 500\nInner text\n\\change_unchanged\n",
                        ),
                    )
                }
                _ => String::new(),
            };
            current.push_str(&value);
            if wrap {
                body.push_str(&layout("Standard", &current));
                current.clear();
            }
        }
        body.push_str(&layout("Standard", &current));
        let file = session.write_lyx("evidence.lyx", &body, HEADER);
        if crlf {
            let raw = fs::read_to_string(&file).unwrap();
            fs::write(&file, raw.replace('\n', "\r\n")).unwrap();
        }
        let plain = outline(&session, &file, &["--lists"]);
        let scoped = outline(&session, &file, &["--lists", "--scope", "layout"]);
        prop_assert_eq!(
            summary(&plain).get("change").copied().unwrap_or(0),
            changes,
            "{}",
            body
        );
        prop_assert_eq!(plain, scoped, "{}", body);
    }

    // Compare discovery with both detailed reports. The master may
    // refer forward to keys in active inputs and unknown bibliography
    // entries. ERT, deleted targets and external keys stay unverified.
    #[test]
    fn discovery_counts_agree_with_the_complete_reports_across_child_files(
        actions in prop::collection::vec((0..9usize, 0..6usize, any::<bool>()), 2..30),
        child in 0..4usize,
        scoped in any::<bool>(),
        lines in any::<bool>(),
    ) {
        let session = MutationSession::with_config(json!({"sourceLines":lines}));
        let mut body = String::new();
        let mut child_text = String::new();
        for (i, (kind, k, deleted)) in actions.into_iter().enumerate() {
            let key = format!("key:{k}");
            let mut text = match kind {
                0 => label(&key),
                1 => reference(&format!("{key},key:0,{key}")),
                2 => inset(
                    "Formula",
                    &format!(
                        "\\begin{{equation}}\nx=1\\label{{{key}}}\\ref{{key:1}}\n\\end{{equation}}\n"
                    ),
                ),
                3 => inset(
                    "ERT",
                    &layout("Plain Layout", &format!("\\backslash\nlabel{{{key}}}\n")),
                ),
                4 => inset(
                    "CommandInset citation",
                    &format!("LatexCommand cite\nkey \"{key}\"\n"),
                ),
                5 => inset(
                    "CommandInset bibitem",
                    &format!("LatexCommand bibitem\nkey \"{key}\"\n"),
                ),
                6 => inset(
                    "CommandInset ref",
                    &format!(
                        "LatexCommand ref\nreference \"{key}\"\nfilenames \"{key}@other.lyx\"\n"
                    ),
                ),
                7 => inset(
                    "CommandInset include",
                    &format!(
                        "LatexCommand lstinputlisting\nlstparams \"label={key},caption={{Title{i}}}\"\nfilename \"code.rs\"\n"
                    ),
                ),
                _ => {
                    child_text.push_str(&layout("Section", &format!("Child{i}\n{}", label(&key))));
                    reference(&key)
                }
            };
            if deleted {
                text = format!("\\change_deleted 1 123\n{text}\\change_unchanged\n");
            }
            body.push_str(&layout(
                if i % 2 == 0 { "Section" } else { "Standard" },
                &format!("Title{i}\n{text}"),
            ));
        }
        let include = inset(
            "CommandInset include",
            "LatexCommand input\nfilename \"child.lyx\"\n",
        );
        for _ in 0..child {
            body.push_str(&layout("Standard", &include));
        }
        if child != 2 {
            session.write_lyx("child.lyx", &child_text, HEADER);
        }
        let file = session.write_lyx("main.lyx", &body, HEADER);
        let get = |key| {
            if scoped {
                outline(&session, &file, &[key, "--scope", "layout[Section]"])
            } else {
                outline(&session, &file, &[key])
            }
        };
        let catalog = get("--lists");
        let counts = summary(&catalog);
        let labels = get("label");
        let broken = get("brokenrefs");
        let mut expected = 0;
        for row in labels["labels"].as_array().unwrap() {
            expected += 1 + row["references"].as_array().unwrap().len();
        }
        for bucket in ["references", "missing", "unverified"] {
            expected += labels[bucket].as_array().unwrap().len();
        }
        prop_assert_eq!(
            counts.get("label").copied().unwrap_or(0),
            expected,
            "{}",
            labels
        );
        let issues = broken["items"].as_array().unwrap().len();
        prop_assert_eq!(
            counts.get("brokenrefs").copied().unwrap_or(0),
            issues,
            "{}",
            broken
        );
    }

    // An author's adjacent saved markers share the same closing boundary.
    // The Changes list still has a separate suffix and position for each.
    #[test]
    fn adjacent_runs_end_at_the_next_author_kind_or_unchanged_boundary(
        groups in
            prop::collection::vec((1..3i32, any::<bool>(), 1..36usize, any::<bool>()), 1..9),
        mode in 0..3usize,
        wanted in any::<usize>(),
        show_lines in any::<bool>(),
    ) {
        let session = MutationSession::with_config(json!({"sourceLines":show_lines}));
        let mut changes = Vec::new();
        let mut content = String::new();
        for (author, deleted, count, close) in groups {
            let kind = if deleted { "deleted" } else { "inserted" };
            for index in 0..count {
                let n = changes.len() + 1;
                let word = if n % 17 == 0 {
                    format!("Hit{n}🙂")
                } else {
                    format!("v{n}字")
                };
                let ends = close && index + 1 == count;
                content.push_str(&format!("\\change_{kind} {author} {}\n{word}\n", 1000 + n));
                if ends {
                    content.push_str("\\change_unchanged\n");
                }
                changes.push((kind, author, word, ends));
            }
        }
        let file = session.write_lyx("suffix.lyx", &layout("Standard", &content), HEADER);
        let source = fs::read_to_string(&file).unwrap();
        let lines: Vec<_> = source
            .lines()
            .enumerate()
            .filter_map(|(i, line)| {
                (line.starts_with("\\change_inserted ") || line.starts_with("\\change_deleted "))
                    .then_some(i + 1)
            })
            .collect();
        let mut expected = Vec::new();
        let pos = wanted % changes.len();
        for (i, &(kind, author, ref word, closed)) in changes.iter().enumerate() {
            let mut snippet = word.clone();
            if !closed {
                for &(next, who, ref text, end) in &changes[i + 1..] {
                    if (next, who) != (kind, author) {
                        break;
                    }
                    snippet.push_str(&format!("\\change_{kind}{{{text}}}"));
                    if end || snippet.len() >= 200 {
                        break;
                    }
                }
            }
            snippet.truncate(snippet.floor_char_boundary(200));
            if mode == 1 && !snippet.contains("Hit") || mode == 2 && i != pos {
                continue;
            }
            expected.push((i, kind, author, snippet, i + 1 == changes.len() && !closed));
        }
        let number = (pos + 1).to_string();
        let mut args = vec!["change"];
        match mode {
            1 => args.extend(["--filter", "hIt"]),
            2 => args.extend(["--nth", &number]),
            _ => {}
        }
        let result = outline(&session, &file, &args);
        let items = result["items"].as_array().unwrap();
        prop_assert_eq!(items.len(), expected.len());
        for (row, (i, kind, author, snippet, paragraph_break)) in items.iter().zip(expected) {
            prop_assert_eq!(&row["nth"], i + 1);
            prop_assert_eq!(&row["kind"], kind);
            prop_assert_eq!(&row["author"], author);
            prop_assert_eq!(&row["ts"], &(1001 + i).to_string());
            prop_assert_eq!(&row["snippet"], &snippet);
            prop_assert_eq!(row.get("paragraph_break").is_some(), paragraph_break);
            prop_assert_eq!(row["line"].as_u64(), show_lines.then_some(lines[i] as u64));
        }
    }

    #[test]
    fn change_filters_match_snippets_without_searching_author_metadata_or_rebuilding_ranks(
        markers in prop::collection::vec((1..4i32, any::<bool>(), 0..4usize), 1..22),
        term in prop::sample::select(vec![
            "alICe",
            "Δ",
            "row ",
            "Κόσμος",
            "üB",
            "column",
            "inserted",
            " ",
        ]),
        custom in any::<bool>(),
        scope in any::<bool>(),
        source_lines in any::<bool>(),
    ) {
        let session = MutationSession::with_config(json!({"sourceLines":source_lines}));
        let mut body = String::new();
        for (i, (author, delete, choice)) in markers.iter().enumerate() {
            let content = if *choice == 0 {
                table_change(670 + i)
            } else {
                let kind = if *delete { "deleted" } else { "inserted" };
                let text = ["", "Δάσος", "  Übersetzung  ", "Κόσμος"]
                    .get(*choice)
                    .unwrap();
                format!(
                    "\\change_{kind} {author} {}\n{text}\n\\change_unchanged\n",
                    300 + i
                )
            };
            body.push_str(&layout(
                if custom && i % 3 == 0 {
                    "Case"
                } else {
                    "Standard"
                },
                &content,
            ));
        }
        let header = HEADER.replace("AddToToc cases", "AddToToc change");
        let file = session.write_lyx("changes.lyx", &body, &header);
        let mut args = vec!["change"];
        if scope {
            args.extend(["--scope", "layout[Standard]"]);
        }
        let all = outline(&session, &file, &args);
        args.extend(["--filter", term]);
        let subset = outline(&session, &file, &args);
        let wanted = all["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| {
                let fields = ["number", "text", "snippet"]
                    .into_iter()
                    .filter_map(|key| row[key].as_str())
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>();
                fields
                    .join(" ")
                    .to_lowercase()
                    .contains(&term.to_lowercase())
            })
            .collect::<Vec<_>>();
        prop_assert_eq!(&subset["items"], &json!(wanted));
        for row in all["items"].as_array().unwrap() {
            if row["author"] == 3 {
                prop_assert_eq!(row.get("author_name"), Some(&Value::Null));
            }
            if row["row"] == 1 || row["column"] == 1 {
                prop_assert!(row["at"].as_str().unwrap().contains("Tabular"));
            }
        }
    }
}
