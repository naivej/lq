//! Shared mutation preamble (Deno `tests/mutation_test.ts` + DL127 F5b).

mod common;

use common::{
    IsolatedHome, MutationSession, WorkDir, json_stdout, json_warnings, path_arg, run_cli_with,
};
use serde_json::json;
use std::fs;

const MINI_DOC: &str = "#LyX 2.5 created this file.\n\
\\begin_document\n\\begin_header\n\\author 1 \"Alice\"\n\\end_header\n\
\\begin_body\n\\begin_layout Standard\nHello world\n\\end_layout\n\\end_body\n\\end_document\n";

fn code(v: &serde_json::Value) -> &str {
    v["code"].as_str().unwrap_or("")
}

fn message(v: &serde_json::Value) -> &str {
    v["message"].as_str().unwrap_or("")
}

#[test]
fn same_name_reviewers_block_tracked_writes_and_replay_in_both_header_orders() {
    let first = "\\author 11 \"Alex\" first@example.org\n";
    let second = "\\author -22 \"Alex\" second@example.org\n";
    for header in [format!("{first}{second}"), format!("{second}{first}")] {
        let env = MutationSession::with_config(json!({"authorName": "Alex"}));
        let file = env.write_lyx(
            "reviewers.lyx",
            "\\begin_layout Standard\nBody\n\\change_inserted 11 10\nfirst\n\\change_inserted -22 20\nsecond\n\\change_unchanged\n\\end_layout\n\\begin_layout Standard\nSeed\n\\end_layout\n",
            &header,
        );
        let p = path_arg(&file);
        let original = fs::read(&file).unwrap();
        let edit = env.run(&["set", p, "layout[Standard]:last", "Updated"]);
        assert_eq!(edit["modified_nodes"], 1, "{edit}");
        let before = fs::read(&file).unwrap();
        let changes = env.run(&["outline", p, "change"]);
        assert_eq!(changes["items"][0]["author"], 11);
        assert_eq!(changes["items"][1]["author"], -22);
        // Selective undo needs an identity even with tracking off.
        assert_eq!(code(&env.run(&["undo", p, "layout"])), "AMBIGUOUS_AUTHOR");
        env.run(&["init", "--global", "--track-changes", "on"]);
        for args in [
            &["undo", p, "layout", "first"][..],
            &["set", p, "layout", "NEW", "--find", "Body"],
            &["delete", p, "layout"],
            &[
                "insert",
                p,
                "layout:first",
                "after",
                "--layout",
                "Standard",
                "--text",
                "New",
            ],
        ] {
            let error = env.run(args);
            assert_eq!(code(&error), "AMBIGUOUS_AUTHOR", "{args:?} {error}");
            for hint in [
                "Alex",
                "-22, 11",
                "cannot tell which changes",
                "property[author]",
            ] {
                assert!(message(&error).contains(hint), "{error}");
            }
            assert_author_recovery_hint(&error);
            assert_eq!(fs::read(&file).unwrap(), before);
        }
        assert_eq!(env.run(&["undo", p])["method"], "snapshot");
        assert_eq!(fs::read(&file).unwrap(), original);
    }
}

fn assert_author_recovery_hint(error: &serde_json::Value) {
    for hint in [
        "--author-name Alex1",
        "future edits",
        "earlier changes",
        "accept or reject",
        "LyX",
        "save",
    ] {
        assert!(message(error).contains(hint), "missing {hint}: {error}");
    }
    assert!(!message(error).contains("--author-id"), "{error}");
}

#[test]
fn generated_id_collisions_refuse_writes_without_claiming_old_changes_or_replacing_the_snapshot() {
    for (header, reason) in [
        ("\\author 2088930575 \"Sam\" sam@example.org\n", "Sam"),
        (
            "\\author 2088930575 \"Alex\"\n\\author 2088930575 \"Sam\"\n",
            "conflicting",
        ),
        ("\\author 2088930575 \"Alex\" Reviewer\"\n", "unreadable"),
        ("", "no author record"),
    ] {
        let env = MutationSession::with_config(json!({"authorName": "Alex"}));
        let file = env.write_lyx(
            "occupied.lyx",
            "\\begin_layout Standard\n\\change_inserted 2088930575 10\nPrevious\n\\change_unchanged\n\\end_layout\n\\begin_layout Standard\nCurrent\n\\end_layout\n",
            header,
        );
        let p = path_arg(&file);
        let original = fs::read(&file).unwrap();
        let edit = env.run(&["set", p, "layout:last", "Updated"]);
        assert_eq!(edit["modified_nodes"], 1, "{edit}");
        let before = fs::read(&file).unwrap();
        env.run(&["init", "--global", "--track-changes", "on"]);
        let replay = env.run(&["undo", p, "layout"]);
        assert_eq!(replay["undone_changes"], 0, "{replay}");
        assert_eq!(fs::read(&file).unwrap(), before);
        for args in [
            &["set", p, "layout:last", "New"][..],
            &["delete", p, "layout:last"],
            &[
                "insert",
                p,
                "layout:last",
                "after",
                "--layout",
                "Standard",
                "--text",
                "New",
            ],
        ] {
            let error = env.run(args);
            assert_eq!(code(&error), "AUTHOR_ID_COLLISION", "{args:?} {error}");
            for hint in ["Alex", "2088930575", reason] {
                assert!(message(&error).contains(hint), "{error}");
            }
            assert_author_recovery_hint(&error);
            assert_eq!(fs::read(&file).unwrap(), before);
        }
        assert_eq!(env.run(&["undo", p])["method"], "snapshot");
        assert_eq!(fs::read(&file).unwrap(), original);
    }
}

#[test]
fn a_unique_saved_id_takes_priority_over_the_name_hash_for_edits_and_undo() {
    let env = MutationSession::tracked("Alex");
    let file = env.write_lyx(
        "legacy.lyx",
        "\\begin_layout Standard\nBody\n\\change_inserted 2088930575 10\nSam\n\\change_unchanged\n\\end_layout\n",
        "\\author 2088930575 \"Sam\"\n\\author -22 \"Alex\" alex@example.org\n\\author -22 \"Alex\" alex@example.org\n",
    );
    let p = path_arg(&file);
    let edit = env.run(&["set", p, "layout", "Text", "--find", "Body"]);
    assert_eq!(edit["modified_nodes"], 1, "{edit}");
    let changes = env.run(&["outline", p, "change"]);
    assert_eq!(changes["items"][0]["author"], -22);
    assert_eq!(changes["items"][1]["author"], -22);
    assert_eq!(env.run(&["undo", p, "layout"])["undone_changes"], 2);
    let changes = env.run(&["outline", p, "change"]);
    assert_eq!(changes["items"].as_array().unwrap().len(), 1);
    assert_eq!(changes["items"][0]["author"], 2088930575);
}

#[test]
fn a_new_name_only_rejects_that_names_saved_changes() {
    let env = MutationSession::tracked("Alex1");
    let file = env.write_lyx(
        "renamed.lyx",
        "\\begin_layout Standard\nBody\n\\change_inserted 11 1\nFirst\n\\change_inserted 22 2\nSecond\n\\change_unchanged\n\\end_layout\n",
        "\\author 11 \"Alex\"\n\\author 22 \"Alex\"\n",
    );
    let p = path_arg(&file);
    let before = fs::read(&file).unwrap();
    assert_eq!(env.run(&["undo", p, "layout"])["undone_changes"], 0);
    assert_eq!(fs::read(&file).unwrap(), before);
    assert_eq!(
        env.run(&["set", p, "layout", "Text", "--find", "Body"])["modified_nodes"],
        1
    );
    assert_eq!(env.run(&["undo", p, "layout"])["undone_changes"], 2);
    let changes = env.run(&["outline", p, "change"]);
    assert_eq!(changes["items"].as_array().unwrap().len(), 2);
    assert_eq!(changes["items"][0]["author"], 11);
    assert_eq!(changes["items"][1]["author"], 22);
}

#[test]
fn insert_and_delete_use_the_same_new_signed_id_in_separate_documents() {
    let env = MutationSession::tracked("Reviewer");
    for (command, options, marker) in [
        (
            "insert",
            &["after", "--layout", "Standard", "--text", "New"][..],
            "inserted",
        ),
        ("delete", &[][..], "deleted"),
    ] {
        let file = env.write_file(&format!("{command}.lyx"), MINI_DOC);
        let mut args = vec![command, path_arg(&file), "layout[Standard]"];
        args.extend_from_slice(options);
        let result = env.run(&args);
        assert!(result.get("code").is_none(), "{result}");
        let saved = fs::read_to_string(&file).unwrap();
        assert!(
            saved.contains("\\author -1570135218 \"Reviewer\""),
            "{saved}"
        );
        assert!(
            saved.contains(&format!("\\change_{marker} -1570135218 ")),
            "{saved}"
        );
    }
}

#[test]
fn property_only_edits_do_not_claim_an_author_even_when_tracking_is_enabled() {
    let env = MutationSession::tracked("Alex");
    let body = "\\begin_layout Standard\nBody\n\\end_layout\n";
    let raw = env.write_file("emphasis.raw", "\\emph on\n");
    for authors in ["", "\\author 1 \"Alex\"\n\\author 2 \"Alex\"\n"] {
        let file = env.write_lyx(
            "properties.lyx",
            body,
            &format!("\\language english\n{authors}"),
        );
        let p = path_arg(&file);
        let before = fs::read_to_string(&file).unwrap();
        let set = env.run(&["set", p, "header property[language]", "french"]);
        assert_eq!(set["modified_nodes"], 1, "{set}");
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            before.replace("english", "french")
        );
        let insert = env.run(&[
            "insert",
            p,
            "layout[Standard] text:first",
            "before",
            "--raw-file",
            path_arg(&raw),
        ]);
        assert!(insert.get("code").is_none(), "{insert}");
        let saved = fs::read_to_string(&file).unwrap();
        assert_eq!(
            saved,
            before
                .replace("english", "french")
                .replace("Body", "\\emph on\nBody")
        );
    }
}

#[test]
fn tracked_commands_do_not_offer_an_author_id_override() {
    let env = MutationSession::tracked("Alice");
    for page in lq::HELP_PAGES {
        assert!(
            !lq::render_page_text(page).contains("--author-id"),
            "{}",
            page.id
        );
    }
    let file = env.write_file("no-override.lyx", MINI_DOC);
    let p = path_arg(&file);
    for args in [
        &["undo", p, "layout", "--author-id", "1"][..],
        &["set", p, "layout", "X", "--author-id=1"],
        &[
            "insert",
            p,
            "layout",
            "after",
            "--text",
            "X",
            "--author-id",
            "1",
        ],
        &["delete", p, "layout", "--author-id", "1"],
        &["table", p, "add-row", "--author-id", "1"],
    ] {
        assert_eq!(code(&env.run(args)), "INVALID_FLAG", "{args:?}");
    }
    assert_eq!(fs::read_to_string(&file).unwrap(), MINI_DOC);
}

#[test]
fn mutation_engine_guard_core_document_nodes() {
    let env = MutationSession::new();
    let file = env.template("temp_guard_test.lyx");
    let p = path_arg(&file);
    let delete = env.run(&["delete", p, "body"]);
    assert_eq!(code(&delete), "INVALID_CONTEXT");
    let set = env.run(&["set", p, "document", "foo"]);
    assert_eq!(code(&set), "INVALID_CONTEXT");
}

#[test]
fn mutation_missing_selector_errors() {
    let env = MutationSession::new();
    let file = env.template("temp_missing_sel.lyx");
    let p = path_arg(&file);
    let out = env.run(&["set", p]);
    assert_eq!(code(&out), "MISSING_SELECTOR");
    assert!(message(&out).contains("CSS selector is required"));
}

#[test]
fn dl87_f7_unknown_and_misapplied_flags_hard_error_before_mutating() {
    let env = MutationSession::new();
    let file = env.write_lyx(
        "temp_dl87_f7_flags.lyx",
        "\\begin_layout Standard\nHello\n\\end_layout\n",
        "",
    );
    let p = path_arg(&file);
    let misapplied = env.run(&[
        "set",
        p,
        "layout[Standard]",
        "World",
        "--track-changes",
        "off",
    ]);
    assert_eq!(code(&misapplied), "INVALID_FLAG");
    assert!(message(&misapplied).contains("--track-changes is an 'init' flag"));
    assert!(message(&misapplied).contains("lq init --track-changes off"));
    let bogus = env.run(&["set", p, "layout[Standard]", "World", "--bogus-flag"]);
    assert_eq!(code(&bogus), "INVALID_FLAG");
    assert!(message(&bogus).contains("Unknown flag"));
    let stray = env.run(&["delete", p, "layout[Standard]", "--bogus-flag"]);
    assert_eq!(code(&stray), "INVALID_FLAG");
    let text = fs::read_to_string(&file).unwrap();
    assert!(!text.contains("World"), "no mutation may occur");
    assert!(text.contains("Hello"));
}

#[test]
fn dl88_f3_invalid_flag_error_carries_no_warnings() {
    let env = MutationSession::new();
    let file = env.write_lyx(
        "temp_dl88_f3_warnings.lyx",
        "\\begin_layout Standard\nAlpha\n\\end_layout\n\
         \\begin_layout Standard\nBeta\n\\end_layout\n",
        "",
    );
    let before = fs::read_to_string(&file).unwrap();
    let result = env.run(&[
        "set",
        path_arg(&file),
        "layout[Standard]",
        "X",
        "--track-changes",
        "off",
    ]);
    assert_eq!(code(&result), "INVALID_FLAG");
    assert!(
        json_warnings(&result).is_empty(),
        "an error response must not carry the blast-radius warning (D4-a)"
    );
    assert_eq!(fs::read_to_string(&file).unwrap(), before);
}

#[test]
fn dl85_f5_tracked_mutation_on_headerless_document_hard_errors() {
    let env = MutationSession::tracked("Alice");
    let file = env.write_file(
        "temp_dl85_f5_headerless.lyx",
        "#LyX 2.5 created this file.\n\
         \\begin_document\n\\begin_body\n\\begin_layout Standard\nHello\n\\end_layout\n\\end_body\n\\end_document\n",
    );
    let result = env.run(&[
        "set",
        path_arg(&file),
        "layout[Standard]",
        "NEW",
        "--find",
        "Hello",
    ]);
    assert_eq!(code(&result), "TRACKING_HEADER_MISSING");
    let text = fs::read_to_string(&file).unwrap();
    assert!(
        !text.contains("\\change_"),
        "no tracked markers may be written (test_report_36 F5)"
    );
}

#[test]
fn dl85_f5_untracked_mutation_on_headerless_document_still_works() {
    let env = MutationSession::new();
    let file = env.write_file(
        "temp_dl85_f5_untracked.lyx",
        "#LyX 2.5 created this file.\n\
         \\begin_document\n\\begin_body\n\\begin_layout Standard\nHello\n\\end_layout\n\\end_body\n\\end_document\n",
    );
    let result = env.run(&[
        "set",
        path_arg(&file),
        "layout[Standard]",
        "NEW",
        "--find",
        "Hello",
    ]);
    assert_eq!(result["modified_nodes"], json!(1));
    assert!(fs::read_to_string(&file).unwrap().contains("NEW"));
}

#[test]
fn blast_radius_warning_on_multi_match_set() {
    let env = MutationSession::new();
    let file = env.write_lyx(
        "temp_blast.lyx",
        "\\begin_layout Standard\nAlpha\n\\end_layout\n\
         \\begin_layout Standard\nBeta\n\\end_layout\n",
        "",
    );
    let p = path_arg(&file);
    let result = env.run(&["set", p, "layout[Standard]", "X"]);
    assert_eq!(result["modified_nodes"], json!(2));
    let warnings = json_warnings(&result);
    assert!(
        warnings
            .iter()
            .any(|w| w.contains("Selector matches 2 nodes")
                && w.contains("lq undo")
                && w.contains(p)),
        "expected blast-radius warning, got {warnings:?}"
    );
}

#[test]
fn refresh_pre_error_disconnect_aborts_before_write() {
    let env = MutationSession::with_config(json!({ "refresh": "save-reload" }));
    let file = env.write_lyx(
        "temp_refresh_pre.lyx",
        "\\begin_layout Standard\nHello\n\\end_layout\n",
        "",
    );
    let before = fs::read_to_string(&file).unwrap();
    let bogus = env.work.path().join("no-lyx-socket");
    let result = env.run_env(
        &["set", path_arg(&file), "layout[Standard]", "Changed"],
        &[("LYXSOCKET", path_arg(&bogus))],
    );
    assert_eq!(code(&result), "REFRESH_PRE_ERROR");
    assert!(message(&result).contains("Cannot connect to LyX"));
    assert_eq!(fs::read_to_string(&file).unwrap(), before);
}

#[test]
fn dl127_f5b_configless_local_lq_warns_on_mutation() {
    let project = WorkDir::new();
    fs::create_dir_all(project.path().join(".lq")).unwrap();
    let file = project.path().join("doc.lyx");
    fs::write(&file, MINI_DOC).unwrap();
    let home = IsolatedHome::new();
    let result = json_stdout(&run_cli_with(
        &["set", path_arg(&file), "layout[Standard]", "Changed"],
        &home,
        project.path(),
    ));
    assert_eq!(result["modified_nodes"], json!(1));
    let warnings = json_warnings(&result);
    assert!(
        warnings.iter().any(|w| w.contains("has no config.json")),
        "expected missing-config warning, got: {warnings:?}"
    );
    assert!(
        fs::read_to_string(&file)
            .unwrap()
            .contains("\\change_inserted"),
        "defaults applied: tracking on"
    );
}

#[test]
fn dl127_f5b_configured_local_scope_does_not_warn() {
    let project = WorkDir::new();
    fs::create_dir_all(project.path().join(".lq")).unwrap();
    fs::write(
        project.path().join(".lq/config.json"),
        json!({ "refresh": "none", "trackChanges": true, "authorName": "Local" }).to_string(),
    )
    .unwrap();
    let file = project.path().join("doc.lyx");
    fs::write(&file, MINI_DOC).unwrap();
    let home = IsolatedHome::new();
    let result = json_stdout(&run_cli_with(
        &["set", path_arg(&file), "layout[Standard]", "Changed"],
        &home,
        project.path(),
    ));
    assert_eq!(result["modified_nodes"], json!(1));
    assert!(
        !json_warnings(&result)
            .iter()
            .any(|w| w.contains("config.json")),
        "{:?}",
        json_warnings(&result)
    );
}

#[test]
fn dl127_f5b_init_in_configless_local_scope_does_not_warn() {
    let project = WorkDir::new();
    fs::create_dir_all(project.path().join(".lq")).unwrap();
    let home = IsolatedHome::new();
    let result = json_stdout(&run_cli_with(&["init"], &home, project.path()));
    assert_eq!(result["action"], "created");
    assert!(
        !json_warnings(&result)
            .iter()
            .any(|w| w.contains("config.json")),
        "{:?}",
        json_warnings(&result)
    );
}

#[test]
fn dl127_f5b_global_scope_without_config_does_not_warn() {
    let work = WorkDir::new();
    let file = work.path().join("doc.lyx");
    fs::write(&file, MINI_DOC).unwrap();
    let home = IsolatedHome::new();
    let result = json_stdout(&run_cli_with(
        &["set", path_arg(&file), "layout[Standard]", "Changed"],
        &home,
        work.path(),
    ));
    assert_eq!(result["modified_nodes"], json!(1));
    assert!(
        !json_warnings(&result)
            .iter()
            .any(|w| w.contains("config.json")),
        "{:?}",
        json_warnings(&result)
    );
}

#[test]
fn dl127_f5b_unreadable_local_config_warns_and_defaults_apply() {
    let project = WorkDir::new();
    fs::create_dir_all(project.path().join(".lq")).unwrap();
    fs::write(project.path().join(".lq/config.json"), "not valid json {{").unwrap();
    let file = project.path().join("doc.lyx");
    fs::write(&file, MINI_DOC).unwrap();
    let home = IsolatedHome::new();
    let result = json_stdout(&run_cli_with(
        &["set", path_arg(&file), "layout[Standard]", "Changed"],
        &home,
        project.path(),
    ));
    assert_eq!(result["modified_nodes"], json!(1));
    let warnings = json_warnings(&result);
    assert!(
        warnings.iter().any(|w| w.contains("could not be read")),
        "expected unreadable-config warning, got: {warnings:?}"
    );
    assert!(
        fs::read_to_string(&file)
            .unwrap()
            .contains("\\change_inserted"),
        "defaults applied: tracking on"
    );
}

#[test]
fn cross_node_contains() {
    let env = MutationSession::new();
    let file = env.copy_fixture(
        "PerDevLog/test_report_33_repro.lyx",
        "temp_cross_contains.lyx",
    );
    let result = env.run(&[
        "read",
        path_arg(&file),
        "layout:contains('Compared to the literature, we find')",
        "--count",
    ]);
    assert_eq!(result["count"]["layout[Standard]"], json!(1));
}

#[test]
fn f2_contains_still_matches_across_a_formatting_property() {
    let env = MutationSession::new();
    let file = env.write_lyx(
        "temp_f2_contains_emph.lyx",
        r"\begin_layout Standard
Alpha 
\emph on
Beta
\emph default
Gamma
\end_layout
",
        "",
    );
    let result = env.run(&[
        "read",
        path_arg(&file),
        "layout:contains('Alpha Beta')",
        "--count",
    ]);
    assert_eq!(result["count"]["layout[Standard]"], json!(1));
}
