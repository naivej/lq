//! CLI tests run with a temporary home and working directory.

mod common;

use std::path::PathBuf;

fn crate_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn parent_repo_root() -> PathBuf {
    crate_root()
        .parent()
        .expect("lq crate is a subdirectory of the parent repo")
        .to_path_buf()
}

#[test]
fn run_cli_does_not_create_lq_marker_in_repo() {
    let crate_marker = crate_root().join(".lq");
    let parent_marker = parent_repo_root().join(".lq");
    let crate_had = crate_marker.exists();
    let parent_had = parent_marker.exists();

    let out = common::run_cli(&[]);
    assert_eq!(out.code, 0, "stderr: {}", out.stderr);
    let home = common::run_cli(&["help"]);
    assert_eq!(out.stdout, home.stdout, "bare lq prints the home help page");

    assert_eq!(
        crate_marker.exists(),
        crate_had,
        "run_cli must not create {} (lessons §5 / DL102)",
        crate_marker.display()
    );
    assert_eq!(
        parent_marker.exists(),
        parent_had,
        "run_cli must not create {} (lessons §5 / DL102)",
        parent_marker.display()
    );
}
