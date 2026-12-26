//! Table helper: `insert --table` and `lq table`.

mod common;

use common::{MutationSession, json_warnings, path_arg};
use lq::{NodeKind, parse, query};
use serde_json::{Value, json};
use std::fs;
use std::path::Path;

const HEADER: &str = "\\textclass article\n";
const AUTHOR_ALICE: &str = "\\author 1 \"Alice\"\n\\change_tracking true\n";

const PARA: &str = r"\begin_layout Standard
Hello
\end_layout
";

fn code(v: &Value) -> &str {
    v["code"].as_str().unwrap_or("")
}

#[test]
fn ambiguous_author_blocks_table_edits_but_allows_reads() {
    let env = MutationSession::tracked("Alex");
    let file = env.write_lyx(
        "ids.lyx",
        &single_cell("Body"),
        "\\textclass article\n\\author 11 \"Alex\"\n\\author 22 \"Alex\"\n",
    );
    let p = path_arg(&file);
    let before = fs::read(&file).unwrap();
    assert_eq!(env.run(&["table", p])["data"][0][0], "Body");
    for op in [&["add-row"][..], &["set", "--data", r#"{"1,1":"Edited"}"#]] {
        let mut args = vec!["table", p];
        args.extend(op);
        assert_eq!(code(&env.run(&args)), "AMBIGUOUS_AUTHOR");
        assert_eq!(fs::read(&file).unwrap(), before);
    }
}

#[test]
fn orphaned_row_and_column_changes_reserve_the_generated_author_id() {
    let env = MutationSession::tracked("Reviewer");
    for (tag, marked) in [
        ("<row>", "<row change=\"deleted -1570135218 1\">"),
        ("<column ", "<column change=\"inserted -1570135218 2\" "),
    ] {
        let file = env.write_lyx(
            "orphan.lyx",
            &single_cell("Body").replace(tag, marked),
            HEADER,
        );
        let p = path_arg(&file);
        let before = fs::read(&file).unwrap();
        assert_eq!(env.run(&["undo", p, "inset[Tabular]"])["undone_changes"], 0);
        for args in [
            &["table", p, "add-row"][..],
            &["set", p, "layout[Plain Layout]", "Edited"],
        ] {
            let error = env.run(args);
            assert_eq!(code(&error), "AUTHOR_ID_COLLISION", "{error}");
            assert!(error["message"].as_str().unwrap().contains("-1570135218"));
            assert_eq!(fs::read(&file).unwrap(), before);
        }
    }
}

#[test]
fn tracked_table_ops_snapshot_undo_restores_original_header_and_bytes() {
    for (op, flags) in [
        ("set", vec!["--data", r#"[["W","X"],["Y","Z"]]"#]),
        ("add-row", vec!["--index", "1"]),
        ("add-column", vec!["--index", "1"]),
        ("delete-row", vec!["--index", "1"]),
        ("delete-column", vec!["--index", "1"]),
    ] {
        let env = MutationSession::tracked("Alice");
        let file = env.write_lyx(
            &format!("snapshot_header_{op}.lyx"),
            &booktabs_table(),
            "\\textclass article\n\\tracking_changes false\n",
        );
        let original = fs::read(&file).unwrap();
        let mut args = vec!["table", path_arg(&file), op];
        args.extend(flags);
        let result = env.run(&args);
        assert!(result.get("code").is_none(), "{op}: {result}");
        assert_ne!(fs::read(&file).unwrap(), original, "{op} must mutate");
        assert!(
            read_file(&file).contains("\\author 215236003 \"Alice\""),
            "{op}"
        );
        let changes = env.run(&["outline", path_arg(&file), "change"]);
        let items = changes["items"].as_array().unwrap();
        assert!(
            !items.is_empty() && items.iter().all(|item| item["author"] == 215236003),
            "{op}: {changes}"
        );
        let undone = env.run(&["undo", path_arg(&file)]);
        assert_eq!(undone["method"], "snapshot", "{op}: {undone}");
        assert_eq!(
            fs::read(&file).unwrap(),
            original,
            "{op} undo restores the header before author/tracking changes"
        );
    }
}

fn read_file(path: &Path) -> String {
    fs::read_to_string(path).unwrap()
}

fn cell(text: &str) -> String {
    format!(
        "<cell alignment=\"left\" valignment=\"top\" usebox=\"none\">\n\
         \\begin_inset Text\n\
         \n\
         \\begin_layout Plain Layout\n\
         {text}\n\
         \\end_layout\n\
         \n\
         \\end_inset\n\
         </cell>\n"
    )
}

fn one_cell_tabular(text: &str) -> String {
    format!(
        "<lyxtabular version=\"3\" rows=\"1\" columns=\"1\">\n\
         <features tabularvalignment=\"middle\">\n\
         <column alignment=\"left\" valignment=\"top\">\n\
         <row>\n\
         {}\
         </row>\n\
         </lyxtabular>\n",
        cell(text)
    )
}

fn single_cell(text: &str) -> String {
    wrap_tabular(&one_cell_tabular(text))
}

fn two_tables_one_para() -> String {
    format!(
        "\\begin_layout Standard\n\
         \\begin_inset Tabular\n\
         {}\
         \\end_inset\n\
         \\begin_inset Tabular\n\
         {}\
         \\end_inset\n\
         \n\
         \\end_layout\n",
        one_cell_tabular("A"),
        one_cell_tabular("B")
    )
}

fn note_table() -> String {
    format!(
        "\\begin_layout Standard\n\
         \\begin_inset Note Note\n\
         status collapsed\n\
         \n\
         \\begin_layout Plain Layout\n\
         \\begin_inset Tabular\n\
         <lyxtabular version=\"3\" rows=\"1\" columns=\"2\">\n\
         <features tabularvalignment=\"middle\">\n\
         <column alignment=\"left\" valignment=\"top\">\n\
         <column alignment=\"left\" valignment=\"top\">\n\
         <row>\n\
         {}\
         {}\
         </row>\n\
         </lyxtabular>\n\
         \\end_inset\n\
         \n\
         \\end_layout\n\
         \n\
         \\end_inset\n\
         \n\
         \\end_layout\n",
        cell("x"),
        cell("y")
    )
}

fn longtable_with_caption() -> String {
    format!(
        "\\begin_layout Standard\n\
         \\begin_inset Tabular\n\
         <lyxtabular version=\"3\" rows=\"2\" columns=\"1\">\n\
         <features islongtable=\"true\" tabularvalignment=\"middle\">\n\
         <column alignment=\"left\" valignment=\"top\">\n\
         <row>\n\
         <cell alignment=\"left\" valignment=\"top\" usebox=\"none\">\n\
         \\begin_inset Text\n\
         \n\
         \\begin_layout Plain Layout\n\
         \\begin_inset Caption Standard\n\
         \n\
         \\begin_layout Plain Layout\n\
         Data\n\
         \\begin_inset CommandInset label\n\
         LatexCommand label\n\
         name \"tab:data\"\n\
         \n\
         \\end_inset\n\
         \n\
         \\end_layout\n\
         \n\
         \\end_inset\n\
         \n\
         \\end_layout\n\
         \n\
         \\end_inset\n\
         </cell>\n\
         </row>\n\
         <row>\n\
         {}\
         </row>\n\
         </lyxtabular>\n\
         \\end_inset\n\
         \n\
         \\end_layout\n",
        cell("1")
    )
}

fn merge_header_table() -> String {
    format!(
        "\\begin_layout Standard\n\
         \\begin_inset Tabular\n\
         <lyxtabular version=\"3\" rows=\"2\" columns=\"2\">\n\
         <features tabularvalignment=\"middle\">\n\
         <column alignment=\"left\" valignment=\"top\">\n\
         <column alignment=\"left\" valignment=\"top\">\n\
         <row>\n\
         <cell multicolumn=\"1\" alignment=\"left\" valignment=\"top\" usebox=\"none\">\n\
         \\begin_inset Text\n\
         \n\
         \\begin_layout Plain Layout\n\
         Head\n\
         \\end_layout\n\
         \n\
         \\end_inset\n\
         </cell>\n\
         <cell multicolumn=\"2\" alignment=\"left\" valignment=\"top\" usebox=\"none\">\n\
         \\begin_inset Text\n\
         \n\
         \\begin_layout Plain Layout\n\
         \n\
         \\end_layout\n\
         \n\
         \\end_inset\n\
         </cell>\n\
         </row>\n\
         <row>\n\
         {}\
         {}\
         </row>\n\
         </lyxtabular>\n\
         \\end_inset\n\
         \n\
         \\end_layout\n",
        cell("a"),
        cell("b")
    )
}

fn formula_table() -> String {
    format!(
        "\\begin_layout Standard\n\
         \\begin_inset Tabular\n\
         <lyxtabular version=\"3\" rows=\"1\" columns=\"2\">\n\
         <features tabularvalignment=\"middle\">\n\
         <column alignment=\"left\" valignment=\"top\">\n\
         <column alignment=\"left\" valignment=\"top\">\n\
         <row>\n\
         {}\
         <cell alignment=\"left\" valignment=\"top\" usebox=\"none\">\n\
         \\begin_inset Text\n\
         \n\
         \\begin_layout Plain Layout\n\
         \\begin_inset Formula $x$\n\
         \n\
         \\end_inset\n\
         \n\
         \\end_layout\n\
         \n\
         \\end_inset\n\
         </cell>\n\
         </row>\n\
         </lyxtabular>\n\
         \\end_inset\n\
         \n\
         \\end_layout\n",
        cell("n")
    )
}

fn wrap_tabular(inner: &str) -> String {
    format!(
        "\\begin_layout Standard\n\
         \\begin_inset Tabular\n\
         {inner}\
         \\end_inset\n\
         \n\
         \\end_layout\n"
    )
}

fn figure_hosted_table() -> String {
    format!(
        "\\begin_layout Standard\n\
         \\begin_inset Float figure\n\
         placement document\n\
         alignment document\n\
         wide false\n\
         sideways false\n\
         status open\n\
         \n\
         \\begin_layout Plain Layout\n\
         \\begin_inset Tabular\n\
         {}\
         \\end_inset\n\
         \n\
         \\end_layout\n\
         \n\
         \\end_inset\n\
         \n\
         \\end_layout\n",
        one_cell_tabular("in-figure")
    )
}

fn ab_cd_table() -> String {
    wrap_tabular(&format!(
        "<lyxtabular version=\"3\" rows=\"2\" columns=\"2\">\n\
         <features tabularvalignment=\"middle\">\n\
         <column alignment=\"left\" valignment=\"top\">\n\
         <column alignment=\"left\" valignment=\"top\">\n\
         <row>\n\
         {}\
         {}\
         </row>\n\
         <row>\n\
         {}\
         {}\
         </row>\n\
         </lyxtabular>\n",
        cell("A"),
        cell("B"),
        cell("C"),
        cell("D"),
    ))
}

fn plain_layout_bodies(text: &str) -> Vec<String> {
    text.split("\\begin_layout Plain Layout\n")
        .skip(1)
        .filter_map(|chunk| chunk.split("\\end_layout").next().map(str::to_string))
        .collect()
}

fn cell_is_insert_only(text: &str, prose: &str) -> bool {
    plain_layout_bodies(text).iter().any(|body| {
        body.contains("\\change_inserted")
            && body.contains(prose)
            && !body.contains("\\change_deleted")
    })
}

fn has_unmarked_empty_cell(text: &str) -> bool {
    plain_layout_bodies(text)
        .iter()
        .any(|body| body.trim().is_empty())
}

fn multirow_table() -> String {
    wrap_tabular(
        "<lyxtabular version=\"3\" rows=\"2\" columns=\"1\">\n\
         <features tabularvalignment=\"middle\">\n\
         <column alignment=\"left\" valignment=\"top\">\n\
         <row>\n\
         <cell multirow=\"3\" alignment=\"left\" valignment=\"top\" usebox=\"none\">\n\
         \\begin_inset Text\n\
         \n\
         \\begin_layout Plain Layout\n\
         Head\n\
         \\end_layout\n\
         \n\
         \\end_inset\n\
         </cell>\n\
         </row>\n\
         <row>\n\
         <cell multirow=\"4\" alignment=\"left\" valignment=\"top\" usebox=\"none\">\n\
         \\begin_inset Text\n\
         \n\
         \\begin_layout Plain Layout\n\
         \n\
         \\end_layout\n\
         \n\
         \\end_inset\n\
         </cell>\n\
         </row>\n\
         </lyxtabular>\n",
    )
}

fn booktabs_table() -> String {
    wrap_tabular(
        "<lyxtabular version=\"3\" rows=\"2\" columns=\"2\">\n\
         <features booktabs=\"true\" tabularvalignment=\"middle\">\n\
         <column alignment=\"left\" valignment=\"top\">\n\
         <column alignment=\"left\" valignment=\"top\">\n\
         <row>\n\
         <cell alignment=\"left\" valignment=\"top\" topline=\"true\" usebox=\"none\">\n\
         \\begin_inset Text\n\
         \n\
         \\begin_layout Plain Layout\n\
         A\n\
         \\end_layout\n\
         \n\
         \\end_inset\n\
         </cell>\n\
         <cell alignment=\"left\" valignment=\"top\" topline=\"true\" usebox=\"none\">\n\
         \\begin_inset Text\n\
         \n\
         \\begin_layout Plain Layout\n\
         B\n\
         \\end_layout\n\
         \n\
         \\end_inset\n\
         </cell>\n\
         </row>\n\
         <row>\n\
         <cell alignment=\"left\" valignment=\"top\" bottomline=\"true\" usebox=\"none\">\n\
         \\begin_inset Text\n\
         \n\
         \\begin_layout Plain Layout\n\
         C\n\
         \\end_layout\n\
         \n\
         \\end_inset\n\
         </cell>\n\
         <cell alignment=\"left\" valignment=\"top\" bottomline=\"true\" usebox=\"none\">\n\
         \\begin_inset Text\n\
         \n\
         \\begin_layout Plain Layout\n\
         D\n\
         \\end_layout\n\
         \n\
         \\end_inset\n\
         </cell>\n\
         </row>\n\
         </lyxtabular>\n",
    )
}

fn longtable_standard_and_unnumbered() -> String {
    wrap_tabular(
        "<lyxtabular version=\"3\" rows=\"2\" columns=\"1\">\n\
         <features islongtable=\"true\" tabularvalignment=\"middle\">\n\
         <column alignment=\"left\" valignment=\"top\">\n\
         <row>\n\
         <cell alignment=\"left\" valignment=\"top\" usebox=\"none\">\n\
         \\begin_inset Text\n\
         \n\
         \\begin_layout Plain Layout\n\
         \\begin_inset Caption Unnumbered\n\
         \n\
         \\begin_layout Plain Layout\n\
         continued\n\
         \\end_layout\n\
         \n\
         \\end_inset\n\
         \n\
         \\end_layout\n\
         \n\
         \\end_inset\n\
         </cell>\n\
         </row>\n\
         <row>\n\
         <cell alignment=\"left\" valignment=\"top\" usebox=\"none\">\n\
         \\begin_inset Text\n\
         \n\
         \\begin_layout Plain Layout\n\
         \\begin_inset Caption Standard\n\
         \n\
         \\begin_layout Plain Layout\n\
         Data\n\
         \\end_layout\n\
         \n\
         \\end_inset\n\
         \n\
         \\end_layout\n\
         \n\
         \\end_inset\n\
         </cell>\n\
         </row>\n\
         </lyxtabular>\n",
    )
}

fn one_row_inserted_table() -> String {
    wrap_tabular(&format!(
        "<lyxtabular version=\"3\" rows=\"1\" columns=\"2\">\n\
         <features tabularvalignment=\"middle\">\n\
         <column alignment=\"left\" valignment=\"top\">\n\
         <column alignment=\"left\" valignment=\"top\">\n\
         <row change=\"inserted 1 1\">\n\
         {}\
         {}\
         </row>\n\
         </lyxtabular>\n",
        cell("A"),
        cell("B"),
    ))
}

fn other_author_inserted_row() -> String {
    wrap_tabular(
        "<lyxtabular version=\"3\" rows=\"2\" columns=\"1\">\n\
         <features tabularvalignment=\"middle\">\n\
         <column alignment=\"left\" valignment=\"top\">\n\
         <row change=\"inserted 2 1\">\n\
         <cell alignment=\"left\" valignment=\"top\" usebox=\"none\">\n\
         \\begin_inset Text\n\
         \n\
         \\begin_layout Plain Layout\n\
         A\n\
         \\end_layout\n\
         \n\
         \\end_inset\n\
         </cell>\n\
         </row>\n\
         <row>\n\
         <cell alignment=\"left\" valignment=\"top\" usebox=\"none\">\n\
         \\begin_inset Text\n\
         \n\
         \\begin_layout Plain Layout\n\
         B\n\
         \\end_layout\n\
         \n\
         \\end_inset\n\
         </cell>\n\
         </row>\n\
         </lyxtabular>\n",
    )
}

#[test]
fn insert_table_two_row_is_float_shell() {
    let env = MutationSession::new();
    let file = env.write_lyx("t.lyx", PARA, HEADER);
    let result = env.run(&[
        "insert",
        path_arg(&file),
        "layout[Standard]:last",
        "after",
        "--table",
        r#"[["Year","GDP"],["2020","1.2"],["2021","1.4"]]"#,
    ]);
    assert_eq!(result["matched_nodes"], json!(1), "{result}");
    let text = read_file(&file);
    assert!(text.contains("\\begin_inset Float table"), "{text}");
    assert!(text.contains("\\begin_inset Caption Standard"), "{text}");
    assert!(text.contains("\\begin_inset Tabular"), "{text}");
    assert!(text.contains("Year"), "{text}");
    assert!(text.contains("1.4"), "{text}");
    assert!(!text.contains("topline"), "{text}");
}

#[test]
fn insert_table_empty_grid_is_two_by_three() {
    let env = MutationSession::new();
    let file = env.write_lyx("t.lyx", PARA, HEADER);
    env.run(&[
        "insert",
        path_arg(&file),
        "layout[Standard]:last",
        "after",
        "--table",
        r#"[["","",""],["","",""]]"#,
    ]);
    let cat = env.run(&["table", path_arg(&file)]);
    assert_eq!(cat["data"], json!([["", "", ""], ["", "", ""]]));
}

#[test]
fn insert_table_empty_string_is_missing_content() {
    let env = MutationSession::new();
    let file = env.write_lyx("t.lyx", PARA, HEADER);
    let result = env.run(&[
        "insert",
        path_arg(&file),
        "layout[Standard]:last",
        "after",
        "--table",
        "",
    ]);
    assert_eq!(code(&result), "MISSING_CONTENT");
}

#[test]
fn insert_table_path_like_string_is_text() {
    let env = MutationSession::new();
    let file = env.write_lyx("t.lyx", PARA, HEADER);
    env.run(&[
        "insert",
        path_arg(&file),
        "layout[Standard]:last",
        "after",
        "--table",
        r#"[["a/b.csv","x"]]"#,
    ]);
    let cat = env.run(&["table", path_arg(&file)]);
    assert_eq!(cat["data"], json!([["a/b.csv", "x"]]));
}

#[test]
fn insert_table_quoted_comma_round_trips() {
    let env = MutationSession::new();
    let file = env.write_lyx("t.lyx", PARA, HEADER);
    env.run(&[
        "insert",
        path_arg(&file),
        "layout[Standard]:last",
        "after",
        "--table",
        r#"[["a,b","c"],["1","2"]]"#,
    ]);
    let cat = env.run(&["table", path_arg(&file)]);
    assert_eq!(cat["data"], json!([["a,b", "c"], ["1", "2"]]));
}

#[test]
fn insert_table_tab_is_not_two_columns() {
    let env = MutationSession::new();
    let file = env.write_lyx("t.lyx", PARA, HEADER);
    env.run(&[
        "insert",
        path_arg(&file),
        "layout[Standard]:last",
        "after",
        "--table",
        r#"[["a\tb","c"]]"#,
    ]);
    let cat = env.run(&["table", path_arg(&file)]);
    assert_eq!(cat["data"], json!([["a\tb", "c"]]));
}

#[test]
fn insert_table_conflicts_with_cite() {
    let env = MutationSession::new();
    let file = env.write_lyx("t.lyx", PARA, HEADER);
    let result = env.run(&[
        "insert",
        path_arg(&file),
        "layout[Standard]:last",
        "after",
        "--table",
        r#"[["a","b"]]"#,
        "--cite",
        "x",
    ]);
    assert_eq!(code(&result), "FLAG_CONFLICT");
}

#[test]
fn insert_table_append_is_invalid_position() {
    let env = MutationSession::new();
    let file = env.write_lyx("t.lyx", PARA, HEADER);
    let result = env.run(&[
        "insert",
        path_arg(&file),
        "layout[Standard]:last",
        "append",
        "--table",
        r#"[["a","b"]]"#,
    ]);
    assert_eq!(code(&result), "INVALID_POSITION");
}

#[test]
fn insert_table_inside_note_is_invalid_context() {
    let env = MutationSession::new();
    let file = env.write_lyx("t.lyx", &note_table(), HEADER);
    let result = env.run(&[
        "insert",
        path_arg(&file),
        "inset[Note Note] layout[Plain Layout]",
        "after",
        "--table",
        r#"[["a","b"]]"#,
    ]);
    assert_eq!(code(&result), "INVALID_CONTEXT");
}

#[test]
fn insert_table_tracking_wraps_new_layout() {
    let env = MutationSession::tracked("Alice");
    let file = env.write_lyx("t.lyx", PARA, &format!("{HEADER}{AUTHOR_ALICE}"));
    env.run(&[
        "insert",
        path_arg(&file),
        "layout[Standard]:last",
        "after",
        "--table",
        r#"[["a","b"]]"#,
    ]);
    let text = read_file(&file);
    assert!(text.contains("\\change_inserted"), "{text}");
}

fn numbered_float(grid: &str, caption: &str) -> String {
    format!(
        r"\begin_layout Standard
\begin_inset Float table
status open
\begin_layout Plain Layout
\begin_inset Caption Standard
\begin_layout Plain Layout
{caption}
\end_layout
\end_inset
\end_layout
{grid}
\end_inset
\end_layout
"
    )
}

#[test]
fn grid_pickers_share_outline_identity() {
    let env = MutationSession::new();
    let body = format!(
        "{}{}",
        ab_cd_table(),
        numbered_float(&ab_cd_table(), "Estimates")
    );
    let file = env.write_lyx("t.lyx", &body, HEADER);
    let outline = env.run(&["outline", path_arg(&file), "table"]);
    assert_eq!(outline["items"][1]["nth"], 2);
    let grid_at = outline["items"][1]["children"][0]["grid_at"]
        .as_str()
        .unwrap();
    let expected = env.run(&["table", path_arg(&file), grid_at]);
    assert_eq!(expected["kind"], "grid");
    assert_eq!(expected["nth"], 3);
    assert_eq!(expected["number"], "1");
    assert_eq!(expected["data"], json!([["A", "B"], ["C", "D"]]));
    for picker in [["--nth", "2"], ["--nth", "3"], ["--number", "1"]] {
        assert_eq!(
            env.run(&["table", path_arg(&file), picker[0], picker[1]]),
            expected
        );
    }
    assert_eq!(
        code(&env.run(&["table", path_arg(&file)])),
        "INVALID_CONTEXT"
    );
    assert_eq!(
        code(&env.run(&["table", path_arg(&file), "2"])),
        "INVALID_FLAG"
    );
    assert_eq!(
        code(&env.run(&["table", path_arg(&file), "--nth", "999"])),
        "NO_MATCH"
    );
}

#[test]
fn grid_at_addresses_the_tabular_inset() {
    let env = MutationSession::new();
    let file = env.write_lyx("t.lyx", &ab_cd_table(), HEADER);
    let grid = env.run(&["table", path_arg(&file)]);
    let at = grid["grid_at"].as_str().unwrap();
    assert_eq!(env.run(&["table", path_arg(&file), at]), grid);
    let doc = parse(&read_file(&file), false).unwrap();
    assert_eq!(query(&doc, at).unwrap().len(), 1);
}

#[test]
fn hidden_grids_keep_outline_positions_and_open_in_scope() {
    let env = MutationSession::new();
    let body = format!("{}{}", note_table(), ab_cd_table());
    let file = env.write_lyx("t.lyx", &body, HEADER);
    let visible = env.run(&["table", path_arg(&file)]);
    assert_eq!(visible["nth"], 2);
    assert_eq!(
        code(&env.run(&["table", path_arg(&file), "--nth", "1"])),
        "NO_MATCH"
    );
    let hidden = env.run(&[
        "table",
        path_arg(&file),
        "--scope",
        "inset[Note Note]",
        "--nth",
        "1",
    ]);
    assert_eq!(hidden["nth"], 1);
    let at = hidden["grid_at"].as_str().unwrap();
    assert_eq!(env.run(&["table", path_arg(&file), at]), hidden);
}

#[test]
fn two_grids_in_one_float_require_a_grid_picker() {
    let env = MutationSession::new();
    let body = numbered_float(&two_tables_one_para(), "Panel results");
    let file = env.write_lyx("t.lyx", &body, HEADER);
    let err = env.run(&["table", path_arg(&file), "--number", "1"]);
    assert_eq!(code(&err), "INVALID_CONTEXT", "{err}");
    let choices = err["candidates"].as_array().unwrap();
    assert_eq!(choices.len(), 2);
    assert_eq!(choices[0]["nth"], 2);
    assert_eq!(choices[1]["nth"], 3);
    assert_ne!(choices[0]["grid_at"], choices[1]["grid_at"]);
}

#[test]
fn selector_resolves_from_float_cell_and_caption() {
    let env = MutationSession::new();
    let file = env.write_lyx("t.lyx", PARA, HEADER);
    env.run(&[
        "insert",
        path_arg(&file),
        "layout[Standard]:last",
        "after",
        "--table",
        r#"[["Year","GDP"],["2020","1.2"]]"#,
    ]);
    env.run(&[
        "set",
        path_arg(&file),
        "inset[Float table]:last inset[Caption Standard] layout[Plain Layout]",
        "Results",
    ]);
    let from_cap = env.run(&[
        "table",
        path_arg(&file),
        "inset[Caption Standard]:contains(Results)",
    ]);
    assert_eq!(from_cap["nth"], 2);
    let from_float = env.run(&["table", path_arg(&file), "inset[Float table]:last"]);
    assert_eq!(from_float["nth"], 2);
    let from_cell = env.run(&[
        "table",
        path_arg(&file),
        "inset[Tabular]:last inset[Text]:nth-match(1)",
    ]);
    assert_eq!(from_cell["nth"], 2);
}

#[test]
fn set_without_picker_errors_when_two_tables() {
    let env = MutationSession::new();
    let file = env.write_lyx("t.lyx", PARA, HEADER);
    env.run(&[
        "insert",
        path_arg(&file),
        "layout[Standard]:last",
        "after",
        "--table",
        r#"[["A","B"]]"#,
    ]);
    env.run(&[
        "insert",
        path_arg(&file),
        "layout[Standard]:last",
        "after",
        "--table",
        r#"[["C","D"]]"#,
    ]);
    let result = env.run(&["table", path_arg(&file), "set", "--data", r#"[["A","B"]]"#]);
    assert_eq!(code(&result), "INVALID_CONTEXT");
}

#[test]
fn set_round_trip_and_dimension_mismatch() {
    let env = MutationSession::new();
    let file = env.write_lyx("t.lyx", PARA, HEADER);
    env.run(&[
        "insert",
        path_arg(&file),
        "layout[Standard]:last",
        "after",
        "--table",
        r#"[["Year","GDP"],["2020","1.2"]]"#,
    ]);
    let cat = env.run(&["table", path_arg(&file)]);
    let data = cat["data"].to_string();
    let ok = env.run(&[
        "table",
        path_arg(&file),
        "--nth",
        "1",
        "set",
        "--data",
        &data,
    ]);
    assert_eq!(ok["op"], json!("set"));
    let bad = env.run(&[
        "table",
        path_arg(&file),
        "--nth",
        "1",
        "set",
        "--data",
        r#"[["only"]]"#,
    ]);
    assert_eq!(code(&bad), "INVALID_DATA");
    assert_eq!(bad["rows"], json!(2));
    assert_eq!(bad["columns"], json!(2));
}

#[test]
fn set_preserves_formula_and_skips_unchanged() {
    let env = MutationSession::tracked("Alice");
    let file = env.write_lyx("t.lyx", &formula_table(), HEADER);
    let expected = json!([["n", [{"formula": "$x$"}]]]);
    let grid = env.run(&["table", path_arg(&file)]);
    assert_eq!(grid["data"], expected);
    let original = fs::read(&file).unwrap();
    let result = env.run(&[
        "table",
        path_arg(&file),
        "set",
        "--data",
        &expected.to_string(),
    ]);
    assert_eq!(result["op"], "set");
    assert_eq!(fs::read(&file).unwrap(), original);
    let result = env.run(&["table", path_arg(&file), "set", "--data", r#"{"1,1":"m"}"#]);
    assert_eq!(result["op"], "set");
    assert_eq!(
        env.run(&["table", path_arg(&file)])["data"],
        json!([["m", [{"formula": "$x$"}]]])
    );
}

#[test]
fn longtable_reports_caption_not_unnumbered() {
    let env = MutationSession::new();
    let file = env.write_lyx("t.lyx", &longtable_with_caption(), HEADER);
    let cat = env.run(&["table", path_arg(&file)]);
    assert_eq!(cat["kind"], json!("longtable"));
    assert_eq!(cat["caption"], json!("Data"));
    assert_eq!(cat["label"], json!("tab:data"));
}

#[test]
fn figure_hosted_grid_is_inline() {
    let env = MutationSession::new();
    let file = env.write_lyx("t.lyx", &figure_hosted_table(), HEADER);
    let cat = env.run(&["table", path_arg(&file)]);
    assert_eq!(cat["kind"], json!("inline"));
    assert_eq!(cat["data"], json!([["in-figure"]]));
}

#[test]
fn add_row_and_delete_row() {
    let env = MutationSession::new();
    let file = env.write_lyx("t.lyx", PARA, HEADER);
    env.run(&[
        "insert",
        path_arg(&file),
        "layout[Standard]:last",
        "after",
        "--table",
        r#"[["A","B"],["C","D"]]"#,
    ]);
    let added = env.run(&[
        "table",
        path_arg(&file),
        "--nth",
        "1",
        "add-row",
        "--data",
        r#"["E","F"]"#,
    ]);
    assert_eq!(added["op"], json!("add-row"));
    assert_eq!(added["index"], json!(3));
    let cat = env.run(&["table", path_arg(&file), "--nth", "1"]);
    assert_eq!(cat["data"], json!([["A", "B"], ["C", "D"], ["E", "F"]]));
    let text = read_file(&file);
    assert!(
        !text.contains("change=\"inserted"),
        "untracked add-row must not mark the line: {text}"
    );
    assert!(
        !text.contains("\\change_inserted"),
        "untracked --data must not mark cells: {text}"
    );
    env.run(&[
        "table",
        path_arg(&file),
        "--nth",
        "1",
        "delete-row",
        "--index",
        "2",
    ]);
    let cat = env.run(&["table", path_arg(&file), "--nth", "1"]);
    assert_eq!(cat["data"], json!([["A", "B"], ["E", "F"]]));
}

#[test]
fn add_row_index_1_prepends() {
    let env = MutationSession::new();
    let file = env.write_lyx("t.lyx", PARA, HEADER);
    env.run(&[
        "insert",
        path_arg(&file),
        "layout[Standard]:last",
        "after",
        "--table",
        r#"[["A","B"],["C","D"]]"#,
    ]);
    env.run(&[
        "table",
        path_arg(&file),
        "--nth",
        "1",
        "add-row",
        "--index",
        "1",
        "--data",
        r#"["E","F"]"#,
    ]);
    let cat = env.run(&["table", path_arg(&file), "--nth", "1"]);
    assert_eq!(cat["data"], json!([["E", "F"], ["A", "B"], ["C", "D"]]));
}

#[test]
fn add_column_index_1_prepends() {
    let env = MutationSession::new();
    let file = env.write_lyx("t.lyx", PARA, HEADER);
    env.run(&[
        "insert",
        path_arg(&file),
        "layout[Standard]:last",
        "after",
        "--table",
        r#"[["A","B"],["C","D"]]"#,
    ]);
    env.run(&[
        "table",
        path_arg(&file),
        "--nth",
        "1",
        "add-column",
        "--index",
        "1",
        "--data",
        r#"["x","y"]"#,
    ]);
    let cat = env.run(&["table", path_arg(&file), "--nth", "1"]);
    assert_eq!(cat["data"], json!([["x", "A", "B"], ["y", "C", "D"]]));
}

#[test]
fn add_row_tracked_and_hard_delete_own() {
    let env = MutationSession::tracked("Alice");
    let file = env.write_lyx("t.lyx", PARA, &format!("{HEADER}{AUTHOR_ALICE}"));
    env.run(&[
        "insert",
        path_arg(&file),
        "layout[Standard]:last",
        "after",
        "--table",
        r#"[["A","B"],["C","D"]]"#,
    ]);
    env.run(&["table", path_arg(&file), "--nth", "1", "add-row"]);
    let text = read_file(&file);
    assert!(text.contains("change=\"inserted"), "{text}");
    env.run(&[
        "table",
        path_arg(&file),
        "--nth",
        "1",
        "delete-row",
        "--index",
        "3",
    ]);
    let text = read_file(&file);
    assert!(!text.contains("change=\"deleted"), "{text}");
}

#[test]
fn add_row_tracked_without_data_has_no_cell_insert() {
    let env = MutationSession::tracked("Alice");
    let file = env.write_lyx("t.lyx", &ab_cd_table(), &format!("{HEADER}{AUTHOR_ALICE}"));
    env.run(&["table", path_arg(&file), "--nth", "1", "add-row"]);
    let text = read_file(&file);
    assert!(text.contains("change=\"inserted"), "{text}");
    assert!(
        !text.contains("\\change_inserted"),
        "blank add-row must not mark cell text: {text}"
    );
}

#[test]
fn add_row_data_tracked_marks_cells_insert_only() {
    let env = MutationSession::tracked("Alice");
    let file = env.write_lyx("t.lyx", &ab_cd_table(), &format!("{HEADER}{AUTHOR_ALICE}"));
    env.run(&[
        "table",
        path_arg(&file),
        "--nth",
        "1",
        "add-row",
        "--data",
        r#"["E","F"]"#,
    ]);
    let text = read_file(&file);
    assert!(text.contains("change=\"inserted"), "{text}");
    assert!(cell_is_insert_only(&text, "E"), "{text}");
    assert!(cell_is_insert_only(&text, "F"), "{text}");
    assert!(!text.contains("\\change_deleted"), "{text}");
    let cat = env.run(&["table", path_arg(&file), "--nth", "1"]);
    assert_eq!(cat["data"], json!([["A", "B"], ["C", "D"], ["E", "F"]]));
}

#[test]
fn read_tracked_delete_row_lists_row_changes_only() {
    let env = MutationSession::tracked("Alice");
    let file = env.write_lyx("t.lyx", &ab_cd_table(), &format!("{HEADER}{AUTHOR_ALICE}"));
    env.run(&[
        "table",
        path_arg(&file),
        "--nth",
        "1",
        "delete-row",
        "--index",
        "2",
    ]);
    let cat = env.run(&["table", path_arg(&file), "--nth", "1"]);
    assert_eq!(cat["data"], json!([["A", "B"], ["C", "D"]]));
    assert_eq!(
        cat["row_changes"],
        json!([{"index": 2, "region": "deleted"}])
    );
    assert!(cat.get("cell_changes").is_none());
    assert!(cat.get("column_changes").is_none());
}

#[test]
fn read_tracked_add_row_blank_lists_row_changes_only() {
    let env = MutationSession::tracked("Alice");
    let file = env.write_lyx("t.lyx", &ab_cd_table(), &format!("{HEADER}{AUTHOR_ALICE}"));
    env.run(&["table", path_arg(&file), "--nth", "1", "add-row"]);
    let cat = env.run(&["table", path_arg(&file), "--nth", "1"]);
    assert_eq!(
        cat["row_changes"],
        json!([{"index": 3, "region": "inserted"}])
    );
    assert!(cat.get("cell_changes").is_none());
}

#[test]
fn read_tracked_add_row_data_lists_row_and_cell_inserts() {
    let env = MutationSession::tracked("Alice");
    let file = env.write_lyx("t.lyx", &ab_cd_table(), &format!("{HEADER}{AUTHOR_ALICE}"));
    env.run(&[
        "table",
        path_arg(&file),
        "--nth",
        "1",
        "add-row",
        "--data",
        r#"["E","F"]"#,
    ]);
    let cat = env.run(&["table", path_arg(&file), "--nth", "1"]);
    assert_eq!(cat["data"], json!([["A", "B"], ["C", "D"], ["E", "F"]]));
    assert_eq!(
        cat["row_changes"],
        json!([{"index": 3, "region": "inserted"}])
    );
    assert_eq!(
        cat["cell_changes"],
        json!([
            {"r": 3, "c": 1, "inserted": "E"},
            {"r": 3, "c": 2, "inserted": "F"}
        ])
    );
}

#[test]
fn read_tracked_cell_set_lists_deleted_and_inserted() {
    let env = MutationSession::tracked("Alice");
    let file = env.write_lyx("t.lyx", &ab_cd_table(), &format!("{HEADER}{AUTHOR_ALICE}"));
    env.run(&[
        "table",
        path_arg(&file),
        "--nth",
        "1",
        "set",
        "--data",
        r#"[["A","Bee"],["C","D"]]"#,
    ]);
    let cat = env.run(&["table", path_arg(&file), "--nth", "1"]);
    assert_eq!(cat["data"], json!([["A", "Bee"], ["C", "D"]]));
    assert!(cat.get("row_changes").is_none());
    assert_eq!(
        cat["cell_changes"],
        json!([{"r": 1, "c": 2, "inserted": "ee"}])
    );
}

#[test]
fn read_tracked_add_column_lists_column_changes() {
    let env = MutationSession::tracked("Alice");
    let file = env.write_lyx("t.lyx", &ab_cd_table(), &format!("{HEADER}{AUTHOR_ALICE}"));
    env.run(&[
        "table",
        path_arg(&file),
        "--nth",
        "1",
        "add-column",
        "--data",
        r#"["x","y"]"#,
    ]);
    let cat = env.run(&["table", path_arg(&file), "--nth", "1"]);
    assert_eq!(
        cat["column_changes"],
        json!([{"index": 3, "region": "inserted"}])
    );
    assert_eq!(
        cat["cell_changes"],
        json!([
            {"r": 1, "c": 3, "inserted": "x"},
            {"r": 2, "c": 3, "inserted": "y"}
        ])
    );
}

#[test]
fn formula_cells_read_without_the_legacy_nested_warning() {
    let env = MutationSession::new();
    let file = env.write_lyx("t.lyx", &formula_table(), HEADER);
    let grid = env.run(&["table", path_arg(&file)]);
    assert_eq!(grid["data"][0][1], json!([{"formula": "$x$"}]));
    assert!(json_warnings(&grid).is_empty(), "{grid}");
}

#[test]
fn legacy_csv_payload_fails_without_a_write() {
    let env = MutationSession::new();
    let file = env.write_lyx("t.lyx", &ab_cd_table(), HEADER);
    let original = fs::read(&file).unwrap();
    let err = env.run(&["table", path_arg(&file), "set", "--data", "x,y\nw,z"]);
    assert_eq!(code(&err), "INVALID_DATA", "{err}");
    assert!(err["message"].as_str().unwrap().contains("[[\"Label\""));
    assert_eq!(fs::read(&file).unwrap(), original);
}

#[test]
fn add_row_data_empty_field_stays_unmarked() {
    let env = MutationSession::tracked("Alice");
    let file = env.write_lyx("t.lyx", &ab_cd_table(), &format!("{HEADER}{AUTHOR_ALICE}"));
    env.run(&[
        "table",
        path_arg(&file),
        "--nth",
        "1",
        "add-row",
        "--data",
        r#"["E",""]"#,
    ]);
    let text = read_file(&file);
    assert!(text.contains("change=\"inserted"), "{text}");
    assert!(cell_is_insert_only(&text, "E"), "{text}");
    assert!(
        has_unmarked_empty_cell(&text),
        "empty --data field must stay unmarked: {text}"
    );
}

#[test]
fn add_column_data_empty_field_stays_unmarked() {
    let env = MutationSession::tracked("Alice");
    let file = env.write_lyx("t.lyx", &ab_cd_table(), &format!("{HEADER}{AUTHOR_ALICE}"));
    env.run(&[
        "table",
        path_arg(&file),
        "--nth",
        "1",
        "add-column",
        "--data",
        r#"["x",""]"#,
    ]);
    let text = read_file(&file);
    assert!(text.contains("change=\"inserted"), "{text}");
    assert!(cell_is_insert_only(&text, "x"), "{text}");
    assert!(
        has_unmarked_empty_cell(&text),
        "empty --data field must stay unmarked: {text}"
    );
}

#[test]
fn add_column_data_tracked_marks_cells_insert_only() {
    let env = MutationSession::tracked("Alice");
    let file = env.write_lyx("t.lyx", &ab_cd_table(), &format!("{HEADER}{AUTHOR_ALICE}"));
    env.run(&[
        "table",
        path_arg(&file),
        "--nth",
        "1",
        "add-column",
        "--data",
        r#"["x","y"]"#,
    ]);
    let text = read_file(&file);
    assert!(text.contains("change=\"inserted"), "{text}");
    assert!(cell_is_insert_only(&text, "x"), "{text}");
    assert!(cell_is_insert_only(&text, "y"), "{text}");
    assert!(!text.contains("\\change_deleted"), "{text}");
    let cat = env.run(&["table", path_arg(&file), "--nth", "1"]);
    assert_eq!(cat["data"], json!([["A", "B", "x"], ["C", "D", "y"]]));
}

#[test]
fn add_row_data_replay_undo_keeps_row_change() {
    let env = MutationSession::tracked("Alice");
    let file = env.write_lyx("t.lyx", &ab_cd_table(), &format!("{HEADER}{AUTHOR_ALICE}"));
    env.run(&[
        "table",
        path_arg(&file),
        "--nth",
        "1",
        "add-row",
        "--data",
        r#"["E","F"]"#,
    ]);
    let undone = env.run(&[
        "undo",
        path_arg(&file),
        "inset[Tabular] layout[Plain Layout]",
    ]);
    assert_eq!(undone["method"], json!("replay"));
    let text = read_file(&file);
    assert!(
        text.contains("change=\"inserted"),
        "replay must leave the line mark: {text}"
    );
    assert!(
        !cell_is_insert_only(&text, "E"),
        "replay must drop --data marks: {text}"
    );
    let cat = env.run(&["table", path_arg(&file), "--nth", "1"]);
    assert_eq!(cat["data"], json!([["A", "B"], ["C", "D"], ["", ""]]));
}

#[test]
fn table_replay_drops_inserted_row_and_line_mark() {
    let env = MutationSession::tracked("Alice");
    let file = env.write_lyx("t.lyx", &ab_cd_table(), HEADER);
    env.run(&[
        "table",
        path_arg(&file),
        "--nth",
        "1",
        "add-row",
        "--data",
        r#"["E","F"]"#,
    ]);
    let undone = env.run(&["undo", path_arg(&file), "inset[Tabular]"]);
    assert_eq!(undone["method"], json!("replay"));
    assert!(undone["undone_changes"].as_u64().unwrap() >= 1, "{undone}");
    let warnings = json_warnings(&undone);
    assert!(
        !warnings
            .iter()
            .any(|w| w.contains("No tracked changes found")),
        "{warnings:?}"
    );
    let cat = env.run(&["table", path_arg(&file), "--nth", "1"]);
    assert_eq!(cat["data"], json!([["A", "B"], ["C", "D"]]));
    let text = read_file(&file);
    assert!(!text.contains("change=\"inserted"), "{text}");
    let labels: Vec<&str> = undone["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["label"].as_str())
        .collect();
    assert!(
        labels
            .iter()
            .any(|l| l.starts_with("row_inserted{") && l.contains("E,F")),
        "{labels:?}"
    );
}

#[test]
fn table_replay_via_grid_at() {
    let env = MutationSession::tracked("Alice");
    let file = env.write_lyx("t.lyx", &ab_cd_table(), &format!("{HEADER}{AUTHOR_ALICE}"));
    env.run(&[
        "table",
        path_arg(&file),
        "--nth",
        "1",
        "add-row",
        "--data",
        r#"["E","F"]"#,
    ]);
    let cat = env.run(&["table", path_arg(&file), "--nth", "1"]);
    let at = cat["grid_at"].as_str().unwrap().to_string();
    let undone = env.run(&["undo", path_arg(&file), &at]);
    assert_eq!(undone["method"], json!("replay"));
    let cat = env.run(&["table", path_arg(&file), "--nth", "1"]);
    assert_eq!(cat["data"], json!([["A", "B"], ["C", "D"]]));
}

#[test]
fn table_replay_drops_inserted_column() {
    let env = MutationSession::tracked("Alice");
    let file = env.write_lyx("t.lyx", &ab_cd_table(), &format!("{HEADER}{AUTHOR_ALICE}"));
    env.run(&[
        "table",
        path_arg(&file),
        "--nth",
        "1",
        "add-column",
        "--data",
        r#"["x","y"]"#,
    ]);
    let undone = env.run(&["undo", path_arg(&file), "inset[Tabular]"]);
    assert_eq!(undone["method"], json!("replay"));
    let cat = env.run(&["table", path_arg(&file), "--nth", "1"]);
    assert_eq!(cat["data"], json!([["A", "B"], ["C", "D"]]));
    let text = read_file(&file);
    assert!(!text.contains("change=\"inserted"), "{text}");
}

#[test]
fn table_replay_substring_picks_one_axis() {
    let env = MutationSession::tracked("Alice");
    let file = env.write_lyx("t.lyx", &ab_cd_table(), &format!("{HEADER}{AUTHOR_ALICE}"));
    env.run(&[
        "table",
        path_arg(&file),
        "--nth",
        "1",
        "add-row",
        "--data",
        r#"["E","F"]"#,
    ]);
    env.run(&[
        "table",
        path_arg(&file),
        "--nth",
        "1",
        "add-column",
        "--data",
        r#"["x","y","z"]"#,
    ]);
    let row_only = env.run(&["undo", path_arg(&file), "inset[Tabular]", "E"]);
    assert_eq!(row_only["method"], json!("replay"));
    assert!(
        row_only["undone_changes"].as_u64().unwrap() >= 1,
        "{row_only}"
    );
    let cat = env.run(&["table", path_arg(&file), "--nth", "1"]);
    assert_eq!(cat["data"], json!([["A", "B", "x"], ["C", "D", "y"]]));

    env.run(&[
        "table",
        path_arg(&file),
        "--nth",
        "1",
        "add-row",
        "--data",
        r#"["E","F","z"]"#,
    ]);
    let col_only = env.run(&["undo", path_arg(&file), "inset[Tabular]", "x"]);
    assert!(
        col_only["undone_changes"].as_u64().unwrap() >= 1,
        "{col_only}"
    );
    let cat = env.run(&["table", path_arg(&file), "--nth", "1"]);
    assert_eq!(cat["data"], json!([["A", "B"], ["C", "D"], ["E", "F"]]));
}

#[test]
fn table_replay_mixed_axis_substring_reverts_nothing() {
    let env = MutationSession::tracked("Alice");
    let file = env.write_lyx("t.lyx", &ab_cd_table(), &format!("{HEADER}{AUTHOR_ALICE}"));
    env.run(&[
        "table",
        path_arg(&file),
        "--nth",
        "1",
        "add-row",
        "--data",
        r#"["E","F"]"#,
    ]);
    env.run(&[
        "table",
        path_arg(&file),
        "--nth",
        "1",
        "add-column",
        "--data",
        r#"["x","y","z"]"#,
    ]);
    let before = read_file(&file);
    let undone = env.run(&["undo", path_arg(&file), "inset[Tabular]", "z"]);
    assert_eq!(undone["undone_changes"], json!(0));
    let warnings = json_warnings(&undone);
    assert!(
        warnings
            .iter()
            .any(|w| w.contains("both a marked row") && w.contains("marked column")),
        "{warnings:?}"
    );
    assert!(
        !warnings
            .iter()
            .any(|w| w.contains("No tracked change matching")),
        "{warnings:?}"
    );
    assert_eq!(read_file(&file), before);
}

#[test]
fn table_replay_two_inserted_rows_both_drop() {
    let env = MutationSession::tracked("Alice");
    let file = env.write_lyx("t.lyx", &ab_cd_table(), &format!("{HEADER}{AUTHOR_ALICE}"));
    env.run(&[
        "table",
        path_arg(&file),
        "--nth",
        "1",
        "add-row",
        "--data",
        r#"["E","1"]"#,
    ]);
    env.run(&[
        "table",
        path_arg(&file),
        "--nth",
        "1",
        "add-row",
        "--data",
        r#"["E","2"]"#,
    ]);
    let undone = env.run(&["undo", path_arg(&file), "inset[Tabular]", "E"]);
    assert_eq!(undone["undone_changes"], json!(2));
    let cat = env.run(&["table", path_arg(&file), "--nth", "1"]);
    assert_eq!(cat["data"], json!([["A", "B"], ["C", "D"]]));
}

#[test]
fn table_replay_skips_other_author_line() {
    let env = MutationSession::tracked("Alice");
    let file = env.write_lyx(
        "t.lyx",
        &other_author_inserted_row(),
        &format!("{HEADER}{AUTHOR_ALICE}"),
    );
    let undone = env.run(&["undo", path_arg(&file), "inset[Tabular]"]);
    assert_eq!(undone["undone_changes"], json!(0));
    let warnings = json_warnings(&undone);
    assert!(
        warnings.iter().any(|w| w.contains("none belong to author")),
        "{warnings:?}"
    );
    let text = read_file(&file);
    assert!(text.contains("change=\"inserted"), "{text}");
}

#[test]
fn table_replay_unmarks_deleted_row_keeps_cell_markers() {
    let env = MutationSession::tracked("Alice");
    let file = env.write_lyx("t.lyx", &ab_cd_table(), &format!("{HEADER}{AUTHOR_ALICE}"));
    env.run(&[
        "table",
        path_arg(&file),
        "--nth",
        "1",
        "set",
        "--data",
        r#"[["X","B"],["C","D"]]"#,
    ]);
    env.run(&[
        "table",
        path_arg(&file),
        "--nth",
        "1",
        "delete-row",
        "--index",
        "1",
    ]);
    let undone = env.run(&["undo", path_arg(&file), "inset[Tabular]"]);
    assert_eq!(undone["method"], json!("replay"));
    assert!(undone["undone_changes"].as_u64().unwrap() >= 1, "{undone}");
    let text = read_file(&file);
    assert!(!text.contains("change=\"deleted"), "{text}");
    assert!(
        text.contains("\\change_deleted") || text.contains("\\change_inserted"),
        "cell markers must survive restoring the line: {text}"
    );
    let cat = env.run(&["table", path_arg(&file), "--nth", "1"]);
    assert_eq!(cat["data"].as_array().unwrap().len(), 2);
}

#[test]
fn table_replay_last_line_warns_and_keeps_table() {
    let env = MutationSession::tracked("Alice");
    let file = env.write_lyx(
        "t.lyx",
        &one_row_inserted_table(),
        &format!("{HEADER}{AUTHOR_ALICE}"),
    );
    let undone = env.run(&["undo", path_arg(&file), "inset[Tabular]"]);
    assert_eq!(undone["undone_changes"], json!(0));
    let warnings = json_warnings(&undone);
    assert!(
        warnings.iter().any(|w| w.contains("last remaining")),
        "{warnings:?}"
    );
    assert!(
        !warnings
            .iter()
            .any(|w| w.contains("No tracked changes found")),
        "{warnings:?}"
    );
    let cat = env.run(&["table", path_arg(&file), "--nth", "1"]);
    assert_eq!(cat["data"], json!([["A", "B"]]));
    let text = read_file(&file);
    assert!(text.contains("change=\"inserted"), "{text}");
}

#[test]
fn table_selector_cell_only_nested_warning() {
    let env = MutationSession::tracked("Alice");
    let file = env.write_lyx("t.lyx", &ab_cd_table(), &format!("{HEADER}{AUTHOR_ALICE}"));
    env.run(&[
        "table",
        path_arg(&file),
        "--nth",
        "1",
        "set",
        "--data",
        r#"[["X","B"],["C","D"]]"#,
    ]);
    let before = read_file(&file);
    let undone = env.run(&["undo", path_arg(&file), "inset[Tabular]"]);
    assert_eq!(undone["undone_changes"], json!(0));
    let warnings = json_warnings(&undone);
    assert!(
        warnings.iter().any(|w| w.contains("nested inside")),
        "{warnings:?}"
    );
    assert_eq!(read_file(&file), before);
}

#[test]
fn host_paragraph_replay_does_not_drop_table_line() {
    let env = MutationSession::tracked("Alice");
    let file = env.write_lyx("t.lyx", &ab_cd_table(), &format!("{HEADER}{AUTHOR_ALICE}"));
    env.run(&[
        "table",
        path_arg(&file),
        "--nth",
        "1",
        "add-row",
        "--data",
        r#"["E","F"]"#,
    ]);
    let undone = env.run(&["undo", path_arg(&file), "layout[Standard]"]);
    assert_eq!(undone["undone_changes"], json!(0));
    let cat = env.run(&["table", path_arg(&file), "--nth", "1"]);
    assert_eq!(cat["data"], json!([["A", "B"], ["C", "D"], ["E", "F"]]));
    let text = read_file(&file);
    assert!(text.contains("change=\"inserted"), "{text}");
}

#[test]
fn snapshot_fallback_with_only_table_change_is_not_stale() {
    let env = MutationSession::tracked("Alice");
    let file = env.write_lyx(
        "t.lyx",
        &one_row_inserted_table(),
        &format!("{HEADER}{AUTHOR_ALICE}"),
    );
    let result = env.run(&["undo", path_arg(&file)]);
    assert_eq!(code(&result), "UNDO_SNAPSHOT_UNAVAILABLE");
    assert!(
        result["message"]
            .as_str()
            .unwrap_or("")
            .contains("inset[Tabular]"),
        "{result}"
    );
}

#[test]
fn delete_row_last_line_still_refused() {
    let env = MutationSession::new();
    let file = env.write_lyx("t.lyx", &ab_cd_table(), HEADER);
    env.run(&[
        "table",
        path_arg(&file),
        "--nth",
        "1",
        "delete-row",
        "--index",
        "2",
    ]);
    let last = env.run(&[
        "table",
        path_arg(&file),
        "--nth",
        "1",
        "delete-row",
        "--index",
        "1",
    ]);
    assert_eq!(code(&last), "INVALID_FLAG");
    let cat = env.run(&["table", path_arg(&file), "--nth", "1"]);
    assert_eq!(cat["data"], json!([["A", "B"]]));
}

#[test]
fn add_row_data_snapshot_undo_restores() {
    let env = MutationSession::tracked("Alice");
    let file = env.write_lyx("t.lyx", &ab_cd_table(), &format!("{HEADER}{AUTHOR_ALICE}"));
    env.run(&[
        "table",
        path_arg(&file),
        "--nth",
        "1",
        "add-row",
        "--data",
        r#"["E","F"]"#,
    ]);
    let undone = env.run(&["undo", path_arg(&file)]);
    assert_eq!(undone["method"], json!("snapshot"));
    let cat = env.run(&["table", path_arg(&file), "--nth", "1"]);
    assert_eq!(cat["data"], json!([["A", "B"], ["C", "D"]]));
    let text = read_file(&file);
    assert!(!text.contains("change=\"inserted"), "{text}");
    assert!(!text.contains("\\change_inserted"), "{text}");
}

#[test]
fn merge_part_empty_and_add_row_extends() {
    let env = MutationSession::new();
    let file = env.write_lyx("t.lyx", &merge_header_table(), HEADER);
    let cat = env.run(&["table", path_arg(&file)]);
    assert_eq!(cat["data"], json!([["Head", ""], ["a", "b"]]));
    let merges = &cat["merges"];
    assert_eq!(merges[0]["r"], json!(1));
    assert_eq!(merges[0]["c"], json!(1));
    assert_eq!(merges[0]["colspan"], json!(2));
    let bad = env.run(&[
        "table",
        path_arg(&file),
        "--nth",
        "1",
        "set",
        "--data",
        r#"[["Head","x"],["a","b"]]"#,
    ]);
    assert_eq!(code(&bad), "INVALID_DATA");
    env.run(&[
        "table",
        path_arg(&file),
        "--nth",
        "1",
        "add-row",
        "--index",
        "2",
    ]);
    let cat = env.run(&["table", path_arg(&file), "--nth", "1"]);
    assert_eq!(cat["data"], json!([["Head", ""], ["", ""], ["a", "b"]]));
    assert_eq!(cat["merges"][0]["r"], json!(1));
    let text = read_file(&file);
    assert_eq!(
        text.matches("multicolumn=\"1\"").count(),
        1,
        "new row must not copy the header colspan: {text}"
    );
}

#[test]
fn add_row_under_multirow_begin_marks_part() {
    let env = MutationSession::new();
    let file = env.write_lyx("t.lyx", &multirow_table(), HEADER);
    env.run(&[
        "table",
        path_arg(&file),
        "--nth",
        "1",
        "add-row",
        "--index",
        "2",
    ]);
    let cat = env.run(&["table", path_arg(&file), "--nth", "1"]);
    assert_eq!(cat["data"], json!([["Head"], [""], [""]]));
    assert_eq!(cat["merges"][0]["rowspan"], json!(3));
    let text = read_file(&file);
    assert_eq!(text.matches("multirow=\"4\"").count(), 2, "{text}");
}

#[test]
fn add_column_and_delete_column() {
    let env = MutationSession::new();
    let file = env.write_lyx("t.lyx", PARA, HEADER);
    env.run(&[
        "insert",
        path_arg(&file),
        "layout[Standard]:last",
        "after",
        "--table",
        r#"[["A","B"],["C","D"]]"#,
    ]);
    let added = env.run(&[
        "table",
        path_arg(&file),
        "--nth",
        "1",
        "add-column",
        "--data",
        r#"["x","y"]"#,
    ]);
    assert_eq!(added["op"], json!("add-column"));
    assert_eq!(added["index"], json!(3));
    let cat = env.run(&["table", path_arg(&file), "--nth", "1"]);
    assert_eq!(cat["data"], json!([["A", "B", "x"], ["C", "D", "y"]]));
    env.run(&[
        "table",
        path_arg(&file),
        "--nth",
        "1",
        "delete-column",
        "--index",
        "2",
    ]);
    let cat = env.run(&["table", path_arg(&file), "--nth", "1"]);
    assert_eq!(cat["data"], json!([["A", "x"], ["C", "y"]]));
}

#[test]
fn add_column_rejects_vertical_data() {
    let env = MutationSession::new();
    let file = env.write_lyx("t.lyx", PARA, HEADER);
    env.run(&[
        "insert",
        path_arg(&file),
        "layout[Standard]:last",
        "after",
        "--table",
        r#"[["A","B"],["C","D"]]"#,
    ]);
    let result = env.run(&[
        "table",
        path_arg(&file),
        "--nth",
        "1",
        "add-column",
        "--data",
        r#"[["x"],["y"]]"#,
    ]);
    assert_eq!(code(&result), "INVALID_DATA");
}

#[test]
fn unused_flags_are_rejected() {
    let env = MutationSession::new();
    let file = env.write_lyx("t.lyx", PARA, HEADER);
    env.run(&[
        "insert",
        path_arg(&file),
        "layout[Standard]:last",
        "after",
        "--table",
        r#"[["A","B"],["C","D"]]"#,
    ]);
    let set = env.run(&[
        "table",
        path_arg(&file),
        "--nth",
        "1",
        "set",
        "--data",
        r#"[["A","B"],["C","D"]]"#,
        "--index",
        "1",
    ]);
    assert_eq!(code(&set), "INVALID_FLAG");
    let del = env.run(&[
        "table",
        path_arg(&file),
        "--nth",
        "1",
        "delete-row",
        "--index",
        "1",
        "--data",
        r#"[["x"]]"#,
    ]);
    assert_eq!(code(&del), "INVALID_FLAG");
}

#[test]
fn delete_already_deleted_is_noop_warning() {
    let env = MutationSession::tracked("Alice");
    let file = env.write_lyx("t.lyx", PARA, &format!("{HEADER}{AUTHOR_ALICE}"));
    env.run(&[
        "insert",
        path_arg(&file),
        "layout[Standard]:last",
        "after",
        "--table",
        r#"[["A","B"],["C","D"]]"#,
    ]);
    env.run(&[
        "table",
        path_arg(&file),
        "--nth",
        "1",
        "delete-row",
        "--index",
        "1",
    ]);
    let again = env.run(&[
        "table",
        path_arg(&file),
        "--nth",
        "1",
        "delete-row",
        "--index",
        "1",
    ]);
    assert_eq!(again["op"], json!("delete-row"));
    let warnings = json_warnings(&again);
    assert!(
        warnings
            .iter()
            .any(|w| w.contains("already") && w.contains("deleted")),
        "{warnings:?}"
    );
    let cat = env.run(&["table", path_arg(&file), "--nth", "1"]);
    assert_eq!(cat["data"].as_array().unwrap().len(), 2);
}

#[test]
fn delete_pending_change_warns_and_proceeds() {
    let env = MutationSession::tracked("Alice");
    let file = env.write_lyx(
        "t.lyx",
        &other_author_inserted_row(),
        &format!("{HEADER}{AUTHOR_ALICE}"),
    );
    let result = env.run(&[
        "table",
        path_arg(&file),
        "--nth",
        "1",
        "delete-row",
        "--index",
        "1",
    ]);
    assert_eq!(result["op"], json!("delete-row"));
    let warnings = json_warnings(&result);
    assert!(
        warnings.iter().any(|w| w.contains("pending")),
        "{warnings:?}"
    );
    let text = read_file(&file);
    assert!(text.contains("change=\"deleted"), "{text}");
}

#[test]
fn set_keeps_booktabs_and_topline() {
    let env = MutationSession::new();
    let file = env.write_lyx("t.lyx", &booktabs_table(), HEADER);
    env.run(&[
        "table",
        path_arg(&file),
        "--nth",
        "1",
        "set",
        "--data",
        r#"[["E","F"],["G","H"]]"#,
    ]);
    let text = read_file(&file);
    assert!(text.contains("booktabs=\"true\""), "{text}");
    assert!(text.contains("topline=\"true\""), "{text}");
    assert!(text.contains("bottomline=\"true\""), "{text}");
    let cat = env.run(&["table", path_arg(&file), "--nth", "1"]);
    assert_eq!(cat["data"], json!([["E", "F"], ["G", "H"]]));
}

#[test]
fn longtable_uses_outline_caption_metadata() {
    let env = MutationSession::new();
    let file = env.write_lyx("t.lyx", &longtable_standard_and_unnumbered(), HEADER);
    let cat = env.run(&["table", path_arg(&file)]);
    let outline = env.run(&["outline", path_arg(&file), "table"]);
    assert_eq!(cat["caption"], outline["items"][0]["caption"]);
    assert_eq!(cat["number"], outline["items"][0]["number"]);
}

#[test]
fn one_cell_is_lq_set_not_one_by_one_table_set() {
    let env = MutationSession::new();
    let file = env.write_lyx("t.lyx", PARA, HEADER);
    env.run(&[
        "insert",
        path_arg(&file),
        "layout[Standard]:last",
        "after",
        "--table",
        r#"[["A","B"],["C","D"]]"#,
    ]);
    let cat = env.run(&["table", path_arg(&file)]);
    let at = cat["grid_at"].as_str().unwrap();
    let cell_sel = format!("{at} inset[Text]:nth-match(2) layout[Plain Layout]");
    let set_r = env.run(&["set", path_arg(&file), &cell_sel, "Bee"]);
    assert!(set_r.get("code").is_none(), "{set_r}");
    let cat = env.run(&["table", path_arg(&file)]);
    assert_eq!(cat["data"], json!([["A", "Bee"], ["C", "D"]]));
}

#[test]
fn table_picker_errors_leave_file_bytes_alone() {
    let env = MutationSession::tracked("Alice");
    let file = env.write_lyx("t.lyx", &numbered_float("", "Empty"), HEADER);
    let bytes = fs::read(&file).unwrap();
    for (picker, expected) in [
        (vec!["--nth", "1"], "INVALID_CONTEXT"),
        (vec!["--nth", "0"], "INVALID_FLAG"),
        (vec!["--number", ""], "INVALID_FLAG"),
        (vec!["--nth", "1", "--number", "1"], "FLAG_CONFLICT"),
        (vec!["inset[Float table]", "--nth", "1"], "FLAG_CONFLICT"),
        (vec!["12345678901234567890"], "INVALID_FLAG"),
    ] {
        let mut args = vec!["table", path_arg(&file)];
        args.extend(picker);
        args.extend(["set", "--data", r#"{"1,1":"X"}"#]);
        let error = env.run(&args);
        assert_eq!(code(&error), expected, "{error}");
        assert_eq!(fs::read(&file).unwrap(), bytes);
    }
}

#[path = "properties/tables.rs"]
mod generated;

#[test]
fn table_selects_appendix_by_displayed_number() {
    let env = MutationSession::new();
    let body = format!(
        "\\begin_layout Chapter\n\\start_of_appendix\nSupplement\n\\end_layout\n{}",
        numbered_float(&ab_cd_table(), "Additional measurements"),
    );
    let file = env.write_lyx("appendix.lyx", &body, "\\textclass book\n");
    let grid = env.run(&["table", path_arg(&file), "--number", "A.1"]);
    assert_eq!(grid["number"], "A.1", "{grid}");
    assert_eq!(grid["kind"], "grid");
}

#[test]
fn table_file_flags_accept_stdin_and_line_files() {
    let env = MutationSession::new();
    let file = env.write_lyx("t.lyx", PARA, HEADER);
    let inserted = env.run_stdin(
        &[
            "insert",
            path_arg(&file),
            "layout[Standard]",
            "after",
            "--table-file",
            "-",
        ],
        r#"[["label",{"formula":"$x$"}]]"#,
    );
    assert_eq!(inserted["matched_nodes"], 1, "{inserted}");
    let added = env.run_stdin(
        &["table", path_arg(&file), "add-column", "--data-file", "-"],
        r#"[{"superscript":"*"}]"#,
    );
    assert_eq!(added["columns"], 3, "{added}");
    let data = env.write_file("row.json", r#"["Total",{"formula":"$1$"},""]"#);
    let added = env.run(&[
        "table",
        path_arg(&file),
        "add-row",
        "--data-file",
        path_arg(&data),
    ]);
    assert_eq!(added["rows"], 2, "{added}");
    let changed = env.run_stdin(
        &["table", path_arg(&file), "set", "--data-file", "-"],
        r#"{"2,1":"All"}"#,
    );
    assert_eq!(changed["op"], "set", "{changed}");
    let conflict = env.run(&[
        "table",
        path_arg(&file),
        "set",
        "--data",
        "{}",
        "--data-file",
        path_arg(&data),
    ]);
    assert_eq!(code(&conflict), "FLAG_CONFLICT", "{conflict}");
    assert_eq!(
        env.run(&["table", path_arg(&file)])["data"],
        json!([
            ["label", [{"formula":"$x$"}], [{"superscript":"*"}]],
            ["All", [{"formula":"$1$"}], ""]
        ]),
    );
}

#[test]
fn table_read_write_round_trips_inline_insets() {
    let env = MutationSession::new();
    let file = env.write_lyx("t.lyx", PARA, HEADER);
    let inserted = env.run(&[
        "insert", path_arg(&file), "layout[Standard]", "after", "--table",
        r#"[["45,200","Mean ($)",["[",{"formula":"$(0, 1]$"},"]",{"ref":"eq:one","cmd":"eqref"}]], [{"ref":"tab:one"},{"citation":"One,Two","cmd":"citep","before":"see","after":"p. 2"},[{"label":"tab:one"},{"graphics":"chart.png"},{"subscript":"i"}]]]"#,
    ]);
    assert_eq!(inserted["matched_nodes"], 1, "{inserted}");
    let read = env.run(&["table", path_arg(&file)]);
    assert_eq!(
        read["data"],
        json!([
            ["45,200", "Mean ($)", ["[", {"formula":"$(0, 1]$"}, "]", {"ref":"eq:one","cmd":"eqref"}]],
            [[{"ref":"tab:one"}], [{"citation":"One,Two","cmd":"citep","before":"see","after":"p. 2"}],
             [{"label":"tab:one"},{"graphics":"chart.png"},{"subscript":"i"}]]
        ])
    );
    let bytes = fs::read(&file).unwrap();
    let no_op = env.run(&[
        "table",
        path_arg(&file),
        "set",
        "--data",
        &read["data"].to_string(),
    ]);
    assert_eq!(no_op["op"], "set", "{no_op}");
    assert_eq!(fs::read(&file).unwrap(), bytes);
}

#[test]
fn rejected_late_cell_and_noop_preserve_the_previous_undo() {
    let env = MutationSession::tracked("Alice");
    let file = env.write_lyx("t.lyx", &ab_cd_table(), HEADER);
    let before = fs::read(&file).unwrap();
    let first = env.run(&[
        "table",
        path_arg(&file),
        "set",
        "--data",
        r#"{"1,1":"0.42"}"#,
    ]);
    assert_eq!(first["op"], "set");
    let saved = fs::read(&file).unwrap();
    let grid = env.run(&["table", path_arg(&file)]);
    fs::write(
        env.home.path().join(".lq/config.json"),
        r#"{"trackChanges":true,"authorName":"Bob","refresh":"save-reload"}"#,
    )
    .unwrap();
    let no_op = env.run(&[
        "table",
        path_arg(&file),
        "set",
        "--data",
        &grid["data"].to_string(),
    ]);
    assert_eq!(no_op["op"], "set", "{no_op}");
    assert_eq!(fs::read(&file).unwrap(), saved);
    let failed = env.run(&[
        "table",
        path_arg(&file),
        "set",
        "--data",
        r#"{"1,1":"0.45","2,2":{"formula":"unframed"}}"#,
    ]);
    assert_eq!(code(&failed), "INVALID_DATA", "{failed}");
    assert_eq!(failed["r"], 2);
    assert_eq!(failed["c"], 2);
    assert_eq!(fs::read(&file).unwrap(), saved);
    fs::write(
        env.home.path().join(".lq/config.json"),
        r#"{"trackChanges":true,"authorName":"Bob","refresh":"none"}"#,
    )
    .unwrap();
    let undo = env.run(&["undo", path_arg(&file)]);
    assert_eq!(undo["method"], "snapshot", "{undo}");
    assert_eq!(fs::read(&file).unwrap(), before);
}

const FOOT: &str = r"\begin_inset Foot
status collapsed
\begin_layout Plain Layout
Weights
\end_layout
\end_inset";

fn projected_cell(file: &Path, rejected: bool) -> String {
    let doc = parse(&read_file(file), false).unwrap();
    let cells = query(&doc, "inset[Tabular]:nth-match(1) inset[Text]:nth-match(1)").unwrap();
    let layouts = doc.node(cells[0]).children.iter().copied().filter(
        |&node| matches!(&doc.node(node).kind, NodeKind::Block { tag, .. } if tag == "layout"),
    );
    let mut result = String::new();
    let mut previous_break = false;
    for layout in layouts {
        if previous_break {
            result.push('\n');
        }
        let mut visible = true;
        for &child in &doc.node(layout).children {
            match &doc.node(child).kind {
                NodeKind::Property { key, .. } if key == "change_deleted" => visible = rejected,
                NodeKind::Property { key, .. } if key == "change_inserted" => visible = !rejected,
                NodeKind::Property { key, .. } if key == "change_unchanged" => visible = true,
                NodeKind::Text { text } if visible => result.push_str(text),
                NodeKind::Block { tag, args, .. } if visible && tag == "inset" => {
                    let kind = args.as_deref().unwrap_or("");
                    if let Some(tex) = kind.strip_prefix("Formula ") {
                        result.push_str(tex);
                    } else {
                        result.push_str(&format!("[{kind}]"));
                    }
                }
                _ => {}
            }
        }
        previous_break = visible;
    }
    result
}

#[test]
fn tracked_footnotes_use_one_node_until_they_cross_an_inset() {
    let env = MutationSession::tracked("Alice");
    for crosses in [false, true] {
        let math = if crosses {
            "\n\\begin_inset Formula $x$\n\\end_inset"
        } else {
            ""
        };
        let count = if crosses { 1 } else { 2 };
        let insets = vec![FOOT; count].join("\n");
        let file = env.write_lyx(
            &format!("move_{crosses}.lyx"),
            &single_cell(&format!("total \n{insets}\n costs{math}")),
            HEADER,
        );
        let before = projected_cell(&file, true);
        let data = if crosses {
            r#"{"1,1":["expenses ",{"formula":"$x$"}]}"#
        } else {
            r#"{"1,1":"expenses"}"#
        };
        let result = env.run(&["table", path_arg(&file), "set", "--data", data]);
        assert_eq!(result["op"], "set", "{result}");
        assert_eq!(json_warnings(&result).len(), count);
        assert_eq!(projected_cell(&file, true), before);
        assert_eq!(
            projected_cell(&file, false),
            if crosses {
                "expenses $x$[Foot]"
            } else {
                "expenses[Foot][Foot]"
            },
        );
        assert_eq!(read_file(&file).matches("\\begin_inset Foot").count(), 2);
        let grid = env.run(&["table", path_arg(&file)]);
        let reported = grid["insets_with_status"].as_array().unwrap();
        assert_eq!(reported.len(), count);
        let doc = parse(&read_file(&file), false).unwrap();
        for info in reported {
            assert_eq!(query(&doc, info["at"].as_str().unwrap()).unwrap().len(), 1);
        }
    }
}

#[test]
fn ambiguous_untracked_footnote_moves_to_end() {
    let env = MutationSession::new();
    let body = single_cell(&format!("total \n{FOOT}\n costs"));
    let file = env.write_lyx("t.lyx", &body, HEADER);
    let edit = env.run(&[
        "table",
        path_arg(&file),
        "set",
        "--data",
        r#"{"1,1":"total fees"}"#,
    ]);
    assert!(json_warnings(&edit).is_empty(), "{edit}");
    assert_eq!(projected_cell(&file, false), "total [Foot]fees");
    let edit = env.run(&[
        "table",
        path_arg(&file),
        "set",
        "--data",
        r#"{"1,1":"expenses"}"#,
    ]);
    assert_eq!(json_warnings(&edit).len(), 1, "{edit}");
    assert_eq!(projected_cell(&file, false), "expenses[Foot]");
}

#[test]
fn pending_paragraph_breaks_survive_chained_cell_edits() {
    let env = MutationSession::tracked("Alice");
    let file = env.write_lyx(
        "t.lyx",
        &single_cell("Estimate\n\\end_layout\n\\begin_layout Plain Layout\n0.05"),
        HEADER,
    );
    let original = projected_cell(&file, true);
    for text in ["Estimate", "Estimate 0.42", "Estimate 0.42\n(0.05)"] {
        let value = json!({"1,1":text}).to_string();
        let edit = env.run(&["table", path_arg(&file), "set", "--data", &value]);
        assert_eq!(edit["op"], "set", "{edit}");
        assert_eq!(
            env.run(&["table", path_arg(&file)])["data"],
            json!([[text]])
        );
        assert_eq!(projected_cell(&file, true), original);
    }
}

#[test]
fn guardrails_preserve_layouts_merges_and_footnotes() {
    let env = MutationSession::tracked("Alice");
    for (table, patch) in [
        (
            single_cell("x").replace("Plain Layout", "Itemize"),
            r#"{"1,1":"x\ny"}"#,
        ),
        (merge_header_table(), r#"{"1,1":"x\ny"}"#),
        (
            single_cell(&format!(
                "x\n\\end_layout\n\\begin_layout Plain Layout\n{FOOT}"
            )),
            r#"{"1,1":"x"}"#,
        ),
    ] {
        let file = env.write_lyx("t.lyx", &table, HEADER);
        let before = fs::read(&file).unwrap();
        let result = env.run(&["table", path_arg(&file), "set", "--data", patch]);
        assert_eq!(code(&result), "INVALID_CONTEXT", "{result}");
        assert_eq!(result["r"], 1);
        assert_eq!(result["c"], 1);
        assert!(result["at"].is_string());
        assert_eq!(fs::read(&file).unwrap(), before);
    }
}

#[test]
fn equal_graphics_values_keep_the_selected_crops() {
    let env = MutationSession::new();
    let table = single_cell(
        r"\begin_inset Graphics
	filename fig.png
	scale 25
\end_inset
\begin_inset Graphics
	filename fig.png
	scale 50
\end_inset",
    );
    let file = env.write_lyx("t.lyx", &table, HEADER);
    let grid = env.run(&["table", path_arg(&file)]);
    let a = &grid["data"][0][0][0];
    let b = &grid["data"][0][0][1];
    assert_eq!(a["graphics"], b["graphics"]);
    assert_ne!(a["at"], b["at"]);
    for payload in [json!({"1,1":{"graphics":"fig.png"}}), json!({"1,1":[a,a]})] {
        let result = env.run(&[
            "table",
            path_arg(&file),
            "set",
            "--data",
            &payload.to_string(),
        ]);
        assert_eq!(code(&result), "INVALID_CONTEXT", "{result}");
    }
    let reordered = json!({"1,1":[b,a]}).to_string();
    let result = env.run(&["table", path_arg(&file), "set", "--data", &reordered]);
    assert_eq!(result["op"], "set", "{result}");
    let lyx = read_file(&file);
    assert!(
        lyx.find("scale 50").unwrap() < lyx.find("scale 25").unwrap(),
        "{lyx}"
    );
    let grid = env.run(&["table", path_arg(&file)]);
    let kept = json!({"1,1": grid["data"][0][0][0]}).to_string();
    let result = env.run(&["table", path_arg(&file), "set", "--data", &kept]);
    assert_eq!(result["op"], "set", "{result}");
    let lyx = read_file(&file);
    assert!(
        lyx.contains("scale 50") && !lyx.contains("scale 25"),
        "{lyx}"
    );
}

#[test]
fn duplicate_displayed_numbers_report_both_grid_selectors() {
    let env = MutationSession::new();
    env.write_file(
        "duplicate.layout",
        "Format 111\nCounter table\n LabelString \"Same\"\nEnd\n",
    );
    fs::write(
        env.home.path().join(".lq/config.json"),
        json!({"layoutsDir":env.work.path(), "trackChanges":false, "refresh":"none"}).to_string(),
    )
    .unwrap();
    let body = format!(
        "{}{}",
        numbered_float(&ab_cd_table(), "Estimates"),
        numbered_float(&ab_cd_table(), "Results"),
    );
    let file = env.write_lyx("t.lyx", &body, "\\textclass duplicate\n");
    let original = fs::read(&file).unwrap();
    let error = env.run(&[
        "table",
        path_arg(&file),
        "--number",
        "Same",
        "delete-row",
        "--index",
        "1",
    ]);
    assert_eq!(code(&error), "INVALID_CONTEXT", "{error}");
    let candidates = error["candidates"].as_array().unwrap();
    assert_eq!(
        candidates
            .iter()
            .filter(|item| item["grid_at"].is_string())
            .count(),
        2
    );
    assert_eq!(fs::read(&file).unwrap(), original);
}

#[test]
fn pass_through_runs_and_private_notes_stay_addressable() {
    let env = MutationSession::new();
    let inner = one_cell_tabular("nested grid");
    let body = single_cell(&format!(
        r"before \SpecialChar LaTeX
\begin_inset Quotes eld
\end_inset
\begin_inset space ~
\end_inset
\begin_inset Tabular
{inner}\end_inset
\begin_inset Note Comment
status collapsed
\begin_layout Plain Layout
private body
\end_layout
\end_inset
after"
    ));
    let file = env.write_lyx("t.lyx", &body, HEADER);
    let grid = env.run(&["table", path_arg(&file), "--nth", "1"]);
    let runs = grid["data"][0][0].as_array().unwrap();
    let doc = parse(&read_file(&file), false).unwrap();
    for kind in ["SpecialChar LaTeX", "Quotes eld", "space ~", "Tabular"] {
        let inset = runs
            .iter()
            .find(|inset| inset["inset"] == kind)
            .unwrap_or_else(|| panic!("{kind}: {runs:?}"));
        let at = inset["at"].as_str().unwrap();
        assert_eq!(query(&doc, at).unwrap().len(), 1, "{at}");
    }
    assert_eq!(grid["insets_with_status"][0]["kind"], "Note Comment");
    assert!(!grid.to_string().contains("private body"), "{grid}");
    let before = fs::read(&file).unwrap();
    let copied = env.run(&[
        "table",
        path_arg(&file),
        "--nth",
        "1",
        "set",
        "--data",
        &grid["data"].to_string(),
    ]);
    assert_eq!(copied["op"], "set");
    assert_eq!(fs::read(&file).unwrap(), before);
}

#[test]
fn a_crossing_footnote_edit_preserves_another_authors_pending_change() {
    let env = MutationSession::tracked("Alice");
    let note = format!(
        "old \n\\change_inserted 2 123\n{FOOT}\n\\change_unchanged\n end\n\\begin_inset Formula $x$\n\\end_inset"
    );
    let body = ab_cd_table().replace(&cell("D"), &cell(&note));
    let header = format!("{HEADER}{AUTHOR_ALICE}\\author 2 \"Bob\"\n");
    let file = env.write_lyx("t.lyx", &body, &header);
    let original = fs::read(&file).unwrap();
    env.run(&[
        "table",
        path_arg(&file),
        "set",
        "--data",
        r#"{"1,1":"First"}"#,
    ]);
    let saved = fs::read(&file).unwrap();
    let error = env.run(&[
        "table",
        path_arg(&file),
        "set",
        "--data",
        r#"{"1,1":"new","2,2":["expenses ",{"formula":"$x$"}]}"#,
    ]);
    assert_eq!(code(&error), "INVALID_CONTEXT", "{error}");
    assert_eq!(error["r"], 2);
    assert_eq!(error["c"], 2);
    assert!(error["at"].is_string());
    assert_eq!(fs::read(&file).unwrap(), saved);
    assert_eq!(env.run(&["undo", path_arg(&file)])["method"], "snapshot");
    assert_eq!(fs::read(&file).unwrap(), original);
}

#[test]
fn table_tracks_inline_inset_edits_by_author() {
    let env = MutationSession::tracked("Alice");
    for (before, expected_deleted, expected_inserted) in [
        ("", true, false),
        ("\\change_inserted 1 123\n", false, true),
        ("\\change_inserted 2 123\n", true, false),
    ] {
        let body = single_cell(&format!(
            "{before}\\begin_inset Formula $x$\n\\end_inset\n\\change_unchanged",
        ));
        let file = env.write_lyx(
            "t.lyx",
            &body,
            &format!("{HEADER}{AUTHOR_ALICE}\\author 2 \"Bob\"\n"),
        );
        let result = env.run(&[
            "table",
            path_arg(&file),
            "set",
            "--data",
            r#"{"1,1":{"formula":"$y$"}}"#,
        ]);
        assert_eq!(result["op"], "set", "{result}");
        let grid = env.run(&["table", path_arg(&file)]);
        assert_eq!(grid["data"], json!([[[{"formula":"$y$"}]]]));
        assert_eq!(
            grid["cell_changes"][0]["deleted"].is_string(),
            expected_deleted
        );
        assert_eq!(
            read_file(&file).contains("\\change_inserted 1 123\n"),
            expected_inserted
        );
    }
}

#[test]
fn table_formula_framing_distinguishes_escaped_dollars() {
    let env = MutationSession::new();
    let file = env.write_lyx("t.lyx", &single_cell("value"), HEADER);
    let valid = env.run(&[
        "table",
        path_arg(&file),
        "set",
        "--data",
        &json!({"1,1":{"formula":r"$x=\$$"}}).to_string(),
    ]);
    assert_eq!(valid["op"], "set", "{valid}");
    assert_eq!(
        env.run(&["table", path_arg(&file)])["data"],
        json!([[[{"formula":r"$x=\$$"}]]])
    );
    let before = fs::read(&file).unwrap();
    let invalid = env.run(&[
        "table",
        path_arg(&file),
        "set",
        "--data",
        &json!({"1,1":{"formula":r"$x\$"}}).to_string(),
    ]);
    assert_eq!(code(&invalid), "INVALID_DATA", "{invalid}");
    assert_eq!(fs::read(&file).unwrap(), before);
}

#[test]
fn a_footnote_with_nested_changes_stays_at_its_rejectable_anchor() {
    let env = MutationSession::tracked("Alice");
    let footnote = FOOT.replace(
        "Weights",
        "Weights\n\\change_deleted 2 123\nRestored on Reject\n\\change_unchanged",
    );
    let body = single_cell(&format!(
        "total \n{footnote}\n costs \n\\begin_inset Formula $x$\n\\end_inset"
    ));
    let file = env.write_lyx(
        "t.lyx",
        &body,
        &format!("{HEADER}{AUTHOR_ALICE}\\author 2 \"Bob\"\n"),
    );
    let original = fs::read(&file).unwrap();
    let error = env.run(&[
        "table",
        path_arg(&file),
        "set",
        "--data",
        r#"{"1,1":["expenses ",{"formula":"$x$"}]}"#,
    ]);
    assert_eq!(code(&error), "INVALID_CONTEXT", "{error}");
    assert_eq!(error["r"], 1);
    assert_eq!(error["c"], 1);
    assert!(error["at"].as_str().unwrap().contains("inset[Foot]"));
    assert_eq!(fs::read(&file).unwrap(), original);
}

#[test]
fn editing_a_graphics_filename_keeps_the_other_insets_crop() {
    let env = MutationSession::new();
    let images = r"\begin_inset Graphics
	filename a.png
	scale 25
\end_inset
 vs
\begin_inset Graphics
	filename b.png
	scale 50
\end_inset";
    for prefix in ["", "\\begin_inset Formula $y$\n\\end_inset\n"] {
        let body = single_cell(&format!("{prefix}{images}"));
        let file = env.write_lyx("t.lyx", &body, HEADER);
        let edit = env.run(&[
            "table",
            path_arg(&file),
            "set",
            "--data",
            r#"{"1,1":[{"graphics":"b.png"}," vs",{"graphics":"b.png"}]}"#,
        ]);
        assert_eq!(edit["op"], "set", "{edit}");
        let text = read_file(&file);
        assert_eq!(text.matches("filename b.png").count(), 2);
        assert!(!text.contains("\\begin_inset Formula"), "{text}");
        assert!(
            text.find("scale 25").unwrap() < text.find("scale 50").unwrap(),
            "{text}"
        );
    }
}

#[test]
fn read_and_set_use_physical_dimensions_with_incomplete_column_metadata() {
    let env = MutationSession::new();
    let column = "<column alignment=\"left\" valignment=\"top\">\n";
    for metadata in [String::new(), column.repeat(2)] {
        let body = single_cell("value").replace(column, &metadata);
        let file = env.write_lyx("t.lyx", &body, HEADER);
        let bytes = fs::read(&file).unwrap();
        let grid = env.run(&["table", path_arg(&file)]);
        assert_eq!(grid["columns"], 1, "{grid}");
        let result = env.run(&[
            "table",
            path_arg(&file),
            "set",
            "--data",
            &grid["data"].to_string(),
        ]);
        assert_eq!(result["op"], "set", "{result}");
        let error = env.run(&[
            "table",
            path_arg(&file),
            "set",
            "--data",
            r#"{"1,2":"extra"}"#,
        ]);
        assert_eq!(code(&error), "INVALID_DATA", "{error}");
        assert_eq!(fs::read(&file).unwrap(), bytes);
    }
}
