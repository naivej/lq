//! Outline command regressions.

mod common;

use common::{CliOutput, IsolatedHome, WorkDir, fixtures_root, json_stdout, run_cli_with};
use serde_json::{Value, json};
use std::fs;
use std::path::Path;

fn invoke(command: &str, file: &Path, tail: &[&str]) -> Value {
    let home = IsolatedHome::new();
    let work = WorkDir::new();
    let out = run(command, file, tail, &home, &work);
    assert_eq!(out.code, 0, "{}\n{}", out.stdout, out.stderr);
    json_stdout(&out)
}

fn run(
    command: &str,
    file: &Path,
    tail: &[&str],
    home: &IsolatedHome,
    work: &WorkDir,
) -> CliOutput {
    let mut args = vec![command, file.to_str().unwrap()];
    args.extend_from_slice(tail);
    run_cli_with(&args, home, work.path())
}

#[test]
fn outline_uses_class_formats_short_titles_and_numbering_depth() {
    let fixture = fixtures_root().join("Synthetic/outline_book.lyx");
    let outline = invoke("outline", &fixture, &[]);
    let part = &outline["items"][0];
    let chapter = &part["children"][0];
    let section = &chapter["children"][0];
    let subsection = &section["children"][0];
    assert_eq!(part["number"], "I");
    assert_eq!(chapter["number"], "1");
    assert_eq!(section["number"], "1.1");
    assert_eq!(section["text"], "Short title");
    assert_eq!(section["label"], "sec:methods");
    assert_eq!(subsection["number"], "");
    let filtered = invoke("outline", &fixture, &["--filter", "DETAILS"]);
    assert_eq!(filtered["items"][0]["children"], json!([chapter]));
    let parts = invoke("outline", &fixture, &["--depth", "-1"]);
    assert_eq!(parts["items"][0]["children"], json!([]));
}

#[test]
fn preview_and_outline_display_the_same_class_numbers() {
    let fixture = fixtures_root().join("Synthetic/outline_book.lyx");
    let preview = invoke("preview", &fixture, &[]);
    assert_eq!(preview["outline"][0]["number"], "I");
    assert_eq!(preview["outline"][2]["number"], "1.1");
    assert_eq!(preview["outline"][3]["number"], "");
    assert_eq!(preview["navigate"]["tables"][0]["number"], "1.1");
    assert_eq!(preview["outline"][4]["number"], "A");
    assert_eq!(preview["outline"][5]["number"], "A.1");
    assert_eq!(preview["navigate"]["tables"][1]["number"], "A.1");
    let html = preview["html"].as_str().unwrap();
    assert!(html.contains(r#"class="heading-number">I </span>Foundations"#));
    assert!(html.contains("Table 1.1:"));
    let tables = invoke("outline", &fixture, &["table"]);
    assert_eq!(tables["items"][0]["number"], "1.1");
    assert_eq!(tables["items"][1]["number"], "A.1");
}

fn table_document(body: &str) -> String {
    format!(
        "#LyX 2.5 created this file.\n\\lyxformat 643\n\\begin_document\n\\begin_header\n\
         \\textclass article\n\\branch draft\n\\selected 0\n\\end_branch\n\
         \\end_header\n\\begin_body\n\\begin_layout Standard\n{body}\n\\end_layout\n\
         \\end_body\n\\end_document\n"
    )
}

fn grid(features: &str) -> String {
    format!(
        "\\begin_inset Tabular\n<lyxtabular version=\"3\" rows=\"1\" columns=\"1\">\n\
         <features {features}>\n<column alignment=\"center\" valignment=\"top\">\n\
         <row>\n<cell alignment=\"center\" valignment=\"top\" usebox=\"none\">\n\
         \\begin_inset Text\n\\begin_layout Plain Layout\nValue\n\\end_layout\n\\end_inset\n\
         </cell>\n</row>\n</lyxtabular>\n\\end_inset\n"
    )
}

fn table_float(caption: &str, grids: &str) -> String {
    format!(
        "\\begin_inset Float table\nplacement document\nwide false\nsideways false\nstatus open\n\
         \\begin_layout Plain Layout\n\\begin_inset Caption Standard\n\
         \\begin_layout Plain Layout\n{caption}\n\\end_layout\n\\end_inset\n\\end_layout\n\
         \\begin_layout Plain Layout\n{grids}\\end_layout\n\\end_inset\n"
    )
}

fn draft(content: &str) -> String {
    format!(
        "\\begin_inset Branch draft\ninverted 0\nstatus open\n\\begin_layout Plain Layout\n\
         {content}\\end_layout\n\\end_inset\n"
    )
}

#[test]
fn table_ordinals_and_counts_use_the_saved_file_and_scope_respectively() {
    let work = WorkDir::new();
    let file = work.path().join("scope.lyx");
    let grid = grid("");
    fs::write(&file, table_document(&format!("{}{grid}", draft(&grid)))).unwrap();

    assert_eq!(
        invoke("outline", &file, &["--lists"])["lists"],
        json!([
            {"key": "table", "name": "Tables", "count": 1},
            {"key": "branch", "name": "Branches", "count": 1}
        ])
    );
    let visible = invoke("outline", &file, &["table"]);
    assert_eq!(visible["items"][0]["nth"], 2);
    let hidden = invoke(
        "outline",
        &file,
        &["table", "--scope", "inset[Branch draft]"],
    );
    assert_eq!(hidden["items"][0]["nth"], 1);
    let at = hidden["items"][0]["grid_at"].as_str().unwrap();
    assert!(at.starts_with("inset[Branch draft]"));
    assert_eq!(
        invoke("read", &file, &[at, "--count"])["count"],
        json!({"inset[Tabular]": 1})
    );
}

#[test]
fn matches_return_in_scope_grids_and_float_context() {
    let work = WorkDir::new();
    let file = work.path().join("multi.lyx");
    let grid = grid("");
    let body = table_float(
        "Robustness checks",
        &format!("{grid}{grid}{}", draft(&grid)),
    );
    fs::write(&file, table_document(&body)).unwrap();

    let by_number = invoke("outline", &file, &["table", "--number", "1"]);
    let by_caption = invoke("outline", &file, &["table", "--filter", "ROBUSTNESS"]);
    assert_eq!(by_number, by_caption);
    let float = &by_number["items"][0];
    let grids = float["children"].as_array().unwrap();
    assert_eq!(
        grids
            .iter()
            .map(|grid| grid["nth"].as_u64().unwrap())
            .collect::<Vec<_>>(),
        vec![2, 3]
    );
    let by_grid = invoke("outline", &file, &["table", "--nth", "3"]);
    assert_eq!(by_grid["items"][0]["nth"], 1);
    assert_eq!(by_grid["items"][0]["children"], json!([grids[1]]));
    let scoped = invoke(
        "outline",
        &file,
        &["table", "--scope", grids[1]["grid_at"].as_str().unwrap()],
    );
    assert_eq!(scoped["items"], json!([grids[1]]));
}

#[test]
fn uncaptioned_longtable_has_no_display_number_and_steps_the_counter() {
    let work = WorkDir::new();
    let file = work.path().join("longtable.lyx");
    let body = format!(
        "{}{}{}",
        table_float("Before", ""),
        grid("islongtable=\"true\""),
        table_float("After", "")
    );
    fs::write(&file, table_document(&body)).unwrap();
    let outline = invoke("outline", &file, &["table"]);
    assert_eq!(outline["items"][1]["kind"], "longtable");
    assert_eq!(outline["items"][1]["number"], "");
    assert!(outline["items"][1]["grid_at"].is_string());
    assert_eq!(outline["items"][2]["number"], "3");
    let after = invoke("outline", &file, &["table", "--number", "3"]);
    assert_eq!(after["items"][0]["caption"], "After");
}

#[test]
fn subtable_number_includes_the_owning_table_number() {
    let work = WorkDir::new();
    let file = work.path().join("subtable.lyx");
    let subtable = table_float("Panel A", &grid(""));
    fs::write(&file, table_document(&table_float("Panels", &subtable))).unwrap();
    let result = invoke("outline", &file, &["table", "--number", "1a"]);
    let main_table = &result["items"][0];
    let panel = &main_table["children"][0];
    assert_eq!(main_table["number"], "1");
    assert_eq!(panel["number"], "1a");
    assert_eq!(panel["kind"], "subtable");
    assert!(panel["children"][0]["grid_at"].is_string());
}

#[test]
fn scope_keeps_true_toc_ancestors() {
    let file = fixtures_root().join("Synthetic/outline_book.lyx");
    let result = invoke(
        "outline",
        &file,
        &[
            "--scope",
            "layout[Chapter]:first, layout[Section]:last",
            "--filter",
            "supplement notes",
        ],
    );
    let items = result["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["layout"], "Section");
    assert_eq!(items[0]["number"], "A.1");
}

#[test]
fn official_manual_outline_preserves_the_reference_and_the_heading_label() {
    let file = fixtures_root().join("Help/EmbeddedObjects.lyx");
    let result = invoke("outline", &file, &["--filter", "Explanation of Equation"]);
    let entries = result["items"].as_array().unwrap();
    let heading = entries
        .iter()
        .find(|entry| entry["label"] == "cha:Explanation-of-Equation")
        .or_else(|| {
            entries
                .iter()
                .flat_map(|entry| entry["children"].as_array().into_iter().flatten())
                .find(|entry| entry["label"] == "cha:Explanation-of-Equation")
        })
        .expect("manual heading with its label");
    let text = heading["text"].as_str().unwrap();
    assert!(
        text.contains("inset[CommandInset ref] (eq:Wgn)"),
        "{heading}"
    );
    assert!(!text.contains("cha:Explanation-of-Equation"), "{heading}");
}

#[test]
fn official_manual_outline_uses_the_short_title_for_a_formula_heading() {
    let file = fixtures_root().join("Help/Math.lyx");
    let result = invoke(
        "outline",
        &file,
        &[
            "--scope",
            "layout[Subsubsection]:contains('Heading without formula in table of contents')",
        ],
    );
    assert_eq!(
        result["items"][0]["text"],
        "Heading without formula in table of contents"
    );
}

#[test]
fn outline_finds_the_numbered_longtable_after_the_uncaptioned_manual_tables() {
    let file = fixtures_root().join("Help/EmbeddedObjects.lyx");
    let all = invoke("outline", &file, &["table"]);
    let items = all["items"].as_array().unwrap();
    let before = items
        .iter()
        .position(|entry| entry["number"] == "2.1")
        .unwrap();
    let after = items
        .iter()
        .position(|entry| entry["number"] == "2.4")
        .unwrap();
    let between: Vec<_> = items[before + 1..after]
        .iter()
        .filter(|entry| entry["kind"] == "longtable")
        .collect();
    assert_eq!(between.len(), 2);
    for entry in between {
        assert_eq!(entry["number"], "");
        let selector = entry["grid_at"].as_str().unwrap();
        assert_eq!(
            invoke("read", &file, &[selector, "--count"])["count"],
            json!({"inset[Tabular]": 1})
        );
    }
    let result = invoke("outline", &file, &["table", "--number", "2.4"]);
    let entry = &result["items"][0];
    assert_eq!(entry["kind"], "longtable");
    assert!(
        entry["caption"]
            .as_str()
            .unwrap()
            .contains("Multi-page table with caption")
    );
    assert!(entry["grid_at"].is_string());
}

#[test]
fn included_tables_use_the_parent_numbering_without_taking_local_positions() {
    let work = WorkDir::new();
    let main = work.path().join("master.lyx");
    let child = work.path().join("child.lyx");
    fs::write(&child, table_document(&table_float("Included", ""))).unwrap();
    fs::write(&main, table_document(&format!(
        "{}\\begin_inset CommandInset include\nLatexCommand input\nfilename \"child.lyx\"\n\\end_inset\n{}",
        table_float("Before", ""),
        table_float("After", "")
    ))).unwrap();
    let outline = invoke("outline", &main, &["table"]);
    let items = outline["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["number"], "1");
    assert_eq!(items[1]["number"], "3");
    assert_eq!(items[1]["nth"], 2);
    let preview = invoke("preview", &main, &[]);
    let html = preview["html"].as_str().unwrap();
    let captions: Vec<_> = html
        .split("<figcaption")
        .skip(1)
        .filter_map(|html| html.split_once("</figcaption>").map(|(caption, _)| caption))
        .collect();
    assert_eq!(captions.len(), 3, "{captions:?}");
    for (html, (number, caption)) in
        captions
            .iter()
            .zip([("1", "Before"), ("2", "Included"), ("3", "After")])
    {
        assert!(
            html.contains(&format!("Table {number}:")) && html.contains(caption),
            "{html}"
        );
    }
}

#[test]
fn outline_rejects_incompatible_or_invalid_picks() {
    let file = fixtures_root().join("Synthetic/outline_book.lyx");
    let home = IsolatedHome::new();
    let work = WorkDir::new();
    for (flags, code) in [
        (&["--lists", "table"][..], "FLAG_CONFLICT"),
        (&["--lists", "--number", "1"][..], "FLAG_CONFLICT"),
        (&["table", "--depth", "1"][..], "INVALID_FLAG"),
        (&["table", "--number", ""][..], "INVALID_FLAG"),
        (&["--nth", "0"][..], "INVALID_FLAG"),
        (&["--depth", "2147483648"][..], "INVALID_FLAG"),
    ] {
        let out = run("outline", &file, flags, &home, &work);
        assert_eq!(out.code, 1, "{flags:?}");
        assert_eq!(json_stdout(&out)["code"], code, "{flags:?}");
    }
}

#[test]
fn inherited_layout_argument_and_counter_determine_the_outline_entry() {
    let work = WorkDir::new();
    let home = IsolatedHome::new();
    let file = work.path().join("inherit.lyx");
    fs::write(
        work.path().join("custom.layout"),
        r#"Format 111
OutlinerName tableofcontents "Contents by topic"
Counter topic
  LabelString "\Roman{topic}"
  LabelStringAppendix "\Alph{topic}"
End
Style Base
  TocLevel 1
  LabelCounter topic
  Argument 7
    IsTocCaption true
  EndArgument
End
Style Topic
  CopyStyle Base
End
Style Section
  TocLevel 0
End
NoStyle Base
Input 数学.inc
Counter incomplete"#,
    )
    .unwrap();
    fs::write(
        work.path().join("数学.inc"),
        "Format 111\nCounter alpha\nEnd\nStyle Other\n  TocLevel 1\n  LabelCounter alpha\nEnd\n",
    )
    .unwrap();
    fs::write(
        home.path().join(".lq/config.json"),
        json!({"layoutsDir": work.path(), "refresh": "none"}).to_string(),
    )
    .unwrap();
    fs::write(
        &file,
        r"#LyX 2.5 created this file.
\lyxformat 643
\begin_document
\begin_header
\textclass custom
\end_header
\begin_body
\begin_layout Topic
Full heading
\begin_inset Argument 7
status open
\begin_layout Plain Layout
Short heading
\end_layout
\end_inset
\end_layout
\begin_layout Topic
\start_of_appendix
Supplement
\end_layout
\end_body
\end_document
",
    )
    .unwrap();
    let response = run("outline", &file, &[], &home, &work);
    assert_eq!(response.code, 0, "{}", response.stdout);
    let value = json_stdout(&response);
    assert_eq!(value["name"], "Contents by topic");
    assert_eq!(value["items"][0]["layout"], "Topic");
    assert_eq!(value["items"][0]["number"], "I");
    assert_eq!(value["items"][0]["text"], "Short heading");
    assert_eq!(value["items"][1]["number"], "A");
}

#[test]
fn local_layout_can_redefine_removed_styles_with_native_names() {
    let work = WorkDir::new();
    let home = IsolatedHome::new();
    fs::write(
        home.path().join(".lq/config.json"),
        json!({"layoutsDir": work.path(), "refresh": "none", "trackChanges": false}).to_string(),
    )
    .unwrap();
    fs::write(
        work.path().join("custom.layout"),
        "Format 111\nStyle Standard\nEnd\nInput seed.inc\n",
    )
    .unwrap();
    fs::write(
        work.path().join("seed.inc"),
        r#"Format 111
Style Outline_Seed
  TocLevel 1
  HTMLTag h2
End
Style Removed_In_Include
  TocLevel 2
  HTMLTag h3
End
Style Removed_In_Module
  TocLevel 3
  HTMLTag h4
End
Style Permanently_Removed
End
"#,
    )
    .unwrap();
    fs::write(
        work.path().join("remove.module"),
        "Format 111\nNoStyle Removed_In_Module\nNoStyle Permanently_Removed\n",
    )
    .unwrap();
    fs::write(
        work.path().join("redefine.inc"),
        "Format 111\nNoStyle Removed_In_Include\nStyle Removed_In_Include\n  HTMLTag p\nEnd\n",
    )
    .unwrap();
    let file = work.path().join("redefined.lyx");
    fs::write(
        &file,
        r#"#LyX 2.5 created this file.
\lyxformat 643
\begin_document
\begin_header
\textclass custom
\begin_modules
remove
\end_modules
\begin_local_layout
Format 111
Input redefine.inc
Style Removed_In_Include
  TocLevel 5
End
Input redefine.inc
NoStyle Standard
Style Snapshot_of_Seed
  CopyStyle "Outline_Seed"
End
Style Removed_In_Module
  HTMLTag p
End
NoStyle Outline_Seed
Style Outline_Seed
  HTMLTag h3
  TocLevel 2
End
Style Native_Underscore_Probe
  CopyStyle Outline_Seed
  HTMLTag h5
End
\end_local_layout
\end_header
\begin_body
\begin_layout Standard
Existing paragraph.
\end_layout
\begin_layout Removed In Include
Redefined by an included file.
\end_layout
\begin_layout Removed In Module
Redefined after a module.
\end_layout
\end_body
\end_document
"#,
    )
    .unwrap();

    let schema = run("schema", &file, &[], &home, &work);
    assert_eq!(schema.code, 0, "{}", schema.stdout);
    let schema = json_stdout(&schema)["data"].clone();
    for name in [
        "Standard",
        "Outline Seed",
        "Native Underscore Probe",
        "Removed In Include",
        "Removed In Module",
        "Snapshot of Seed",
    ] {
        assert!(
            schema["documentLayouts"]
                .as_array()
                .unwrap()
                .contains(&json!(name)),
            "{name}"
        );
    }
    assert_eq!(
        schema["headingHierarchy"],
        json!([
            {"layout": "Snapshot of Seed", "tocLevel": 1},
            {"layout": "Outline Seed", "tocLevel": 2},
            {"layout": "Native Underscore Probe", "tocLevel": 2}
        ])
    );
    assert!(
        !schema["documentLayouts"]
            .as_array()
            .unwrap()
            .contains(&json!("Permanently Removed"))
    );
    let inserted = run(
        "insert",
        &file,
        &[
            "layout[Standard]:first",
            "before",
            "--layout",
            "Native Underscore Probe",
            "--text",
            "Defined again.",
        ],
        &home,
        &work,
    );
    assert_eq!(inserted.code, 0, "{}", inserted.stdout);
    let saved = fs::read_to_string(&file).unwrap();
    assert!(
        saved
            .lines()
            .any(|line| line == "\\begin_layout Native Underscore Probe"),
        "{saved}"
    );
    assert!(
        saved.lines().any(|line| line == "Defined again."),
        "{saved}"
    );
}
