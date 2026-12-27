use crate::common::{IsolatedHome, WorkDir, json_stdout, path_arg, run_cli_with};
use proptest::prelude::*;
use serde_json::{Value, json};
use std::fs;

// Independent model of the dump contract. At a cutoff only *direct* children
// count, and a selected root has a synthetic document wrapper of its own.
fn cut(node: &mut Value, depth: usize) {
    let Some(children) = node["children"].as_array_mut() else {
        return;
    };
    if depth > 0 {
        for child in children {
            if child["type"] == "block" {
                cut(child, depth - 1);
            }
        }
        return;
    }
    let mut counts = Vec::new();
    for (kind, label) in [
        ("block", "blocks"),
        ("text", "text nodes"),
        ("property", "properties"),
    ] {
        let n = children.iter().filter(|c| c["type"] == kind).count();
        if n > 0 {
            counts.push(format!("{n} {label}"));
        }
    }
    if counts.is_empty() {
        counts.push("0 children".into());
    }
    *children = vec![json!(format!("... ({})", counts.join(", ")))];
}

proptest! {
    #![proptest_config(crate::common::property_cases(24))]

    #[test]
    fn depth_is_a_projection_of_the_same_tracked_tree(
        layouts in prop::collection::vec((any::<bool>(), 0..5usize, "[a-zéλ ]{0,10}"), 1..6),
        depth in 0..9usize,
        select in any::<bool>(),
        crlf in any::<bool>(),
    ) {
        let work = WorkDir::new();
        let home = IsolatedHome::new();
        let file = work.path().join("depth.lyx");
        let mut src = String::from("#LyX\n\\lyxformat 643\n\\begin_document\n\\begin_body\n");
        for (deleted, count, text) in layouts {
            let marker = if deleted { "deleted" } else { "inserted" };
            src.push_str(&format!(
                "\\begin_layout Standard\n\\change_{marker} 1 42\n{text}\n"
            ));
            for _ in 0..count {
                src.push_str("\\begin_inset Foot\n\\begin_layout Plain Layout\n𐐀\n\\change_inserted 2 43\nadd\n\\change_unchanged\nrest\n\\end_layout\n\\end_inset\n");
            }
            src.push_str("\\change_unchanged\n\\end_layout\n");
        }
        src.push_str("\\end_body\n\\end_document\n");
        fs::write(&file, if crlf { src.replace('\n', "\r\n") } else { src }).unwrap();
        let mut args = vec!["dump", path_arg(&file)];
        if select {
            args.push("layout[Standard]");
        }
        let dump = |args: &[&str]| {
            let result = run_cli_with(args, &home, work.path());
            assert_eq!(result.code, 0, "{}", result.stdout);
            json_stdout(&result)
        };
        let mut expected = dump(&args);
        let s = depth.to_string();
        args.extend(["--depth", &s]);
        let actual = dump(&args);
        if let Some(docs) = expected["data"].as_array_mut() {
            for doc in docs {
                cut(doc, depth);
            }
        } else {
            cut(&mut expected["data"], depth);
        }
        prop_assert_eq!(&actual["count"], &expected["count"]);
        prop_assert_eq!(&actual["data"], &expected["data"]);
    }

    #[test]
    fn non_integer_depth_always_fails_without_output(
        prefix in 0..1000,
        suffix in "[a-z.λ+][a-z0-9]{0,5}",
    ) {
        let work = WorkDir::new();
        let home = IsolatedHome::new();
        fs::write(work.path().join("depth.lyx"), "#LyX\n").unwrap();
        let value = format!("{prefix}{suffix}");
        let out = run_cli_with(
            &["dump", "depth.lyx", "--depth", &value],
            &home,
            work.path(),
        );
        prop_assert_eq!(out.code, 1);
        let error = json_stdout(&out);
        prop_assert_eq!(&error["code"], "INVALID_FLAG");
        prop_assert!(error.get("data").is_none());
    }

    #[test]
    fn a_depth_cutoff_keeps_counts_and_change_state_across_omitted_windows(
        depth in 0..=4usize,
        crlf in any::<bool>(),
        deleted in any::<bool>(),
        blocks in 1..8usize,
        width in 32_768..70_000usize,
        bad_tail in any::<bool>(),
    ) {
        let work = WorkDir::new();
        let home = IsolatedHome::new();
        let file = work.path().join("cut.lyx");
        let marker = if deleted { "deleted" } else { "inserted" };
        let make = |piece: &str| {
            let mut src = format!(
                "#LyX\n\\begin_document\n\\begin_header\n\\end_header\n\\begin_body\n\\change_{marker} 1 42\n"
            );
            for i in 0..blocks {
                src.push_str(&format!(
                    "\\begin_layout Standard\nbefore {i}\n\\begin_inset ERT\n"
                ));
                for _ in 0..7 {
                    src.push_str(piece);
                    src.push_str("\n\\begin_layout Plain Layout\n\\end_layout\n");
                }
                src.push_str("\\end_inset\nafter\n\\end_layout\n\n");
            }
            src.push_str("\\change_unchanged\n\\begin_layout Empty\n\\end_layout\n\\end_body\n\\end_document\n");
            if crlf { src.replace('\n', "\r\n") } else { src }
        };
        fs::write(&file, make("λ")).unwrap();
        let expected = run_cli_with(&["dump", path_arg(&file)], &home, work.path());
        prop_assert_eq!(expected.code, 0);
        let mut expected = json_stdout(&expected);
        cut(&mut expected["data"], depth);
        let mut large = make(&"λ".repeat(width));
        if bad_tail {
            large.push_str("\\end_document\n");
        }
        fs::write(&file, large).unwrap();
        let result = run_cli_with(
            &["dump", path_arg(&file), "--depth", &depth.to_string()],
            &home,
            work.path(),
        );
        let actual = json_stdout(&result);
        if bad_tail {
            prop_assert_eq!(result.code, 1);
            prop_assert_eq!(&actual["code"], "PARSE_ERROR");
            prop_assert!(actual.get("data").is_none());
        } else {
            prop_assert_eq!(result.code, 0);
            prop_assert_eq!(actual, expected);
        }
    }
}
