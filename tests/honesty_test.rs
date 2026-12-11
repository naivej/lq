//! 022 honest-failure wave (G-23, B-1, E-2, JC2/JC3).

mod common;

use common::{IsolatedHome, MutationSession, WorkDir, json_warnings, path_arg, run_cli_with};
use lq::{build_live_response, parse};
use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};

fn stub_layouts(root: &Path) -> PathBuf {
    let layouts = root.join("layouts");
    fs::create_dir_all(&layouts).unwrap();
    fs::write(
        layouts.join("article.layout"),
        "Format 104\nStyle Standard\nEnd\n",
    )
    .unwrap();
    layouts
}

fn article_lyx(body: &str) -> String {
    format!(
        "#LyX 2.5 created this file.\n\\lyxformat 643\n\\begin_document\n\\begin_header\n\\textclass article\n\\end_header\n\\begin_body\n{body}\\end_body\n\\end_document\n"
    )
}

fn include_body(filename: &str, command: &str) -> String {
    format!(
        "\\begin_layout Standard\n\\begin_inset CommandInset include\nLatexCommand {command}\nfilename \"{filename}\"\nliteral \"true\"\n\n\\end_inset\n\n\n\\end_layout\n"
    )
}

fn preview_parent(work: &Path, body: &str) -> lq::LiveRenderResult {
    let layouts = stub_layouts(work);
    let lyx = work.join("parent.lyx");
    let text = article_lyx(body);
    fs::write(&lyx, &text).unwrap();
    let ast = parse(&text, false).unwrap();
    build_live_response(&lyx, &ast, &text, Some(&layouts), Some(&layouts), None).expect("preview")
}

#[test]
fn mutation_warns_when_undo_snapshot_cannot_be_saved() {
    let env = MutationSession::new();
    let undo_dir = env.home.path().join(".lq").join("undo");
    fs::write(&undo_dir, b"not-a-directory").unwrap();
    let file = env.write_file(
        "honest_undo.lyx",
        &article_lyx("\\begin_layout Title\nOriginal\n\\end_layout\n"),
    );
    let before = fs::read_to_string(&file).unwrap();
    let p = path_arg(&file);
    let result = env.run(&["set", p, "layout[Title]", "Changed Title"]);
    assert!(
        result.get("code").is_none(),
        "mutation must succeed: {result}"
    );
    assert!(
        json_warnings(&result)
            .iter()
            .any(|w| w.contains("snapshot could not be saved") && w.contains(path_arg(&undo_dir))),
        "warnings: {:?}",
        json_warnings(&result)
    );
    let after = fs::read_to_string(&file).unwrap();
    assert_ne!(after, before);
    let undone = env.run(&["undo", p]);
    assert_eq!(undone["code"], "UNDO_SNAPSHOT_UNAVAILABLE");
    assert!(
        undone["message"]
            .as_str()
            .unwrap()
            .contains(path_arg(&undo_dir))
    );
    assert_eq!(fs::read_to_string(&file).unwrap(), after);
}

#[test]
fn preview_include_missing_child_warns() {
    let work = WorkDir::new();
    let result = preview_parent(work.path(), &include_body("missing-child.lyx", "include"));
    assert!(
        result
            .warnings
            .iter()
            .any(|w| w == "Could not read included file 'missing-child.lyx'."),
        "{:?}",
        result.warnings
    );
}

#[test]
fn preview_include_invalid_utf8_warns() {
    let work = WorkDir::new();
    fs::write(work.path().join("bad.lyx"), [0xffu8, 0xfe, 0x00]).unwrap();
    let result = preview_parent(work.path(), &include_body("bad.lyx", "include"));
    assert!(
        result
            .warnings
            .iter()
            .any(|w| w == "Included file 'bad.lyx' exists but is not valid UTF-8."),
        "{:?}",
        result.warnings
    );
}

#[test]
fn preview_include_unparsable_child_warns() {
    let work = WorkDir::new();
    fs::write(
        work.path().join("notlyx.lyx"),
        "this is not a lyx document\n",
    )
    .unwrap();
    let result = preview_parent(work.path(), &include_body("notlyx.lyx", "include"));
    assert!(
        result
            .warnings
            .iter()
            .any(|w| w == "Could not parse included file 'notlyx.lyx'."),
        "{:?}",
        result.warnings
    );
}

#[test]
fn preview_listing_include_invalid_utf8_warns() {
    let work = WorkDir::new();
    fs::write(work.path().join("code.txt"), [0xffu8, 0xfe]).unwrap();
    let result = preview_parent(work.path(), &include_body("code.txt", "lstinputlisting"));
    assert!(
        result
            .warnings
            .iter()
            .any(|w| w == "Included file 'code.txt' exists but is not valid UTF-8."),
        "{:?}",
        result.warnings
    );
}

#[test]
fn preview_listing_include_missing_warns() {
    let work = WorkDir::new();
    let result = preview_parent(work.path(), &include_body("gone.txt", "verbatiminput"));
    assert!(
        result
            .warnings
            .iter()
            .any(|w| w == "Could not read included file 'gone.txt'."),
        "{:?}",
        result.warnings
    );
}

#[test]
fn preview_bib_invalid_utf8_warns() {
    let work = WorkDir::new();
    fs::write(work.path().join("junk.bib"), [0xffu8, 0xfe]).unwrap();
    let body = "\\begin_layout Standard\n\\begin_inset CommandInset bibtex\nLatexCommand bibtex\nbtprint \"btPrintCited\"\nbibfiles \"junk\"\nencoding \"default\"\n\n\\end_inset\n\n\n\\end_layout\n";
    let result = preview_parent(work.path(), body);
    assert!(
        result
            .warnings
            .iter()
            .any(|w| w == "Bibliography file 'junk.bib' exists but is not valid UTF-8."),
        "{:?}",
        result.warnings
    );
}

#[test]
fn preview_bind_invalid_utf8_warns() {
    let work = WorkDir::new();
    let layouts = stub_layouts(work.path());
    fs::create_dir_all(work.path().join("bind")).unwrap();
    fs::write(work.path().join("bind").join("cua.bind"), [0xffu8, 0xfe]).unwrap();
    let lyx = work.path().join("parent.lyx");
    let text = article_lyx("\\begin_layout Standard\nHi.\n\\end_layout\n");
    fs::write(&lyx, &text).unwrap();
    let ast = parse(&text, false).unwrap();
    let result = build_live_response(&lyx, &ast, &text, Some(&layouts), Some(&layouts), None)
        .expect("preview");
    assert!(
        result
            .warnings
            .iter()
            .any(|w| w == "Bind file 'cua.bind' exists but is not valid UTF-8."),
        "{:?}",
        result.warnings
    );
}

#[test]
fn preview_icon_aliases_invalid_utf8_warns() {
    let work = WorkDir::new();
    let layouts = stub_layouts(work.path());
    fs::create_dir_all(work.path().join("images")).unwrap();
    fs::write(
        work.path().join("images").join("icon.aliases"),
        [0xffu8, 0xfe],
    )
    .unwrap();
    let body = "\\begin_layout Standard\n\\begin_inset Info\ntype  \"icon\"\narg   \"math-mode\"\n\\end_inset\n\n\\end_layout\n";
    let lyx = work.path().join("parent.lyx");
    let text = article_lyx(body);
    fs::write(&lyx, &text).unwrap();
    let ast = parse(&text, false).unwrap();
    let result = build_live_response(&lyx, &ast, &text, Some(&layouts), Some(&layouts), None)
        .expect("preview");
    assert!(
        result
            .warnings
            .iter()
            .any(|w| w == "icon.aliases exists but is not valid UTF-8."),
        "{:?}",
        result.warnings
    );
}

#[test]
fn schema_invalid_utf8_layout_warns_and_falls_back() {
    let home = IsolatedHome::new();
    let work = WorkDir::new();
    let layouts = work.path().join("layouts");
    fs::create_dir_all(&layouts).unwrap();
    fs::write(layouts.join("article.layout"), [0xffu8, 0xfe]).unwrap();
    fs::write(
        home.path().join(".lq/config.json"),
        json!({ "layoutsDir": layouts }).to_string(),
    )
    .unwrap();
    let file = work.path().join("doc.lyx");
    fs::write(
        &file,
        article_lyx("\\begin_layout Standard\nX\n\\end_layout\n"),
    )
    .unwrap();
    let out = run_cli_with(&["schema", path_arg(&file)], &home, work.path());
    assert_eq!(out.code, 0, "{}", out.stdout);
    let result: serde_json::Value = serde_json::from_str(out.stdout.trim()).unwrap();
    let warnings = json_warnings(&result);
    assert!(
        warnings
            .iter()
            .any(|w| w.contains("Could not read layout file for textclass 'article'")),
        "{warnings:?}"
    );
    assert_eq!(result["data"]["documentLayouts"], json!([]));
}

#[test]
fn schema_invalid_utf8_nested_inc_warns_and_falls_back() {
    let home = IsolatedHome::new();
    let work = WorkDir::new();
    let layouts = work.path().join("layouts");
    fs::create_dir_all(&layouts).unwrap();
    fs::write(
        layouts.join("article.layout"),
        "Format 104\nInput bad\nStyle Standard\nEnd\n",
    )
    .unwrap();
    fs::write(layouts.join("bad.inc"), [0xffu8, 0xfe]).unwrap();
    fs::write(
        home.path().join(".lq/config.json"),
        json!({ "layoutsDir": layouts }).to_string(),
    )
    .unwrap();
    let file = work.path().join("doc.lyx");
    fs::write(
        &file,
        article_lyx("\\begin_layout Standard\nX\n\\end_layout\n"),
    )
    .unwrap();
    let out = run_cli_with(&["schema", path_arg(&file)], &home, work.path());
    assert_eq!(out.code, 0, "{}", out.stdout);
    let result: serde_json::Value = serde_json::from_str(out.stdout.trim()).unwrap();
    let warnings = json_warnings(&result);
    assert!(
        warnings
            .iter()
            .any(|w| w.contains("Could not read layout file for textclass 'article'")),
        "{warnings:?}"
    );
    assert_eq!(result["data"]["documentLayouts"], json!([]));
}

#[test]
fn legacy_parse_cache_is_ignored_and_untouched() {
    let env = MutationSession::new();
    let file = env.template("legacy_cache.lyx");
    let cache = env.home.path().join(".lq/cache");
    fs::create_dir(&cache).unwrap();
    let original = fs::read_to_string(&file).unwrap();
    let legacy = cache.join(format!("{}.cst", lq::hash_text(&original)));
    let cached = r#"{"type":"document","children":[]}"#;
    fs::write(&legacy, cached).unwrap();

    let read = env.run(&["read", path_arg(&file), "layout[Title]", "--count"]);
    assert_eq!(read["count"]["layout[Title]"], 1, "{read}");
    let set = env.run(&["set", path_arg(&file), "layout[Title]", "Edited title"]);
    assert_eq!(set["modified_nodes"], 1, "{set}");
    let undo = env.run(&["undo", path_arg(&file)]);
    assert_eq!(undo["method"], "snapshot", "{undo}");

    assert_eq!(fs::read_to_string(&legacy).unwrap(), cached);
    assert_eq!(fs::read_dir(&cache).unwrap().count(), 1);
}
