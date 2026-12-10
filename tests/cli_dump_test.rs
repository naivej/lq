//! `lq dump` process tests (Deno `tests/cli_test.ts` and `tests/mutation_test.ts`).

mod common;

use common::{CliOutput, IsolatedHome, WorkDir, fixtures_root, json_stdout, run_cli_with};
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};

const MAIN_FIXTURE: &str = "my_template.lyx";

fn fixture(relative: &str) -> PathBuf {
    fixtures_root().join(relative)
}

fn run_dump_with(file: &Path, tail: &[&str], home: &IsolatedHome, cwd: &Path) -> CliOutput {
    let file = file.to_str().expect("fixture path must be valid UTF-8");
    let mut args = Vec::with_capacity(2 + tail.len());
    args.extend(["dump", file]);
    args.extend_from_slice(tail);
    run_cli_with(&args, home, cwd)
}

fn run_fixture_dump(relative: &str, tail: &[&str]) -> CliOutput {
    let home = IsolatedHome::new();
    let work = WorkDir::new();
    run_dump_with(&fixture(relative), tail, &home, work.path())
}

fn success_json(out: &CliOutput) -> Value {
    assert_eq!(
        out.code, 0,
        "dump failed\nstdout:\n{}\nstderr:\n{}",
        out.stdout, out.stderr
    );
    assert!(out.stderr.is_empty(), "unexpected stderr: {}", out.stderr);
    let value = json_stdout(out);
    assert!(
        value.get("code").is_none(),
        "success response carried an error: {value}"
    );
    value
}

fn assert_error(out: &CliOutput, code: &str, message_fragment: &str) {
    assert_eq!(
        out.code, 1,
        "error response exited {}\nstdout:\n{}\nstderr:\n{}",
        out.code, out.stdout, out.stderr
    );
    assert!(out.stderr.is_empty(), "unexpected stderr: {}", out.stderr);
    let value = json_stdout(out);
    assert_eq!(value["code"].as_str(), Some(code), "{value}");
    assert!(
        value["message"]
            .as_str()
            .is_some_and(|message| message.contains(message_fragment)),
        "{value}"
    );
    assert_eq!(value["warnings"], json!([]), "{value}");
}

#[test]
fn dump_toc_points_to_outline() {
    assert_error(
        &run_fixture_dump(MAIN_FIXTURE, &["--toc"]),
        "INVALID_FLAG",
        "'--toc' moved to 'lq outline FILE'. Run 'lq outline --help'.",
    );
}

fn write_minimal_lyx(work: &WorkDir, name: &str, header: &str, body: &str) -> PathBuf {
    let path = work.path().join(name);
    fs::write(
        &path,
        format!(
            "#LyX 2.5 created this file.\n\
             \\begin_document\n\
             \\begin_header\n\
             {header}\
             \\end_header\n\
             \\begin_body\n\
             {body}\
             \\end_body\n\
             \\end_document\n"
        ),
    )
    .unwrap();
    path
}

fn find_text_node<'a>(value: &'a Value, text: &str) -> Option<&'a Value> {
    if value["type"].as_str() == Some("text") && value["text"].as_str() == Some(text) {
        return Some(value);
    }
    match value {
        Value::Array(values) => values.iter().find_map(|value| find_text_node(value, text)),
        Value::Object(values) => values
            .values()
            .find_map(|value| find_text_node(value, text)),
        _ => None,
    }
}

#[test]
fn selected_tracked_text_dump_keeps_status_and_selector_group_order() {
    let home = IsolatedHome::new();
    let work = WorkDir::new();
    let file = write_minimal_lyx(
        &work,
        "selected_tracked_text.lyx",
        "\\textclass article\n\\author 1 \"Alice\"\n",
        r"\begin_layout Standard
\change_deleted 1 1
old
\change_inserted 1 2
new
\change_unchanged
\end_layout
",
    );
    let selector = "text:change(inserted), text:change(deleted)";
    for tail in [vec![selector], vec![selector, "--depth", "1"]] {
        let result = success_json(&run_dump_with(&file, &tail, &home, work.path()));
        assert_eq!(result["count"], 2);
        assert_eq!(
            result["data"][0]["children"][0],
            json!({"type": "text", "text": "new", "changeStatus": "inserted"})
        );
        assert_eq!(
            result["data"][1]["children"][0],
            json!({"type": "text", "text": "old", "changeStatus": "deleted"})
        );
    }
}

#[test]
fn nested_tracked_block_dump_keeps_inherited_status_after_inner_change_ends() {
    let home = IsolatedHome::new();
    let work = WorkDir::new();
    let file = write_minimal_lyx(
        &work,
        "nested_tracked_block.lyx",
        "\\textclass article\n\\author 1 \"Alice\"\n",
        r"\begin_layout Standard
\change_inserted 1 1
\begin_inset Foot
status collapsed

\begin_layout Plain Layout
inherited
\change_deleted 1 2
inner
\change_unchanged
rest
\end_layout

\end_inset
\change_unchanged
\end_layout
",
    );
    for tail in [
        vec!["inset[Foot]"],
        vec!["inset[Foot] layout[Plain Layout]"],
        vec!["inset[Foot] layout[Plain Layout]", "--depth", "2"],
        vec![],
        vec!["--depth", "6"],
    ] {
        let result = success_json(&run_dump_with(&file, &tail, &home, work.path()));
        for (text, status) in [
            ("inherited", "inserted"),
            ("inner", "deleted"),
            ("rest", "inserted"),
        ] {
            assert_eq!(
                find_text_node(&result["data"], text).unwrap()["changeStatus"],
                status,
                "{tail:?}: {text}"
            );
        }
    }
}

#[test]
fn cli_dump_outputs_full_cst() {
    let result = success_json(&run_fixture_dump(MAIN_FIXTURE, &[]));
    assert_eq!(result["warnings"], json!([]));
    assert!(result.get("count").is_none());

    let data = &result["data"];
    assert_eq!(data["type"], "document");
    let children = data["children"]
        .as_array()
        .expect("document children must be an array");
    assert_eq!(children.len(), 4);
    assert_eq!(
        children[0],
        json!({
            "type": "text",
            "text": "#LyX 2.5 created this file. For more info see https://www.lyx.org/"
        })
    );
    assert_eq!(
        children[1],
        json!({"type": "property", "key": "lyxformat", "value": "643"})
    );
    assert_eq!(children[2]["type"], "block");
    assert_eq!(children[2]["tag"], "document");
    assert_eq!(children[2]["isBeginVariant"], true);
    assert_eq!(children[3], json!({"type": "text", "text": ""}));
}

#[test]
fn cli_dump_selector_wraps_single_and_multiple_matches_with_count() {
    let single = success_json(&run_fixture_dump(MAIN_FIXTURE, &["layout[Title]"]));
    assert_eq!(single["count"], 1);
    assert!(single["data"].is_object(), "single match must be an object");
    assert_eq!(single["data"]["type"], "document");
    let single_children = single["data"]["children"]
        .as_array()
        .expect("single wrapper children must be an array");
    assert_eq!(single_children.len(), 1);
    assert_eq!(single_children[0]["tag"], "layout");
    assert_eq!(single_children[0]["args"], "Title");

    let multiple = success_json(&run_fixture_dump(MAIN_FIXTURE, &["layout[Section]"]));
    assert_eq!(multiple["count"], 2);
    let documents = multiple["data"]
        .as_array()
        .expect("multiple matches must be an array");
    assert_eq!(documents.len(), 2);
    for document in documents {
        assert_eq!(document["type"], "document");
        let children = document["children"]
            .as_array()
            .expect("match wrapper children must be an array");
        assert_eq!(children.len(), 1);
        assert_eq!(children[0]["tag"], "layout");
        assert_eq!(children[0]["args"], "Section");
    }
}

#[test]
fn cli_dump_structural_depth_exceed_warnings() {
    let document = success_json(&run_fixture_dump(MAIN_FIXTURE, &["--depth", "99"]));
    assert_eq!(
        document["warnings"],
        json!(["Depth 99 exceeds document depth (9). Showing full CST."])
    );
    assert_eq!(document["data"]["type"], "document");

    let subtree = success_json(&run_fixture_dump(
        MAIN_FIXTURE,
        &["layout[Title]", "--depth", "99"],
    ));
    assert_eq!(subtree["count"], 1);
    assert_eq!(
        subtree["warnings"],
        json!(["Depth 99 exceeds subtree depth (1). Showing full subtree."])
    );
    assert_eq!(subtree["data"]["type"], "document");
}

#[test]
fn core_maintenance_dump_depth_structural_overflow_is_rejected() {
    let structural_overflow = format!("{}0", usize::MAX);
    assert_error(
        &run_fixture_dump(MAIN_FIXTURE, &["--depth", &structural_overflow]),
        "INVALID_FLAG",
        "out of range",
    );
}

#[test]
fn core_maintenance_dump_depth_boundaries_keep_requested_cutoff() {
    let structural_max = usize::MAX.to_string();
    let full = success_json(&run_fixture_dump(MAIN_FIXTURE, &[]));
    let maximum = success_json(&run_fixture_dump(
        MAIN_FIXTURE,
        &["--depth", &structural_max],
    ));
    assert_eq!(maximum["data"], full["data"]);
    assert!(
        maximum["warnings"][0]
            .as_str()
            .unwrap()
            .contains(&structural_max)
    );
}

#[test]
fn cli_dump_annotates_change_status_by_default() {
    let result = success_json(&run_fixture_dump(MAIN_FIXTURE, &[]));
    let data = &result["data"];

    let deleted = find_text_node(data, "write").expect("tracked deleted text");
    assert_eq!(deleted["changeStatus"], "deleted");

    let inserted = find_text_node(data, "edit").expect("tracked inserted text");
    assert_eq!(inserted["changeStatus"], "inserted");

    let current =
        find_text_node(data, " something with tracked changes.").expect("trailing current text");
    assert!(
        current.get("changeStatus").is_none(),
        "current text must not be annotated: {current}"
    );
}

#[test]
fn cli_dump_count_flag_is_rejected() {
    let out = run_fixture_dump(MAIN_FIXTURE, &["--count"]);
    assert_error(&out, "INVALID_FLAG", "--count");
}

#[test]
fn cli_raw_dump_depth_rejects_incomplete_numeric_values() {
    for value in ["1.5", "1x", "1e2", "+1", "-1"] {
        assert_error(
            &run_fixture_dump(MAIN_FIXTURE, &["--depth", value]),
            "INVALID_FLAG",
            "non-negative integer",
        );
    }
}

#[test]
fn cli_raw_dump_depth_zero_and_one_remain_valid() {
    for value in ["0", "1"] {
        let result = success_json(&run_fixture_dump(MAIN_FIXTURE, &["--depth", value]));
        assert_eq!(result["data"]["type"], "document", "depth {value}");
    }
}

#[test]
fn cli_raw_dump_depth_zero_keeps_the_count_indicator_string() {
    let result = success_json(&run_fixture_dump(
        "Synthetic/headings_paragraphs.lyx",
        &["--depth", "0"],
    ));
    assert_eq!(
        result["data"]["children"],
        json!(["... (1 blocks, 2 text nodes, 1 properties)"])
    );
}

#[test]
fn dl118_dump_errors_on_anchorless_until() {
    assert_error(
        &run_fixture_dump(MAIN_FIXTURE, &["layout[Standard]:until(layout[Section])"]),
        "INVALID_SELECTOR",
        ":until()",
    );
}
