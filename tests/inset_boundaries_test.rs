//! Text excerpts and prose edits use the saved inset status.

mod common;

use common::{MutationSession, path_arg};
use serde_json::{Value, json};
use std::fs;

const SAMPLE: &str = include_str!("fixtures/inset_boundaries.lyx");
const HOST: &str = "layout[Standard]";

fn read(env: &MutationSession, file: &str, selector: &str) -> String {
    let result = env.run(&["read", file, selector, "--text-only"]);
    result["text"]
        .as_str()
        .expect("text-only result")
        .to_owned()
}

fn assert_success(result: &Value) {
    assert!(result["code"].is_null(), "{result}");
}

#[test]
fn inset_values_and_sibling_paragraphs_in_text_only() {
    let env = MutationSession::new();
    let file = env.write_file("insets.lyx", SAMPLE);
    let file = path_arg(&file);
    let body = read(&env, file, "body");
    for expected in [
        r"inset[Formula] ($\left[0,1\right]$)",
        "inset[Formula] ($$x^2$$)",
        "inset[CommandInset citation] (key1,key2)",
        "inset[CommandInset ref] (sec:sample)",
        "inset[CommandInset label] (sec:sample)",
        "inset[Graphics] (Help/clipart/reference.png)",
        "inset[Foot]",
        "inset[ERT]",
        "inset[script superscript] (Script prose)",
        "inset[Tabular] (First cell\nCell paragraph inset[CommandInset ref] (sec:sample) | Second cell)",
        ")\nNext paragraph. inset[Float table]",
    ] {
        assert!(body.contains(expected), "missing {expected:?} in {body:?}");
    }
    for hidden in [
        "Footnote shared",
        "status open",
        "<lyxtabular",
        "Hidden caption",
    ] {
        assert!(!body.contains(hidden), "found {hidden:?} in {body:?}");
    }
    assert_eq!(
        read(&env, file, "inset[Foot]"),
        "inset[Foot] layout[Plain Layout] Footnote shared.\n"
    );
    assert_eq!(
        read(&env, file, "inset[Formula]:first"),
        "inset[Formula] ($\\left[0,1\\right]$)\n"
    );
    assert!(
        read(&env, file, "inset[Tabular] layout[Plain Layout]")
            .contains("Cell paragraph inset[CommandInset ref] (sec:sample)")
    );
    assert!(
        read(&env, file, "inset[Float table] layout[Plain Layout]")
            .contains("inset[Caption Standard] (Hidden caption)")
    );

    let toggled = SAMPLE
        .replace(
            "status open\n\n\\begin_layout Plain Layout\n\\begin_inset Caption",
            "status collapsed\n\n\\begin_layout Plain Layout\n\\begin_inset Caption",
        )
        .replace(
            "status collapsed\n\n\\begin_layout Plain Layout\nFootnote",
            "status open\n\n\\begin_layout Plain Layout\nFootnote",
        );
    let toggled_file = env.write_file("toggled.lyx", &toggled);
    assert_eq!(body, read(&env, path_arg(&toggled_file), "body"));
}

#[test]
fn caption_excerpt_preserves_tracked_text() {
    let env = MutationSession::new();
    let source = SAMPLE.replace(
        "Hidden caption",
        "\\change_deleted 1 1\nOld caption\n\\change_inserted 1 2\nNew caption\n\\change_unchanged",
    );
    let file = env.write_file("tracked-caption.lyx", &source);
    let caption = read(
        &env,
        path_arg(&file),
        "inset[Float table] layout[Plain Layout]:first",
    );
    assert!(
        caption.contains(
            r"inset[Caption Standard] (\change_deleted{Old caption}\change_inserted{New caption})"
        ),
        "{caption}"
    );
}

#[test]
fn both_prose_edits_respect_inset_and_paragraph_boundaries() {
    let env = MutationSession::new();
    for status in ["status collapsed", "status open"] {
        let sample = SAMPLE.replace("status collapsed", status);
        for needle in [
            "Footnote",
            "Hidden caption",
            "sec:sample",
            "<lyxtabular",
            "BaseScript",
            "proseTail",
            "First cellCell paragraph",
            "Cell paragraphSecond cell",
            "Host shared.Base",
        ] {
            let file = env.write_file("boundaries.lyx", &sample);
            let path = path_arg(&file);
            let set = env.run(&["set", path, HOST, "REPLACED", "--find", needle]);
            assert_eq!(set["code"], json!("NO_MATCH"), "{needle}: {set}");
            for selector in ["layout[Standard]:first", HOST] {
                let insert = env.run(&[
                    "insert",
                    path,
                    selector,
                    "split-after",
                    needle,
                    "--text",
                    " XXX",
                ]);
                assert_eq!(
                    insert["code"],
                    json!("SPLIT_NO_MATCH"),
                    "{selector}: {needle}: {insert}"
                );
                if selector == HOST {
                    assert!(
                        insert["message"]
                            .as_str()
                            .unwrap()
                            .contains("appears in none of them"),
                        "{needle}: {insert}"
                    );
                }
            }
            assert_eq!(fs::read_to_string(file).unwrap(), sample);
        }
    }

    for (needle, selector, expected) in [
        ("shared", "layout[Standard]:first", "Host REPLACED XXX."),
        ("Script prose", "inset[script superscript]", "REPLACED XXX"),
        (
            "First cell",
            "inset[Tabular] layout[Plain Layout]:first",
            "REPLACED XXX",
        ),
    ] {
        let file = env.write_file("editable.lyx", SAMPLE);
        let file = path_arg(&file);
        assert_success(&env.run(&["set", file, HOST, "REPLACED", "--find", needle]));
        let result = env.run(&[
            "insert",
            file,
            "layout[Standard]:first",
            "split-after",
            "REPLACED",
            "--text",
            " XXX",
        ]);
        assert_success(&result);
        assert_eq!(result["matched_nodes"], json!(1), "{result}");
        assert!(read(&env, file, selector).contains(expected));
        assert!(read(&env, file, "inset[Foot]").contains("Footnote shared."));
    }
}

#[test]
fn floated_tabular_is_only_reachable_through_a_direct_target() {
    let env = MutationSession::new();
    let file = env.write_file("floated.lyx", SAMPLE);
    let file = path_arg(&file);
    let body = read(&env, file, "body");
    assert!(
        body.contains("inset[Float table]") && !body.contains("Floated cell"),
        "{body}"
    );
    let set = env.run(&["set", file, HOST, "NEW", "--find", "Floated cell"]);
    assert_eq!(set["code"], json!("NO_MATCH"), "{set}");
    let insert = env.run(&[
        "insert",
        file,
        HOST,
        "split-after",
        "Floated cell",
        "--text",
        "!",
    ]);
    assert_eq!(insert["code"], json!("SPLIT_NO_MATCH"), "{insert}");
    assert_success(&env.run(&[
        "set",
        file,
        "inset[Float table]",
        "NEW",
        "--find",
        "Floated cell",
    ]));
    assert!(
        read(
            &env,
            file,
            "inset[Float table] inset[Tabular] layout[Plain Layout]"
        )
        .contains("NEW")
    );
}

#[test]
fn split_does_not_count_a_nested_footnote_as_a_duplicate() {
    let env = MutationSession::new();
    let file = env.write_file("duplicate.lyx", SAMPLE);
    let file = path_arg(&file);
    let result = env.run(&[
        "insert",
        file,
        "layout[Standard]:first",
        "split-after",
        "shared",
        "--text",
        " XXX",
    ]);
    assert_success(&result);
    assert!(read(&env, file, "layout[Standard]:first").contains("Host shared XXX."));
    assert!(read(&env, file, "inset[Foot]").contains("Footnote shared."));
}

#[test]
fn direct_footnote_prose_edits_work_with_tracking_and_style_scopes() {
    let source = SAMPLE
        .replace(
            "Footnote shared.",
            "\\emph on\nFootnote shared.\n\\emph default",
        )
        .replace(
            "\\language english",
            "\\language english\n\\author 1 \"Alice\"",
        );
    for tracked in [false, true] {
        let env = if tracked {
            MutationSession::tracked("Alice")
        } else {
            MutationSession::new()
        };
        for target in ["inset[Foot]", "inset[Foot] layout[Plain Layout]"] {
            let selector = format!("{target}:property(emph)");
            let file = env.write_file("direct.lyx", &source);
            let path = path_arg(&file);
            assert_success(&env.run(&["set", path, &selector, "REPLACED", "--find", "Footnote"]));
            assert_success(&env.run(&[
                "insert",
                path,
                &selector,
                "split-after",
                "shared",
                "--cite",
                "Key",
            ]));
            let prose = read(&env, path, "inset[Foot]");
            assert!(
                prose.contains("inset[CommandInset citation] (Key)"),
                "{prose}"
            );
            if tracked {
                assert!(prose.contains(r"\change_inserted{REPLACED}"), "{prose}");
                assert!(prose.contains(r"\change_deleted{Footnote}"), "{prose}");
            } else {
                assert!(prose.contains("REPLACED shared"), "{prose}");
            }
            let saved = fs::read_to_string(file).unwrap();
            assert!(saved.find("\\emph on").unwrap() < saved.find("REPLACED").unwrap());
            assert!(saved.find("key \"Key\"").unwrap() < saved.find("\\emph default").unwrap());
        }
    }
}

#[test]
fn mutation_and_snapshot_excerpts_show_inline_values() {
    let env = MutationSession::new();
    let file = env.write_lyx(
        "excerpts.lyx",
        r#"\begin_layout Standard
Start
\begin_inset CommandInset ref
LatexCommand ref
reference "fig:key"
\end_inset

\end_layout
"#,
        "",
    );
    let file = path_arg(&file);
    for args in [
        vec!["set", file, HOST, "Begin", "--find", "Start"],
        vec!["insert", file, HOST, "split-after", "Begin", "--text", "!"],
        vec!["delete", file, HOST],
    ] {
        let result = env.run(&args);
        assert_success(&result);
        let text = result["changes"][0]["text"]
            .as_str()
            .expect("mutation excerpt");
        assert!(
            text.contains("inset[CommandInset ref] (fig:key)"),
            "{result}"
        );
    }
    let undo = env.run(&["undo", file]);
    assert_eq!(undo["method"], json!("snapshot"), "{undo}");
    assert!(
        undo["changes"][0]["label"]
            .as_str()
            .unwrap()
            .contains("inset[CommandInset ref] (fig:key)"),
        "{undo}"
    );
}

#[path = "properties/insets.rs"]
mod generated;
