//! CLI skeleton (Deno `tests/cli_test.ts` help/init/unknown-command cases).

mod common;

use common::{IsolatedHome, WorkDir, json_stdout, run_cli, run_cli_with};
use lq::{HELP_PAGES, alias_of, find_by_reach, reach_of};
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

fn catalog_reaches() -> impl Iterator<Item = &'static str> {
    HELP_PAGES
        .iter()
        .filter(|p| p.id != "home")
        .map(|p| reach_of(p.id))
}

fn command_aliases() -> impl Iterator<Item = &'static str> {
    HELP_PAGES.iter().filter_map(|p| alias_of(p.id))
}

#[test]
fn cli_global_help_equals_lq_help() {
    let via_flag = run_cli(&["--help"]);
    let via_cmd = run_cli(&["help"]);
    assert_eq!(via_flag.code, 0, "{}", via_flag.stderr);
    assert_eq!(via_flag.stdout, via_cmd.stdout);
}

#[test]
fn cli_unknown_help_page_fails_with_an_actionable_message() {
    let out = run_cli(&["help", "nope"]);
    assert_eq!(out.code, 1);
    assert_eq!(err_code(&out), "UNKNOWN_HELP_PAGE");
    assert!(err_message(&out).contains("lq help"));
}

#[test]
fn cli_invalid_rich_value_fails() {
    let out = run_cli(&["help", "--rich=bogus"]);
    assert_eq!(err_code(&out), "INVALID_FLAG");
    assert!(err_message(&out).contains("--rich"));
}

#[test]
fn cli_every_help_page_is_reachable_via_lq_help_page() {
    for reach in catalog_reaches() {
        let out = run_cli(&["help", reach]);
        let title = find_by_reach(reach).unwrap().title;
        assert!(
            out.stdout.contains(title),
            "help page {reach} not reachable"
        );
    }
}

#[test]
fn cli_command_help_equals_lq_help_command() {
    for cmd in command_aliases() {
        let via_help = run_cli(&["help", cmd]);
        let via_flag = run_cli(&[cmd, "--help"]);
        assert_eq!(via_help.stdout, via_flag.stdout, "{cmd} alias mismatch");
    }
}

#[test]
fn cli_home_page_map_lists_every_page() {
    let out = run_cli(&["help"]);
    for reach in catalog_reaches() {
        assert!(
            out.stdout.contains(&format!("lq help {reach}")),
            "home map missing {reach}"
        );
    }
}

#[test]
fn cli_help_output_stays_plain_when_stdout_is_not_a_terminal() {
    for args in [
        &["help"] as &[&str],
        &["help", "read"],
        &["help", "--rich=auto"],
        &["help", "--rich=never"],
    ] {
        let out = run_cli(args);
        assert!(
            !out.stdout.contains("\x1b["),
            "ANSI leaked for '{}'",
            args.join(" ")
        );
    }
}

#[test]
fn cli_no_help_output_references_removed_selector_help() {
    for reach in catalog_reaches() {
        let out = run_cli(&["help", reach]);
        assert!(
            !out.stdout.contains("lq selector --help"),
            "{reach} references lq selector --help"
        );
    }
}

#[test]
fn cli_unknown_command_recommends_home_help() {
    let out = run_cli(&["unknown", "file.lyx", "layout"]);
    assert_eq!(err_code(&out), "UNKNOWN_COMMAND");
    assert!(err_message(&out).contains("lq help"));
}

#[test]
fn cli_unknown_command_with_one_file_arg_reports_unknown_command() {
    let out = run_cli(&["unknown", "file.lyx"]);
    assert_eq!(err_code(&out), "UNKNOWN_COMMAND");
    assert!(
        !err_message(&out).contains("MISSING_SELECTOR") && err_code(&out) != "MISSING_SELECTOR"
    );
}

#[test]
fn cli_unknown_command_alone_reports_unknown_command() {
    let out = run_cli(&["unknown"]);
    assert_eq!(err_code(&out), "UNKNOWN_COMMAND");
}

#[test]
fn cli_init_reject_invalid_refresh_mode() {
    let out = run_cli(&["init", "--refresh", "invalid"]);
    assert_eq!(err_code(&out), "INVALID_FLAG");
    assert!(err_message(&out).contains("refresh"));
}

#[test]
fn cli_init_reject_invalid_track_changes() {
    let out = run_cli(&["init", "--track-changes", "invalid"]);
    assert_eq!(err_code(&out), "INVALID_FLAG");
    assert!(err_message(&out).contains("track-changes"));
}

#[test]
fn cli_init_rejects_empty_and_whitespace_only_author_names() {
    let home = IsolatedHome::new();
    let layouts = WorkDir::new();
    let work = WorkDir::new();
    for value in ["", "   ", "\t"] {
        let out = run_cli_with(
            &[
                "init",
                "--layouts-dir",
                layouts.path().to_str().unwrap(),
                "--author-name",
                value,
            ],
            &home,
            work.path(),
        );
        assert_eq!(err_code(&out), "INVALID_FLAG", "{value:?}");
        assert!(err_message(&out).contains("author-name"));
        assert!(
            !work.path().join(".lq/config.json").is_file(),
            "invalid author must not create config"
        );
    }
}

#[test]
fn cli_init_rejects_malformed_max_cache_entries_values() {
    for value in ["7x", "1.5", "1e2", "-1"] {
        let out = run_cli(&["init", "--max-cache-entries", value]);
        assert_eq!(err_code(&out), "INVALID_FLAG", "{value}");
        assert!(err_message(&out).contains("max-cache-entries"));
        assert!(err_message(&out).contains(value));
    }
    let out = run_cli(&["init", "--max-cache-entries=-1"]);
    assert_eq!(err_code(&out), "INVALID_FLAG");
    assert!(err_message(&out).contains("max-cache-entries"));
    assert!(err_message(&out).contains("-1"));
}

#[test]
fn cli_init_accepts_exact_max_cache_entries_integers() {
    let home = IsolatedHome::new();
    let layouts = WorkDir::new();
    let work = WorkDir::new();
    for value in ["0", "7"] {
        let out = run_cli_with(
            &[
                "init",
                "--global",
                "--layouts-dir",
                layouts.path().to_str().unwrap(),
                "--max-cache-entries",
                value,
            ],
            &home,
            work.path(),
        );
        assert_eq!(out.code, 0, "{}", out.stdout);
        let config: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(home.path().join(".lq/config.json")).unwrap())
                .unwrap();
        assert_eq!(config["maxCacheEntries"], value.parse::<u64>().unwrap());
    }
}

#[test]
fn cli_init_reject_nonexistent_layouts_dir() {
    let out = run_cli(&["init", "--layouts-dir", "/nonexistent/path/12345"]);
    assert_eq!(err_code(&out), "DIR_NOT_FOUND");
}

#[test]
fn cli_init_success_with_fake_home() {
    let home = IsolatedHome::new();
    let project = WorkDir::new();
    let layouts = WorkDir::new();
    let out = run_cli_with(
        &["init", "--layouts-dir", layouts.path().to_str().unwrap()],
        &home,
        project.path(),
    );
    assert_eq!(out.code, 0, "{}", out.stdout);
    let config: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(project.path().join(".lq/config.json")).unwrap())
            .unwrap();
    assert_eq!(
        config["layoutsDir"].as_str().unwrap(),
        layouts.path().to_str().unwrap()
    );
    assert_eq!(config["refresh"], "none");
    assert_eq!(config["trackChanges"], true);
}

#[test]
fn cli_init_without_layouts_dir_omits_overlay_and_explains_policy() {
    let home = IsolatedHome::new();
    let project = WorkDir::new();
    let out = run_cli_with(
        &["init", "--author-name", "policy tester"],
        &home,
        project.path(),
    );
    assert_eq!(out.code, 0, "{}", out.stdout);
    let v = json_stdout(&out);
    let config: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(project.path().join(".lq/config.json")).unwrap())
            .unwrap();
    assert!(config.get("layoutsDir").is_none());
    assert_eq!(config["authorName"], "policy tester");
    assert_eq!(v["layoutSearch"], "user → system → LocalLayout");
    assert!(v["layoutRoots"]["system"].is_string());
    assert!(v["layoutRoots"]["overlay"].is_null());
}

#[test]
fn cli_init_refresh_save_reload_succeeds() {
    let home = IsolatedHome::new();
    let layouts = WorkDir::new();
    let work = WorkDir::new();
    let out = run_cli_with(
        &[
            "init",
            "--global",
            "--layouts-dir",
            layouts.path().to_str().unwrap(),
            "--refresh",
            "save-reload",
        ],
        &home,
        work.path(),
    );
    assert_eq!(out.code, 0, "{}", out.stdout);
    assert_eq!(json_stdout(&out)["data"]["refresh"], "save-reload");
}

#[test]
fn cli_section_scope_and_selective_undo_acceptance_check() {
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/Synthetic/review_scope.lyx");
    let source = fs::read_to_string(&fixture).unwrap();

    // (S, layouts, hits, replacements, marks_after_set, marks_after_undo)
    let cases = [
        ("layout[Standard]", 4usize, 4usize, 3usize, 6usize, 2usize),
        ("layout", 6, 4, 4, 8, 0),
        ("layout[Standard]:not(inset[Foot])", 3, 2, 2, 4, 2),
        ("layout[Plain Layout]", 2, 2, 2, 4, 0),
    ];

    for (arm, layouts, hits, replacements, marks_after_set, marks_after_undo) in cases {
        let home = IsolatedHome::new();
        let work = WorkDir::new();
        let file = work.path().join("review_scope.lyx");
        fs::write(&file, &source).unwrap();
        let file_arg = file.to_str().unwrap();

        let init = run_cli_with(
            &[
                "init",
                "--track-changes",
                "on",
                "--refresh",
                "none",
                "--author-name",
                "Alice",
            ],
            &home,
            work.path(),
        );
        assert_eq!(init.code, 0, "{arm}: {}", init.stdout);

        let selector = format!("layout[Section]:first ~ {arm}:until(layout[Section])");

        let count_out = run_cli_with(
            &["read", file_arg, &selector, "--count"],
            &home,
            work.path(),
        );
        assert_eq!(count_out.code, 0, "{arm}: {}", count_out.stdout);
        let layout_total: usize = json_stdout(&count_out)["count"]
            .as_object()
            .unwrap()
            .values()
            .map(|v| v.as_u64().unwrap() as usize)
            .sum();
        assert_eq!(layout_total, layouts, "{arm}: read --count");

        let find_out = run_cli_with(
            &["find", file_arg, "OLD", "--scope", &selector, "--count"],
            &home,
            work.path(),
        );
        assert_eq!(find_out.code, 0, "{arm}: {}", find_out.stdout);
        assert_eq!(
            json_stdout(&find_out)["count"].as_u64().unwrap() as usize,
            hits,
            "{arm}: find --scope --count"
        );

        let set_out = run_cli_with(
            &["set", file_arg, &selector, "NEW", "--find", "OLD"],
            &home,
            work.path(),
        );
        assert_eq!(set_out.code, 0, "{arm}: {}", set_out.stdout);
        assert_eq!(
            json_stdout(&set_out)["modified_nodes"].as_u64().unwrap() as usize,
            replacements,
            "{arm}: set modified_nodes"
        );

        let changes_after_set = run_cli_with(&["outline", file_arg, "change"], &home, work.path());
        assert_eq!(
            changes_after_set.code, 0,
            "{arm}: {}",
            changes_after_set.stdout
        );
        assert_eq!(
            json_stdout(&changes_after_set)["items"]
                .as_array()
                .unwrap()
                .len(),
            marks_after_set,
            "{arm}: marks after set"
        );

        let undo_out = run_cli_with(&["undo", file_arg, &selector], &home, work.path());
        assert_eq!(undo_out.code, 0, "{arm}: {}", undo_out.stdout);

        let changes_after_undo = run_cli_with(&["outline", file_arg, "change"], &home, work.path());
        assert_eq!(
            changes_after_undo.code, 0,
            "{arm}: {}",
            changes_after_undo.stdout
        );
        let remaining = json_stdout(&changes_after_undo)["items"]
            .as_array()
            .unwrap()
            .clone();
        assert_eq!(remaining.len(), marks_after_undo, "{arm}: marks after undo");

        if marks_after_undo == 2 {
            let expected_at = "inset[Tabular]:nth-match(1) inset[Text] layout[Plain Layout]";
            assert_eq!(remaining[0]["at"], expected_at, "{arm}: cell at[0]");
            assert_eq!(remaining[1]["at"], expected_at, "{arm}: cell at[1]");

            let clear_cell = run_cli_with(&["undo", file_arg, expected_at], &home, work.path());
            assert_eq!(clear_cell.code, 0, "{arm}: {}", clear_cell.stdout);

            let after_cell = run_cli_with(&["outline", file_arg, "change"], &home, work.path());
            assert_eq!(after_cell.code, 0, "{arm}: {}", after_cell.stdout);
            assert_eq!(
                json_stdout(&after_cell)["items"].as_array().unwrap().len(),
                0,
                "{arm}: marks after cell undo"
            );
        }

        let results_check = run_cli_with(
            &[
                "read",
                file_arg,
                "layout[Section]:contains(Results):first ~ layout[Standard]",
                "--text-only",
            ],
            &home,
            work.path(),
        );
        assert_eq!(results_check.code, 0, "{arm}: {}", results_check.stdout);
        assert!(
            json_stdout(&results_check)["text"]
                .as_str()
                .unwrap()
                .contains("OLD"),
            "{arm}: Results section must still contain OLD"
        );
    }
}
