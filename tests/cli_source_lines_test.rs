mod common;

use common::{MutationSession, path_arg};
use lq::validate_live_response;
use serde_json::json;
use std::fs;
use std::path::Path;

const PARAGRAPHS: &str = "\\begin_layout Standard\nFirst paragraph\n\\end_layout\n\
                          \\begin_layout Standard\nSecond paragraph\n\\end_layout\n";

fn saved_line(file: &Path, text: &str) -> usize {
    fs::read_to_string(file)
        .unwrap()
        .lines()
        .position(|line| line == text)
        .unwrap_or_else(|| panic!("No saved line {text:?} in {}", file.display()))
        + 1
}

#[test]
fn read_reports_the_saved_line_of_each_match_when_enabled() {
    let env = MutationSession::with_config(json!({ "sourceLines": true }));
    let file = env.write_lyx("lines.lyx", PARAGRAPHS, "\\textclass article\n");
    let result = env.run(&["read", path_arg(&file), "layout[Standard]"]);
    assert_eq!(result["data"][0]["line"], 7);
    assert_eq!(result["data"][1]["line"], 10);
    assert!(result["data"][0]["children"][0].get("line").is_none());
}

#[test]
fn read_selector_unions_report_unique_matches_in_saved_order() {
    let env = MutationSession::with_config(json!({ "sourceLines": true }));
    let file = env.write_lyx(
        "union.lyx",
        "\\begin_layout Section\nFirst heading\n\\end_layout\n\
         \\begin_layout Standard\nBody text\n\\end_layout\n\
         \\begin_layout Section\nMiddle heading\n\\end_layout\n\
         \\begin_layout Section\nLast heading\n\\end_layout\n\
         \\begin_layout Standard\nTail only\n\\end_layout\n",
        "\\textclass article\n",
    );
    let [first, middle, last, tail] = [
        "First heading",
        "Middle heading",
        "Last heading",
        "Tail only",
    ]
    .map(|text| json!(saved_line(&file, text) - 1));
    for selector in [
        "layout[Section], layout[Standard]:contains(Tail only)",
        "layout[Standard]:contains(Tail only), layout[Section], layout[Section]:last",
    ] {
        let result = env.run(&["read", path_arg(&file), selector]);
        assert_eq!(result["count"], 4);
        let actual: Vec<_> = result["data"]
            .as_array()
            .unwrap()
            .iter()
            .map(|node| &node["line"])
            .collect();
        assert_eq!(actual, [&first, &middle, &last, &tail], "{selector}");
        let text = env.run(&["read", path_arg(&file), selector, "--text-only"]);
        assert_eq!(
            text["text"],
            "layout[Section] First heading\n\nlayout[Section] Middle heading\n\nlayout[Section] Last heading\n\nlayout[Standard] Tail only\n"
        );
    }
    let positional = env.run(&[
        "read",
        path_arg(&file),
        "layout[Standard]:contains(Tail only), layout[Section]:last, layout[Section]:first",
    ]);
    let actual: Vec<_> = positional["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|node| &node["line"])
        .collect();
    assert_eq!(actual, [&first, &last, &tail]);
}

#[test]
fn structural_sibling_reads_keep_nested_matches_in_saved_order() {
    let env = MutationSession::with_config(json!({ "sourceLines": true }));
    let file = env.write_lyx(
        "nested.lyx",
        "\\begin_layout Standard\nOuter A\n\\begin_inset Foot\nstatus open\n\n\
         \\begin_layout Plain Layout\nInner A\n\\end_layout\n\
         \\begin_layout Plain Layout\nInner B\n\\end_layout\n\\end_inset\n\\end_layout\n\
         \\begin_layout Standard\nOuter B\n\\end_layout\n",
        "\\textclass article\n",
    );
    let read = env.run(&["read", path_arg(&file), "layout ~ layout"]);
    let lines: Vec<_> = read["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|node| node["line"].as_u64().unwrap() as usize)
        .collect();
    assert_eq!(
        lines,
        [
            saved_line(&file, "Inner B") - 1,
            saved_line(&file, "Outer B") - 1
        ]
    );
}

#[test]
fn init_toggles_source_lines_for_the_active_state_directory() {
    let env = MutationSession::new();
    let file = env.write_lyx("lines.lyx", PARAGRAPHS, "\\textclass article\n");
    let read = || env.run(&["read", path_arg(&file), "layout"]);

    assert!(read()["data"][0].get("line").is_none());
    assert_eq!(env.run(&["init", "--global"])["data"]["sourceLines"], false);
    let global_config = env.home.path().join(".lq/config.json");
    let stored: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(global_config).unwrap()).unwrap();
    assert!(stored.get("sourceLines").is_none());
    assert_eq!(
        env.run(&["init", "--global", "--source-lines", "off"])["data"]["sourceLines"],
        false
    );
    assert!(read()["data"][0].get("line").is_none());
    assert_eq!(
        env.run(&["init", "--global", "--source-lines", "on"])["data"]["sourceLines"],
        true
    );
    assert_eq!(read()["data"][0]["line"], 7);

    let local = env.work.path().join(".lq");
    fs::create_dir(&local).unwrap();
    assert!(read()["data"][0].get("line").is_none());
    let created = env.run(&["init"]);
    assert_eq!(created["action"], "created");
    assert_eq!(created["data"]["sourceLines"], false);
    assert!(read()["data"][0].get("line").is_none());
    fs::write(local.join("config.json"), "{}").unwrap();
    assert!(read()["data"][0].get("line").is_none());
    assert_eq!(env.run(&["init"])["data"]["sourceLines"], false);

    assert_eq!(
        env.run(&["init", "--source-lines", "on"])["data"]["sourceLines"],
        true
    );
    assert_eq!(
        env.run(&["init", "--author-name", "Alice"])["data"]["sourceLines"],
        true
    );
    assert_eq!(read()["data"][0]["line"], 7);
    assert_eq!(
        env.run(&["init", "--source-lines", "off"])["data"]["sourceLines"],
        false
    );
    assert!(read()["data"][0].get("line").is_none());

    let error = env.run(&["read", path_arg(&file), "layout", "--source-lines", "on"]);
    assert_eq!(error["code"], "INVALID_FLAG");
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains("lq init --source-lines")
    );
}

#[test]
fn read_and_dump_report_only_the_selected_source_lines_for_lf_and_crlf() {
    let env = MutationSession::with_config(json!({ "sourceLines": true }));
    let one = "layout[Standard]:nth-match(1)";
    for ending in ["\n", "\r\n"] {
        let file = env.write_lyx("endings.lyx", PARAGRAPHS, "\\textclass article\n");
        let source = fs::read_to_string(&file).unwrap().replace('\n', ending);
        fs::write(&file, source).unwrap();
        let file = path_arg(&file);
        assert_eq!(env.run(&["read", file, one, "--text-only"])["line"], 7);
        assert_eq!(
            env.run(&["read", file, one, "--text-only", "--count"])["line"],
            7
        );
        assert!(
            env.run(&["read", file, one, "--count"])
                .get("line")
                .is_none()
        );
        for selector in ["layout[Standard]", "layout[Standard]:nth-match(3)"] {
            assert!(
                env.run(&["read", file, selector, "--text-only"])
                    .get("line")
                    .is_none()
            );
        }
        assert_eq!(
            env.run(&["read", file, "property[textclass]"])["data"][0]["line"],
            4
        );
        assert_eq!(
            env.run(&["read", file, "layout[Standard]:nth-match(1) text"])["data"][0]["line"],
            8
        );

        assert_eq!(
            env.run(&["dump", file, one, "--depth", "0"])["data"]["line"],
            7
        );
        let many = env.run(&["dump", file, "layout[Standard]"]);
        assert_eq!(many["data"][0]["line"], 7);
        assert_eq!(many["data"][1]["line"], 10);
        assert!(many["data"][0]["children"][0].get("line").is_none());
        assert!(!env.run(&["dump", file]).to_string().contains("\"line\":"));
    }
}

#[test]
fn find_reports_the_owner_and_the_start_of_each_saved_match() {
    let env = MutationSession::with_config(json!({ "sourceLines": true }));
    let file = env.write_lyx(
        "find.lyx",
        concat!(
            "\\begin_layout Standard\npré \n\\emph on\nword\n\\emph default\n\\end_layout\n",
            "\\begin_layout Standard\npré \n\\change_deleted 1 1\nremoved\n",
            "\\change_unchanged\n\\change_inserted 1 2\nword\n\\change_unchanged\n\\end_layout\n",
            "\\begin_layout Standard\n\\begin_inset Note Note\nstatus open\n",
            "\\begin_layout Plain Layout\npré word\n\\end_layout\n\\end_inset\n\\end_layout\n",
        ),
        "\\textclass article\n\\author 1 \"Alice\"\n",
    );
    let file = path_arg(&file);
    let result = env.run(&["find", file, "pré word"]);
    let paragraphs = result["paragraphs"].as_array().unwrap();
    assert_eq!(paragraphs.len(), 2);
    assert_eq!(paragraphs[0]["line"], 8);
    assert_eq!(
        paragraphs[0]["matches"][0],
        json!({"match":"pré word","start":0,"end":8,"line":9})
    );
    assert_eq!(paragraphs[1]["line"], 14);
    assert_eq!(paragraphs[1]["matches"][0]["line"], 15);

    let result = env.run(&["find", file, "--regex", r"\bword$"]);
    assert_eq!(
        result["paragraphs"][0]["matches"][0],
        json!({"match":"word","start":4,"end":8,"line":11})
    );
    assert_eq!(result["paragraphs"][1]["matches"][0]["line"], 20);
    assert_eq!(
        env.run(&["find", file, "--regex", "^"])["paragraphs"],
        json!([])
    );

    let note = env.run(&[
        "find",
        file,
        "--scope",
        "inset[Note] layout[Plain Layout]",
        "word",
    ]);
    assert_eq!(note["paragraphs"][0]["line"], 26);
    assert_eq!(note["paragraphs"][0]["matches"][0]["line"], 27);
    assert_eq!(
        env.run(&["find", file, "--count", "pré word"]),
        json!({"count": 2, "warnings": []})
    );
}

#[test]
fn set_and_snapshot_undo_report_lines_from_the_bytes_each_command_saved() {
    let env = MutationSession::with_config(json!({ "sourceLines": true }));
    let off = MutationSession::with_config(json!({ "sourceLines": false }));
    let file = env.write_lyx("lines.lyx", PARAGRAPHS, "\\textclass article\n");
    let other = off.write_lyx("lines.lyx", PARAGRAPHS, "\\textclass article\n");

    let edit = |env: &MutationSession, file: &Path| {
        env.run(&[
            "set",
            path_arg(file),
            "layout[Standard]",
            "--replace-all",
            "Changed\nExtra line",
        ])
    };
    let result = edit(&env, &file);
    assert_eq!(result["modified_nodes"], 2);
    let saved = fs::read_to_string(&file).unwrap();
    assert!(saved.contains("Changed\nExtra line\n"));
    assert_eq!(saved.lines().nth(10), Some("\\begin_layout Standard"));
    assert_eq!(result["changes"][0]["line"], 7);
    assert_eq!(result["changes"][1]["line"], 11);

    let without_lines = edit(&off, &other);
    assert!(without_lines["changes"][0].get("line").is_none());
    assert_eq!(fs::read(&file).unwrap(), fs::read(&other).unwrap());

    let undo = env.run(&["undo", path_arg(&file)]);
    assert_eq!(undo["method"], "snapshot");
    assert_eq!(undo["undone_changes"], 2);
    assert_eq!(undo["changes"][0]["line"], 7);
    assert_eq!(undo["changes"][1]["line"], 10);
    assert!(fs::read_to_string(&file).unwrap().contains(PARAGRAPHS));
}

#[test]
fn selector_union_edits_each_target_once_and_snapshot_restores_the_saved_file() {
    let env = MutationSession::with_config(json!({ "sourceLines": true }));
    let file = env.write_lyx("union.lyx", PARAGRAPHS, "\\textclass article\n");
    let before = fs::read(&file).unwrap();
    let selector = "layout[Standard]:last, layout[Standard]:first, layout[Standard]:last";
    let edit = env.run(&[
        "set",
        path_arg(&file),
        selector,
        "--find",
        "paragraph",
        "sentence",
    ]);
    assert_eq!(edit["modified_nodes"], 2);
    let read = env.run(&["read", path_arg(&file), selector, "--text-only"]);
    assert_eq!(
        read["text"],
        "layout[Standard] First sentence\n\nlayout[Standard] Second sentence\n"
    );
    let undo = env.run(&["undo", path_arg(&file)]);
    assert_eq!(undo["method"], "snapshot");
    assert_eq!(undo["undone_changes"], 2);
    assert_eq!(fs::read(&file).unwrap(), before);
}

#[test]
fn mutations_link_to_surviving_anchors_and_replay_owners() {
    let env = MutationSession::with_config(json!({ "sourceLines": true }));
    let file = env.write_lyx("anchors.lyx", PARAGRAPHS, "\\textclass article\n");
    let second = "layout[Standard]:nth-match(2)";
    let insert = env.run(&[
        "insert",
        path_arg(&file),
        second,
        "before",
        "--layout",
        "Standard",
        "--text",
        "New paragraph",
    ]);
    assert_eq!(insert["matched_nodes"], 1);
    assert_eq!(
        insert["changes"][0]["line"],
        saved_line(&file, "Second paragraph") - 1
    );

    let deleted = env.run(&["delete", path_arg(&file), "layout[Standard]:nth-match(1)"]);
    assert_eq!(deleted["deleted_nodes"], 1);
    assert!(deleted["changes"][0].get("line").is_none());

    let tracked = MutationSession::with_config(
        json!({ "sourceLines": true, "trackChanges": true, "authorName": "Alice" }),
    );
    let file = tracked.write_lyx(
        "tracked.lyx",
        "\\begin_layout Standard\nOriginal text\n\\end_layout\n\\begin_layout Section\nA section\n\\end_layout\n",
        "\\textclass article\n",
    );
    let path = path_arg(&file);
    let set = tracked.run(&["set", path, "layout[Standard] text", "Replacement"]);
    assert_eq!(set["changes"][0]["text"], "Original text");
    assert!(set["changes"][0].get("line").is_none());
    let changes = tracked.run(&["outline", path, "change"]);
    let source = fs::read_to_string(&file).unwrap();
    for (index, marker) in [r"\change_deleted ", r"\change_inserted "]
        .into_iter()
        .enumerate()
    {
        let marker_line = source
            .lines()
            .position(|line| line.starts_with(marker))
            .unwrap()
            + 1;
        assert_eq!(changes["items"][index]["line"], marker_line);
    }

    let undo = tracked.run(&["undo", path, "layout[Standard]"]);
    assert_eq!(undo["method"], "replay");
    assert_eq!(undo["undone_changes"], 2);
    for change in undo["changes"].as_array().unwrap() {
        assert_eq!(change["line"], saved_line(&file, "\\begin_layout Standard"));
    }

    let deleted = tracked.run(&["delete", path, "layout[Section]"]);
    assert_eq!(deleted["tracked_deleted_nodes"], 1);
    assert_eq!(
        deleted["changes"][0]["line"],
        saved_line(&file, "\\begin_layout Section")
    );
}

#[test]
fn outline_reports_saved_equation_rows_and_reference_occurrences() {
    let env = MutationSession::with_config(json!({ "sourceLines": true }));
    let file = env.write_lyx(
        "outline.lyx",
        r#"\begin_layout Section
A heading
\end_layout
\begin_layout Standard
\begin_inset Formula \begin{align}
a&=1
\label{eq:first}\\
b&=2 \label{eq:second}\\c&=3
\end{align}
\end_inset
\begin_inset ERT
status open

\begin_layout Plain Layout

\backslash
label{ert:source}
\end_layout
\end_inset
\begin_inset CommandInset ref
LatexCommand ref
reference "missing-target"
\end_inset
\end_layout
"#,
        "\\textclass article\n",
    );
    let path = path_arg(&file);
    assert_eq!(
        env.run(&["outline", path])["items"][0]["line"],
        saved_line(&file, "\\begin_layout Section")
    );
    assert!(
        !env.run(&["outline", path, "--lists"])
            .to_string()
            .contains("\"line\":")
    );

    let equations = env.run(&["outline", path, "equation"]);
    let formula = &equations["items"][0];
    assert_eq!(
        formula["line"],
        saved_line(&file, r"\begin_inset Formula \begin{align}")
    );
    let rows = formula["children"].as_array().unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["line"], saved_line(&file, "a&=1"));
    let shared_line = saved_line(&file, r"b&=2 \label{eq:second}\\c&=3");
    assert_eq!(rows[1]["line"], shared_line);
    assert_eq!(rows[2]["line"], shared_line);

    let labels = env.run(&["outline", path, "label"]);
    let definitions = labels["labels"].as_array().unwrap();
    for (key, text) in [
        ("eq:first", r"\label{eq:first}\\"),
        ("ert:source", r"\backslash"),
    ] {
        let entry = definitions
            .iter()
            .find(|entry| entry["key"] == key)
            .unwrap();
        assert_eq!(entry["line"], saved_line(&file, text));
    }
    let refs = env.run(&["outline", path, "brokenrefs"]);
    assert_eq!(
        refs["items"][0]["line"],
        saved_line(&file, r"\begin_inset CommandInset ref")
    );

    let paper = env.copy_fixture("Synthetic/outline_audit/paper.lyx", "paper.lyx");
    let appendix = env.copy_fixture("Synthetic/outline_audit/appendix.lyx", "appendix.lyx");
    let labels = env.run(&["outline", path_arg(&paper), "label"]);
    let target = &labels["references"][0]["target"];
    assert_eq!(target["file"], "appendix.lyx");
    assert_eq!(
        target["line"],
        saved_line(&appendix, r"\begin_inset CommandInset label")
    );

    let outline = env.run(&["outline", path_arg(&appendix), "table"]);
    let float = &outline["items"][0];
    assert_eq!(
        float["line"],
        saved_line(&appendix, r"\begin_inset Float table")
    );
}

#[test]
fn table_links_to_its_grid_and_status_insets_without_changing_cell_values() {
    let env = MutationSession::with_config(
        json!({ "sourceLines": true, "trackChanges": true, "authorName": "Alice" }),
    );
    let off = MutationSession::new();
    let raw = include_str!("fixtures/Synthetic/table_figure_foot_math.lyx").replace("\r\n", "\n");
    let source = raw.replace(
        "\nB\n\\end_layout",
        concat!(
            "\nB\n\\begin_inset Foot\nstatus open\n\\begin_layout Plain Layout\nCell footnote\n",
            "\\end_layout\n\\end_inset\n\\end_layout",
        ),
    );
    let file = env.write_file("table.lyx", &source);
    let path = path_arg(&file);
    let read = env.run(&["table", path]);
    let grid_line = saved_line(&file, r"\begin_inset Tabular");
    assert_eq!(read["line"], grid_line);
    assert_eq!(
        read["insets_with_status"][0]["line"],
        saved_line(&file, "Cell footnote") - 3
    );
    let without_lines = off.run(&["table", path]);
    assert_eq!(read["data"], without_lines["data"]);
    assert!(without_lines.get("line").is_none());
    assert!(without_lines["insets_with_status"][0].get("line").is_none());
    let figures = env.run(&["outline", path, "figure"]);
    let figure = &figures["items"][0];
    assert_eq!(
        figure["line"],
        saved_line(&file, r"\begin_inset Float figure")
    );
    assert_eq!(
        figure["children"][0]["line"],
        saved_line(&file, r"\begin_inset Graphics")
    );

    let no_op = env.run(&["table", path, "set", "--data", r#"{"1,1":"A"}"#]);
    assert_eq!(no_op["line"], grid_line);
    assert_eq!(fs::read_to_string(&file).unwrap(), source);

    let write = env.run(&["table", path, "set", "--data", r#"{"1,1":"Edited"}"#]);
    let written_line = saved_line(&file, r"\begin_inset Tabular");
    assert_ne!(written_line, grid_line);
    assert_eq!(write["line"], written_line);

    let start = raw.find(r"\begin_inset Tabular").unwrap();
    let closing = "</lyxtabular>\n\\end_inset";
    let end = raw[start..].find(closing).unwrap() + start + closing.len();
    let grid = &raw[start..end];
    let float = format!(
        concat!(
            "\\begin_inset Float table\nstatus open\n\\begin_layout Plain Layout\n",
            "\\begin_inset Caption Standard\n\\begin_layout Plain Layout\nTwo grids\n\\end_layout\n",
            "\\end_inset\n\\end_layout\n\\begin_layout Plain Layout\n{0}\n{0}\n\\end_layout\n\\end_inset",
        ),
        grid
    );
    let ambiguous = env.write_file("ambiguous.lyx", &raw.replace(grid, &float));
    let error = env.run(&["table", path_arg(&ambiguous), "--number", "1"]);
    assert_eq!(error["code"], "INVALID_CONTEXT");
    let candidates = error["candidates"].as_array().unwrap();
    assert_eq!(candidates.len(), 2);
    let positions = fs::read_to_string(&ambiguous)
        .unwrap()
        .lines()
        .enumerate()
        .filter_map(|(index, text)| (text == r"\begin_inset Tabular").then_some(index + 1))
        .collect::<Vec<_>>();
    assert_eq!(candidates[0]["line"], positions[0]);
    assert_eq!(candidates[1]["line"], positions[1]);
    let tables = env.run(&["outline", path_arg(&ambiguous), "table"]);
    assert_eq!(
        tables["items"][0]["line"],
        saved_line(&ambiguous, r"\begin_inset Float table")
    );
    assert_eq!(tables["items"][0]["children"][0]["line"], positions[0]);
    assert_eq!(tables["items"][0]["children"][1]["line"], positions[1]);
}

#[test]
fn preview_lines_follow_the_saved_files_across_nested_includes_and_recovery() {
    let env = MutationSession::with_config(json!({ "sourceLines": true }));
    let layout = env.write_file(
        "layouts/article.layout",
        "Style Standard\nAlign Block\nEnd\n",
    );
    let init = env.run(&[
        "init",
        "--global",
        "--layouts-dir",
        path_arg(layout.parent().unwrap()),
    ]);
    assert_eq!(init["data"]["sourceLines"], true);

    let header = "\\textclass article\n";
    let leaf = env.write_lyx(
        "leaf.lyx",
        "\\begin_layout Standard\nLeaf text\n\\end_layout\n",
        header,
    );
    let include = |file: &str| {
        format!(
            "\\begin_inset CommandInset include\nLatexCommand input\nfilename \"{file}\"\n\\end_inset\n"
        )
    };
    let middle = env.write_lyx(
        "middle.lyx",
        &format!(
            "\\begin_layout Standard\nMiddle text\n{}\\end_layout\n",
            include("leaf.lyx"),
        ),
        header,
    );
    let root = env.write_lyx(
        "root.lyx",
        &format!(
            "\\end_layout\n\\begin_layout Standard\nRoot text\n{}\\end_layout\n",
            include("middle.lyx"),
        ),
        header,
    );

    let response = env.run(&["preview", path_arg(&root)]);
    assert!(response["html"].as_str().unwrap().contains("Leaf text"));
    let tokens = response["tokens"].as_array().unwrap();
    let root_owner = &tokens
        .iter()
        .find(|token| token["bundle"].get("file").is_none())
        .unwrap()["bundle"];
    assert_eq!(
        root_owner["line"],
        saved_line(&root, r"\begin_layout Standard")
    );

    for (owner, via) in [(&middle, &root), (&leaf, &middle)] {
        let name = owner.file_name().unwrap().to_str().unwrap();
        let parent_name = via.file_name().unwrap().to_str().unwrap();
        let bundle = &tokens
            .iter()
            .find(|token| {
                token["bundle"]["file"]
                    .as_str()
                    .is_some_and(|file| file.ends_with(name))
            })
            .unwrap()["bundle"];
        assert_eq!(bundle["line"], saved_line(owner, r"\begin_layout Standard"));
        assert!(
            bundle["via"]["file"]
                .as_str()
                .unwrap()
                .ends_with(parent_name)
        );
        assert_eq!(
            bundle["via"]["line"],
            saved_line(via, r"\begin_inset CommandInset include")
        );
    }

    validate_live_response(&response).unwrap();
    let foreign = tokens
        .iter()
        .position(|token| token["bundle"].get("via").is_some())
        .unwrap();
    let mut integral = response.clone();
    integral["tokens"][foreign]["bundle"]["line"] = json!(7.0);
    integral["tokens"][foreign]["bundle"]["via"]["line"] = json!(12.0);
    let checked = validate_live_response(&integral).unwrap();
    assert_eq!(checked.tokens[foreign].bundle.line, Some(7));
    assert_eq!(
        checked.tokens[foreign].bundle.via.as_ref().unwrap().line,
        Some(12)
    );
    for invalid in [
        json!(0),
        json!(-1),
        json!(1.5),
        json!("12"),
        json!(null),
        json!(4294967296_u64),
    ] {
        let mut broken = response.clone();
        broken["tokens"][foreign]["bundle"]["line"] = invalid.clone();
        assert!(
            validate_live_response(&broken)
                .unwrap_err()
                .message
                .contains("bundle.line")
        );
        let mut broken = response.clone();
        broken["tokens"][foreign]["bundle"]["via"]["line"] = invalid;
        assert!(
            validate_live_response(&broken)
                .unwrap_err()
                .message
                .contains("via.line")
        );
    }

    env.run(&["init", "--global", "--source-lines", "off"]);
    let off = env.run(&["preview", path_arg(&root)]);
    validate_live_response(&off).unwrap();
    assert_eq!(response["html"], off["html"]);
    for token in off["tokens"].as_array().unwrap() {
        assert!(token["bundle"].get("line").is_none());
        assert!(token["bundle"]["via"].get("line").is_none());
    }
}

#[path = "properties/locations.rs"]
mod generated;

#[path = "properties/preview_process.rs"]
mod preview_process;
