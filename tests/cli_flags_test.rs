//! A-1 / A-3 typed flags (023). CLI process seam.

mod common;

use common::{
    IsolatedHome, MutationSession, WorkDir, json_stdout, path_arg, run_cli, run_cli_no_home,
    run_cli_with,
};
use serde_json::json;
use std::fs;

fn err_code(out: &common::CliOutput) -> String {
    json_stdout(out)["code"].as_str().unwrap_or("").to_string()
}

fn err_message(out: &common::CliOutput) -> String {
    json_stdout(out)["message"]
        .as_str()
        .unwrap_or("")
        .to_string()
}

fn template_file(work: &WorkDir) -> std::path::PathBuf {
    let dest = work.path().join("doc.lyx");
    fs::copy(common::fixtures_root().join("my_template.lyx"), &dest).unwrap();
    dest
}

#[test]
fn version_flags_report_the_running_binary_version_without_state() {
    let work = WorkDir::new();
    for flag in ["--version", "-V"] {
        let out = run_cli_no_home(&[flag], work.path());
        assert_eq!(out.code, 0, "{}", out.stdout);
        assert_eq!(out.stdout, concat!("lq ", env!("CARGO_PKG_VERSION"), "\n"));
        assert!(out.stderr.is_empty());
    }
    assert!(!work.path().join(".lq").exists());
}

#[test]
fn help_takes_precedence_over_version() {
    let work = WorkDir::new();
    let help = run_cli_no_home(&["--help"], work.path());
    assert_eq!(help.code, 0);
    assert!(help.stdout.contains("lq --version"));
    for args in [["--version", "--help"], ["-h", "--version"]] {
        let out = run_cli_no_home(&args, work.path());
        assert_eq!(out.code, 0);
        assert_eq!(out.stdout, help.stdout);
    }
}

#[test]
fn version_flags_reject_values_and_are_top_level_only() {
    let work = WorkDir::new();
    let cases: &[(&[&str], &str)] = &[
        (
            &["--version=x"],
            "'--version' does not take a value. Run 'lq --version'.",
        ),
        (
            &["-V=x"],
            "'--version' does not take a value. Run 'lq --version'.",
        ),
        (
            &["--version", "extra"],
            "Unexpected argument 'extra' for '--version'. Run 'lq --version'.",
        ),
        (
            &["-V", "extra"],
            "Unexpected argument 'extra' for '--version'. Run 'lq --version'.",
        ),
        (
            &["read", "f.lyx", "--version"],
            "Unknown flag for 'read': --version.",
        ),
    ];
    for (args, message) in cases {
        let out = run_cli_no_home(args, work.path());
        assert_eq!(out.code, 1, "{args:?}");
        assert_eq!(err_code(&out), "INVALID_FLAG", "{args:?}");
        assert!(err_message(&out).starts_with(message), "{}", out.stdout);
    }
}

#[test]
fn switch_rejects_equals_false() {
    let home = IsolatedHome::new();
    let work = WorkDir::new();
    let file = template_file(&work);
    let out = run_cli_with(
        &["dump", path_arg(&file), "--toc=false"],
        &home,
        work.path(),
    );
    assert_eq!(err_code(&out), "INVALID_FLAG");
    assert!(err_message(&out).contains("--toc"));
    assert!(err_message(&out).contains("does not take a value"));
}

#[test]
fn switch_rejects_following_true() {
    let home = IsolatedHome::new();
    let work = WorkDir::new();
    let file = template_file(&work);
    let out = run_cli_with(
        &["read", path_arg(&file), "layout[Title]", "--count", "true"],
        &home,
        work.path(),
    );
    assert_eq!(err_code(&out), "INVALID_FLAG");
    assert!(err_message(&out).contains("Unexpected argument 'true'"));
}

#[test]
fn unknown_flag_does_not_eat_selector() {
    let home = IsolatedHome::new();
    let work = WorkDir::new();
    let file = template_file(&work);
    let out = run_cli_with(
        &["read", path_arg(&file), "--bogus", "layout[Title]"],
        &home,
        work.path(),
    );
    assert_eq!(err_code(&out), "INVALID_FLAG");
    let msg = err_message(&out);
    assert!(msg.contains("--bogus"), "{msg}");
    assert!(!msg.contains("layout[Title]"), "{msg}");
}

#[test]
fn extra_positional_on_init_is_rejected() {
    let home = IsolatedHome::new();
    let work = WorkDir::new();
    let out = run_cli_with(&["init", "leftover"], &home, work.path());
    assert_eq!(err_code(&out), "INVALID_FLAG");
    assert!(err_message(&out).contains("Unexpected argument 'leftover'"));
}

#[test]
fn extra_positional_on_dump_toc_is_rejected() {
    let home = IsolatedHome::new();
    let work = WorkDir::new();
    let file = template_file(&work);
    let out = run_cli_with(
        &["dump", path_arg(&file), "--toc", "leftover"],
        &home,
        work.path(),
    );
    assert_eq!(err_code(&out), "INVALID_FLAG");
    assert!(err_message(&out).contains("Unexpected argument 'leftover'"));
}

#[test]
fn extra_positional_on_read_is_rejected() {
    let home = IsolatedHome::new();
    let work = WorkDir::new();
    let file = template_file(&work);
    let out = run_cli_with(
        &["read", path_arg(&file), "layout[Title]", "leftover"],
        &home,
        work.path(),
    );
    assert_eq!(err_code(&out), "INVALID_FLAG");
    assert!(err_message(&out).contains("Unexpected argument 'leftover'"));
}

#[test]
fn toc_depth_space_minus_one_is_accepted() {
    let home = IsolatedHome::new();
    let work = WorkDir::new();
    let file = template_file(&work);
    let out = run_cli_with(
        &["dump", path_arg(&file), "--toc", "--depth", "-1"],
        &home,
        work.path(),
    );
    assert_eq!(out.code, 0, "{}", out.stdout);
}

#[test]
fn find_does_not_consume_replace_all() {
    let env = MutationSession::new();
    let file = env.template("find_flags.lyx");
    let result = env.run(&[
        "set",
        path_arg(&file),
        "layout[Title]",
        "x",
        "--find",
        "--replace-all",
    ]);
    assert_eq!(result["code"], "INVALID_FLAG");
    assert!(
        result["message"]
            .as_str()
            .unwrap_or("")
            .contains("'--find' requires a value"),
        "{result}"
    );
}

#[test]
fn double_dash_allows_a_positional_selector() {
    let home = IsolatedHome::new();
    let work = WorkDir::new();
    let file = template_file(&work);
    let out = run_cli_with(
        &["read", path_arg(&file), "--", "layout[Title]"],
        &home,
        work.path(),
    );
    assert_eq!(out.code, 0, "{}", out.stdout);
    assert_eq!(common::parse_cli_json(&out)["count"], 1);
}

#[test]
fn set_double_dash_treats_options_and_help_as_text() {
    let env = MutationSession::new();
    let file = env.template("set_endopt.lyx");
    for value in ["--find", "--help", "-h", "--rich", "--"] {
        let result = env.run(&["set", path_arg(&file), "layout[Title]", "--", value]);
        assert!(result.get("code").is_none(), "{result}");
        let read = env.run(&["read", path_arg(&file), "layout[Title]", "--text-only"]);
        assert!(read["text"].as_str().unwrap().contains(value), "{read}");
    }
}

#[test]
fn set_positional_minus_one() {
    let env = MutationSession::new();
    let file = env.template("set_minus.lyx");
    let result = env.run(&["set", path_arg(&file), "layout[Title]", "-1"]);
    assert!(result.get("code").is_none(), "{result}");
    let read = env.run(&["read", path_arg(&file), "layout[Title]", "--text-only"]);
    assert!(read["text"].as_str().unwrap_or("").contains("-1"), "{read}");
}

#[test]
fn insert_text_equals_looks_like_flag() {
    let env = MutationSession::new();
    let file = env.template("ins_eq.lyx");
    let result = env.run(&[
        "insert",
        path_arg(&file),
        "layout[Title]",
        "after",
        "--layout",
        "Standard",
        "--text=--find",
    ]);
    assert_eq!(result["matched_nodes"], json!(1), "{result}");
    let text = fs::read_to_string(&file).unwrap();
    assert!(text.contains("--find"), "{text}");
}

#[test]
fn insert_text_then_find_flag_is_missing_value() {
    let env = MutationSession::new();
    let file = env.template("ins_two.lyx");
    let result = env.run(&[
        "insert",
        path_arg(&file),
        "layout[Title]",
        "after",
        "--layout",
        "Standard",
        "--text",
        "--find",
    ]);
    assert_eq!(result["code"], "INVALID_FLAG");
    assert!(
        result["message"]
            .as_str()
            .unwrap_or("")
            .contains("'--text' requires a value"),
        "{result}"
    );
}

#[test]
fn read_count_before_file_still_works() {
    let home = IsolatedHome::new();
    let work = WorkDir::new();
    let file = template_file(&work);
    let out = run_cli_with(
        &["read", "--count", path_arg(&file), "layout[Title]"],
        &home,
        work.path(),
    );
    assert_eq!(out.code, 0, "{}", out.stdout);
    assert!(json_stdout(&out)["count"].is_object());
}

#[test]
fn dump_toc_after_file_still_works() {
    let home = IsolatedHome::new();
    let work = WorkDir::new();
    let file = template_file(&work);
    let out = run_cli_with(&["dump", path_arg(&file), "--toc"], &home, work.path());
    assert_eq!(out.code, 0, "{}", out.stdout);
}

#[test]
fn init_max_cache_entries_space_minus_one_is_range_error() {
    let out = run_cli(&["init", "--max-cache-entries", "-1"]);
    assert_eq!(err_code(&out), "INVALID_FLAG");
    assert!(err_message(&out).contains("max-cache-entries"));
}
