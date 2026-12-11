//! Project state CLI (Deno `tests/project_state_test.ts` init cases).

mod common;

use common::{
    IsolatedHome, MutationSession, WorkDir, fixtures_root, json_stdout, path_arg, run_cli_no_home,
    run_cli_with,
};
use std::fs;

#[test]
fn init_rejects_an_unrepresentable_author_name_without_changing_config() {
    let project = WorkDir::new();
    let home = IsolatedHome::new();
    let config = project.path().join(".lq/config.json");
    let created = run_cli_with(&["init"], &home, project.path());
    assert_eq!(created.code, 0, "{}", created.stdout);
    let before = fs::read(&config).unwrap();

    let rejected = run_cli_with(
        &["init", "--author-name", r#"Jane "J." Doe"#],
        &home,
        project.path(),
    );

    assert_eq!(rejected.code, 1, "{}", rejected.stdout);
    assert_eq!(json_stdout(&rejected)["code"], "INVALID_FLAG");
    assert_eq!(fs::read(&config).unwrap(), before);
}

#[test]
fn legacy_invalid_author_config_only_blocks_operations_that_use_the_author() {
    let name = r#"Jane "J." Doe"#;
    let env = MutationSession::tracked(name);
    let file = env.write_lyx(
        "author.lyx",
        "\\begin_layout Standard\nOriginal sentence.\n\\end_layout\n",
        "\\textclass article\n",
    );
    let file_arg = path_arg(&file);
    let before = fs::read(&file).unwrap();

    assert_eq!(env.run(&["read", file_arg, "layout"])["count"], 1);
    let rejected = env.run(&["set", file_arg, "layout", "Rewritten"]);
    assert_eq!(rejected["code"], "INVALID_CONFIG");
    assert!(
        rejected["message"]
            .as_str()
            .unwrap()
            .contains("--author-name")
    );
    assert_eq!(fs::read(&file).unwrap(), before);

    let untracked = MutationSession::with_config(serde_json::json!({ "authorName": name }));
    let written = untracked.run(&["set", file_arg, "layout", "Rewritten"]);
    assert!(written.get("code").is_none(), "{written}");
    let rewritten = fs::read(&file).unwrap();
    let rejected_replay = untracked.run(&["undo", file_arg, "layout"]);
    assert_eq!(rejected_replay["code"], "INVALID_CONFIG");
    assert_eq!(fs::read(&file).unwrap(), rewritten);

    let undone = untracked.run(&["undo", file_arg]);
    assert_eq!(undone["method"], "snapshot", "{undone}");
    assert_eq!(fs::read(&file).unwrap(), before);
}

#[test]
fn cli_local_init_creates_local_config_without_copying_global_values() {
    let project = WorkDir::new();
    fs::create_dir_all(project.path().join(".lq")).unwrap();
    fs::create_dir_all(project.path().join("src")).unwrap();
    let home = IsolatedHome::new();
    let layouts = WorkDir::new();
    fs::write(
        home.path().join(".lq/config.json"),
        serde_json::json!({
            "layoutsDir": layouts.path().to_string_lossy(),
            "refresh": "reload",
            "trackChanges": false,
            "maxCacheEntries": 7,
            "authorName": "global user",
        })
        .to_string(),
    )
    .unwrap();

    let created = run_cli_with(
        &["init", "--layouts-dir", layouts.path().to_str().unwrap()],
        &home,
        project.path(),
    );
    assert_eq!(created.code, 0, "{}", created.stdout);
    let v = json_stdout(&created);
    assert_eq!(v["scope"], "local");
    assert_eq!(v["action"], "created");
    assert_eq!(v["data"]["trackChanges"], true);
    assert_eq!(v["data"]["refresh"], "none");
    assert_eq!(v["data"]["authorName"], "lq user");
    assert_eq!(v["data"]["maxCacheEntries"], 50);

    let global: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(home.path().join(".lq/config.json")).unwrap())
            .unwrap();
    assert_eq!(global["trackChanges"], false);
    assert_eq!(global["authorName"], "global user");

    let read = run_cli_with(&["init"], &home, &project.path().join("src"));
    let rv = json_stdout(&read);
    assert_eq!(rv["scope"], "local");
    assert_eq!(rv["action"], "read");
    assert_eq!(rv["data"]["trackChanges"], true);

    let updated = run_cli_with(&["init", "--track-changes", "off"], &home, project.path());
    let uv = json_stdout(&updated);
    assert_eq!(uv["action"], "updated");
    assert_eq!(uv["data"]["trackChanges"], false);
    assert_eq!(
        uv["data"]["layoutsDir"].as_str().unwrap(),
        layouts.path().to_str().unwrap()
    );
}

#[test]
fn cli_global_init_applies_options_and_ignores_local_target() {
    let project = WorkDir::new();
    fs::create_dir_all(project.path().join(".lq")).unwrap();
    let home = IsolatedHome::new();
    let layouts = WorkDir::new();
    fs::write(
        home.path().join(".lq/config.json"),
        serde_json::json!({
            "layoutsDir": layouts.path().to_string_lossy(),
            "refresh": "reload",
            "trackChanges": false,
            "maxCacheEntries": 7,
            "authorName": "old global user",
        })
        .to_string(),
    )
    .unwrap();

    let out = run_cli_with(
        &[
            "init",
            "--global",
            "--track-changes",
            "on",
            "--author-name",
            "new global user",
        ],
        &home,
        project.path(),
    );
    assert_eq!(out.code, 0, "{}", out.stdout);
    let v = json_stdout(&out);
    assert_eq!(v["scope"], "global");
    assert_eq!(v["action"], "updated");
    let config: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(home.path().join(".lq/config.json")).unwrap())
            .unwrap();
    assert_eq!(config["trackChanges"], true);
    assert_eq!(config["authorName"], "new global user");
    assert_eq!(config["refresh"], "reload");
    assert_eq!(config["maxCacheEntries"], 7);
    assert!(!project.path().join(".lq/config.json").is_file());
}

#[test]
fn cli_local_init_works_without_a_home_directory() {
    let project = WorkDir::new();
    fs::create_dir_all(project.path().join(".lq")).unwrap();
    let layouts = WorkDir::new();
    let out = run_cli_no_home(
        &["init", "--layouts-dir", layouts.path().to_str().unwrap()],
        project.path(),
    );
    assert_eq!(out.code, 0, "{}", out.stdout);
    let v = json_stdout(&out);
    assert_eq!(v["scope"], "local");
    assert_eq!(v["action"], "created");
    assert_eq!(
        v["data"]["layoutsDir"].as_str().unwrap(),
        layouts.path().to_str().unwrap()
    );
}

#[test]
fn dl127_f5b_init_in_a_config_less_local_scope_does_not_warn() {
    let project = WorkDir::new();
    fs::create_dir_all(project.path().join(".lq")).unwrap();
    let home = IsolatedHome::new();
    let out = run_cli_with(&["init"], &home, project.path());
    assert_eq!(out.code, 0, "{}", out.stdout);
    let v = json_stdout(&out);
    assert_eq!(v["action"], "created");
    let warnings = v["warnings"].as_array().cloned().unwrap_or_default();
    assert!(
        !warnings
            .iter()
            .any(|w| w.as_str().unwrap_or("").contains("config.json")),
        "{warnings:?}"
    );
}

#[test]
fn cli_local_undo_stays_isolated_from_global_state() {
    let project = WorkDir::new();
    fs::create_dir_all(project.path().join(".lq")).unwrap();
    fs::write(
        project.path().join(".lq/config.json"),
        serde_json::json!({
            "refresh": "none",
            "trackChanges": false,
            "maxCacheEntries": 50
        })
        .to_string(),
    )
    .unwrap();
    let home = IsolatedHome::new();
    fs::write(
        home.path().join(".lq/config.json"),
        serde_json::json!({
            "refresh": "none",
            "trackChanges": true,
            "maxCacheEntries": 50
        })
        .to_string(),
    )
    .unwrap();
    let files = WorkDir::new();
    let file = files.path().join("scope.lyx");
    fs::copy(fixtures_root().join("my_template.lyx"), &file).unwrap();

    let read = run_cli_with(
        &["read", path_arg(&file), "layout[Title]"],
        &home,
        project.path(),
    );
    assert_eq!(read.code, 0, "{}", read.stdout);

    let set = run_cli_with(
        &["set", path_arg(&file), "layout[Title]", "Local edit"],
        &home,
        project.path(),
    );
    assert_eq!(set.code, 0, "{}", set.stdout);
    assert!(project.path().join(".lq/undo").is_dir());
    assert!(!home.path().join(".lq/undo").exists());
    let after = json_stdout(&run_cli_with(
        &["read", path_arg(&file), "layout[Title]", "--text-only"],
        &home,
        project.path(),
    ));
    let text = after["text"].as_str().unwrap_or("");
    assert!(text.contains("layout[Title] Local edit"), "{text}");
    assert!(!text.contains("\\change_deleted"), "{text}");

    let undone = json_stdout(&run_cli_with(
        &["undo", path_arg(&file)],
        &home,
        project.path(),
    ));
    assert_eq!(undone["method"], serde_json::json!("snapshot"));
    assert!(
        fs::read_to_string(&file).unwrap().contains("\nTitle\n"),
        "title restored"
    );
    assert!(!project.path().join(".lq/cache").exists());
    assert!(!home.path().join(".lq/cache").exists());
}

#[test]
fn cli_preview_uses_cwd_state_for_raster_cache() {
    let project = WorkDir::new();
    let layouts = project.path().join("layouts");
    fs::create_dir_all(&layouts).unwrap();
    fs::write(
        layouts.join("article.layout"),
        "Format 104\nStyle Standard\nEnd\n",
    )
    .unwrap();
    let cwd_raster = project.path().join(".lq").join("cache").join("raster");
    fs::create_dir_all(&cwd_raster).unwrap();
    fs::write(
        project.path().join(".lq/config.json"),
        serde_json::json!({
            "layoutsDir": layouts.to_string_lossy(),
            "maxCacheEntries": 50
        })
        .to_string(),
    )
    .unwrap();

    let doc_dir = WorkDir::new();
    let eps = doc_dir.path().join("fig.eps");
    let eps_bytes = "%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: 0 0 10 10\n";
    fs::write(&eps, eps_bytes).unwrap();
    let cache_name = format!("{}-d120-p0c.png", lq::hash_text(eps_bytes));

    let doc_raster = doc_dir.path().join(".lq").join("cache").join("raster");
    fs::create_dir_all(&doc_raster).unwrap();
    let cwd_png = cwd_raster.join(&cache_name);
    let doc_png = doc_raster.join(&cache_name);
    let fake_png = [
        0x89u8, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13, b'I', b'H', b'D', b'R', 0,
        0, 0, 10, 0, 0, 0, 10,
    ];
    fs::write(&cwd_png, fake_png).unwrap();
    fs::write(&doc_png, fake_png).unwrap();

    let doc = doc_dir.path().join("paper.lyx");
    fs::write(
        &doc,
        "#LyX 2.5 created this file.\n\\lyxformat 643\n\\begin_document\n\\begin_header\n\\textclass article\n\\end_header\n\\begin_body\n\\begin_layout Standard\n\\begin_inset Graphics\n\tfilename fig.eps\n\n\\end_inset\n\n\\end_layout\n\\end_body\n\\end_document\n",
    )
    .unwrap();

    let home = IsolatedHome::new();
    let out = run_cli_with(&["preview", path_arg(&doc)], &home, project.path());
    assert_eq!(out.code, 0, "{}", out.stdout);
    let v = json_stdout(&out);
    let html = v["html"].as_str().unwrap_or("");
    let cwd_png_str = cwd_png.to_string_lossy();
    let doc_png_str = doc_png.to_string_lossy();
    assert!(
        html.contains(cwd_png_str.as_ref()),
        "expected cwd raster cache {cwd_png_str} in html: {html}"
    );
    assert!(
        !html.contains(doc_png_str.as_ref()),
        "must not read document-dir raster cache {doc_png_str}: {html}"
    );
}
