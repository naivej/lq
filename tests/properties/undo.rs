use crate::common::{MutationSession, json_warnings, path_arg};
use lq::{SnapshotMode, collect_snapshots, find_node_path, node_at_path, parse, query, serialize};
use proptest::prelude::*;
use serde_json::json;
use std::fs;

const AUTHORS: &str = "\\author 1 \"Alice\"\n\\author 2 \"Bob\"\n";

proptest! {
    #![proptest_config(crate::common::property_cases(256))]

    #[test]
    fn snapshots_deduplicate_parent_paths_in_target_order_and_own_their_contents(
        size in 1..24usize,
        picks in prop::collection::vec(any::<usize>(), 1..45),
        parent in any::<bool>(),
        text in any::<bool>(),
    ) {
        let body: String = (0..size)
            .map(|i| format!("\\begin_layout Standard\nrow{i}\n\\end_layout\n"))
            .collect();
        let original = format!(
            "#LyX\n\\begin_document\n\\begin_header\n{AUTHORS}\\end_header\n\\begin_body\n{body}\\end_body\n\\end_document\n"
        );
        let mut doc = parse(&original, false).unwrap();
        let nodes = query(&doc, if text { "layout text" } else { "layout" }).unwrap();
        let targets: Vec<_> = picks.iter().map(|p| nodes[*p % size]).collect();
        let mut paths = Vec::new();
        for &target in &targets {
            let mut path = find_node_path(&doc, target).unwrap();
            if text {
                let child = path.pop().unwrap();
                let layout = node_at_path(&doc, &path).unwrap();
                prop_assert_eq!(doc.node(layout).children[child], target);
                path.push(child);
            } else {
                prop_assert_eq!(node_at_path(&doc, &path), Some(target));
            }
            if text || parent {
                path.pop();
            }
            if !paths.contains(&path) {
                paths.push(path);
            }
        }
        paths.push(find_node_path(&doc, lq::get_header(&doc).unwrap()).unwrap());
        let mode = if parent {
            SnapshotMode::OnParent
        } else {
            SnapshotMode::OnNode
        };
        let entries = collect_snapshots(&mut doc, &targets, mode);
        prop_assert_eq!(
            entries.iter().map(|e| e.path.clone()).collect::<Vec<_>>(),
            paths
        );
        for node in targets {
            if text {
                doc.set_kind(
                    node,
                    lq::NodeKind::Text {
                        text: "changed".into(),
                    },
                );
            } else {
                doc.node_mut(node).children.clear();
            }
        }
        prop_assert_ne!(serialize(&doc), original.clone());
        for e in entries {
            let target = node_at_path(&doc, &e.path).unwrap();
            doc.set_children(target, e.children);
        }
        prop_assert_eq!(serialize(&doc), original);
    }
}

proptest! {
    #![proptest_config(crate::common::property_cases(10))]

    // DL84/85/102/120. The next opener can close a run, even one of the same
    // type. Each saved run is attributed to its own reviewer. Official LyX
    // 2.5.0 exported consecutive Bob deletions at 1700000000 and 1700000010
    // as a single deleted "firstsecond", followed by unchanged "final".
    #[test]
    fn replay_removes_only_the_selected_reviewers_insertions_and_restores_their_deletions(
        runs in prop::collection::vec((any::<bool>(), any::<bool>(), any::<bool>()), 1..12),
        author in 1..=2usize,
        substring in any::<bool>(),
    ) {
        let env = MutationSession::tracked(["Alice", "Bob"][author - 1]);
        let mut body = String::from("\\begin_layout Standard\ninitial\n");
        let mut expected = String::from("initial");
        let mut foreign = Vec::new();
        let mut count = 0;
        let mut begin = 0;
        for (i, &(second, deleted, close)) in runs.iter().enumerate() {
            let id = 1 + usize::from(second);
            let kind = if deleted { "deleted" } else { "inserted" };
            let marker = format!("\\change_{kind} {id} {}", 1000 + i);
            let token = format!("{}-{i}.", if i % 2 == 0 { "yes" } else { "no" });
            body.push_str(&format!("{marker}\n{token}\n"));
            if close {
                body.push_str("\\change_unchanged\n");
            }
            // Adjacent openers of the same type and reviewer form one region,
            // even when the timestamp changes (DL120).
            let same_next = !close
                && runs
                    .get(i + 1)
                    .is_some_and(|&(who, del, _)| who == second && del == deleted);
            let revert = id == author && (!substring || begin % 2 == 0 || begin < i || same_next);
            if !revert {
                foreign.push((marker, token.clone()));
            }
            if !same_next {
                begin = i + 1;
                if revert {
                    count += 1;
                }
            }
            if deleted == revert {
                expected.push_str(&token);
            }
        }
        if !runs.last().unwrap().2 {
            body.push_str("\\change_unchanged\n");
        }
        body.push_str("final\n\\end_layout\n");
        expected.push_str("final");
        let file = env.write_lyx("adjacent.lyx", &body, AUTHORS);
        let before = fs::read(&file).unwrap();
        let path = path_arg(&file);
        let mut args = vec!["undo", path, "layout"];
        if substring {
            args.push("yes-");
        }
        let replay = env.run(&args);
        prop_assert_eq!(replay["undone_changes"].as_u64(), Some(count), "{}", replay);
        let saved = fs::read_to_string(&file).unwrap();
        for (marker, token) in foreign {
            prop_assert!(saved.contains(&format!("{marker}\n{token}")), "{}", saved);
        }
        let mut deleted = false;
        let mut accepted = String::new();
        for line in saved
            .lines()
            .skip_while(|s| !s.starts_with("\\begin_layout"))
        {
            if line.starts_with("\\change_") {
                deleted = line.starts_with("\\change_deleted ");
            }
            if !deleted && !line.starts_with('\\') {
                accepted.push_str(line);
            }
        }
        prop_assert_eq!(accepted, expected, "{}", saved);
        let again = env.run(&args);
        prop_assert_eq!(again["undone_changes"].as_u64(), Some(0));
        prop_assert_eq!(fs::read_to_string(&file).unwrap(), saved);
        if count > 0 {
            env.run(&["undo", path]);
        }
        prop_assert_eq!(fs::read(&file).unwrap(), before);
    }

    #[test]
    fn terminal_break_rejection_joins_only_the_selected_paragraphs_in_the_same_text(
        count in 1..9usize,
        reverse in any::<bool>(),
        nested in any::<bool>(),
        inserted in any::<bool>(),
    ) {
        let env = MutationSession::with_config(json!({"authorName":"Alice","sourceLines":true}));
        let mut body = String::new();
        if nested {
            body.push_str("\\begin_layout Standard\noutside\n\\begin_inset Foot\n");
        }
        let kind = if inserted { "inserted" } else { "deleted" };
        let mut parts = Vec::new();
        for i in 0..count {
            body.push_str(&format!("\\begin_layout Plain Layout\np{i}\n\\change_{kind} 1 {}\nedit{i}\n\\end_layout\n\n",100+i));
            parts.push(format!("layout[Plain Layout]:nth-match({})", i + 1));
        }
        body.push_str(
            "\\begin_layout Plain Layout\nend\n\\change_inserted 2 998\nBob\n\\end_layout\n",
        );
        if nested {
            body.push_str("\\end_inset\n\\end_layout\n");
        }
        body.push_str("\\begin_layout Standard\nsentinel\n\\end_layout\n");
        if reverse {
            parts.reverse();
        }
        let file = env.write_lyx("breaks.lyx", &body, AUTHORS);
        let path = path_arg(&file);
        let before = fs::read(&file).unwrap();
        let replay = env.run(&["undo", path, &parts.join(", ")]);
        prop_assert_eq!(
            replay["undone_changes"].as_u64(),
            Some(count as u64),
            "{}",
            replay
        );
        let saved = fs::read_to_string(&file).unwrap();
        prop_assert_eq!(
            saved.matches("\\begin_layout Plain Layout").count(),
            if inserted { 1 } else { count + 1 }
        );
        prop_assert_eq!(
            saved.matches("\nedit").count(),
            if inserted { 0 } else { count }
        );
        prop_assert!(saved.contains("\\change_inserted 2 998\nBob\n\\end_layout"));
        prop_assert!(saved.contains("\\begin_layout Standard\nsentinel\n\\end_layout"));
        for change in replay["changes"].as_array().unwrap() {
            let line = change["line"].as_u64().unwrap() as usize;
            prop_assert_eq!(
                saved.lines().nth(line - 1),
                Some("\\begin_layout Plain Layout")
            );
        }
        let undone = env.run(&["undo", path]);
        prop_assert_eq!(undone["method"].as_str(), Some("snapshot"));
        prop_assert_eq!(fs::read(&file).unwrap(), before);
    }

    #[test]
    fn identical_post_edit_bytes_in_different_files_do_not_steal_each_others_undo(
        size in 2..6usize,
        prefix in "[a-zé]{1,6}",
        reverse in any::<bool>(),
        alternate in any::<bool>(),
    ) {
        let env = MutationSession::new();
        let mut files = Vec::new();
        let mut post = None;
        for i in 0..size {
            let file = env.write_lyx(
                &format!("{prefix} {i}.lyx"),
                &format!("\\begin_layout Standard\noriginal {i}\n\\end_layout\n"),
                "",
            );
            let before = fs::read(&file).unwrap();
            let path = path_arg(&file);
            let selector = if alternate && i % 2 == 0 {
                "layout text"
            } else {
                "layout"
            };
            let set = env.run(&["set", path, selector, "same"]);
            prop_assert_eq!(set["modified_nodes"].as_u64(), Some(1));
            let after = fs::read(&file).unwrap();
            prop_assert_eq!(&after, &*post.get_or_insert_with(|| after.clone()));
            files.push((file, before));
        }
        if reverse {
            files.reverse();
        }
        for (file, before) in files {
            let path = path_arg(&file);
            let undo = env.run(&["undo", path]);
            prop_assert_eq!(undo["method"].as_str(), Some("snapshot"), "{}", undo);
            prop_assert_eq!(fs::read(&file).unwrap(), before.clone());
            let consumed = env.run(&["undo", path]);
            prop_assert_eq!(consumed["code"].as_str(), Some("UNDO_STALE"));
            prop_assert_eq!(fs::read(&file).unwrap(), before);
        }
    }

    #[test]
    fn stale_or_unwritable_snapshots_never_fall_back_to_replay(
        blocked in any::<bool>(),
        count in 1..6usize,
        external in "[a-zé]{1,12}",
    ) {
        let env = MutationSession::tracked("Alice");
        let undo_dir = env.home.path().join(".lq").join("undo");
        if blocked {
            fs::write(&undo_dir, "occupied").unwrap();
        }
        let body = "\\begin_layout Standard\nold\n\\end_layout\n".repeat(count);
        let file = env.write_lyx("snapshot.lyx", &body, "");
        let path = path_arg(&file);
        let edited = env.run(&["set", path, "layout", "replacement"]);
        prop_assert_eq!(edited["modified_nodes"].as_u64(), Some(count as u64));
        if blocked {
            prop_assert!(
                json_warnings(&edited)
                    .iter()
                    .any(|w| w.contains(path_arg(&undo_dir)))
            );
        } else {
            let changed = fs::read_to_string(&file)
                .unwrap()
                .replacen("replacement", &external, 1);
            fs::write(&file, format!("{changed}\n")).unwrap();
        }
        let before = fs::read(&file).unwrap();
        let result = env.run(&["undo", path]);
        prop_assert_eq!(result["code"].as_str(), Some("UNDO_SNAPSHOT_UNAVAILABLE"));
        if blocked {
            prop_assert!(
                result["message"]
                    .as_str()
                    .unwrap()
                    .contains(path_arg(&undo_dir))
            );
        }
        prop_assert_eq!(fs::read(&file).unwrap(), before);
    }
}

// Snapshot files from older lq releases have entries before filePath, omit
// absent optionals and carry no read/dump changeStatus annotations.
proptest! {
    #![proptest_config(crate::common::property_cases(16))]

    #[test]
    fn old_and_new_undo_files_round_trip_the_same_unannotated_tree(
        text in "[a-z\\\"é字🙂]{1,16}",
        args in any::<bool>(),
        value in any::<bool>(),
        count in 1..8usize,
    ) {
        let env = MutationSession::new();
        let workspace = env.work.path();
        let root = workspace.join(".lq");
        let state = lq::StatePaths {
            scope: lq::StateScope::Local,
            config: root.join("config.json"),
            cache: root.join("cache"),
            undo: root.join("undo"),
            root,
        };
        let file = env.write_lyx(
            "store.lyx",
            "\\begin_layout Standard\nchanged\n\\end_layout\n",
            "",
        );
        let mut doc = parse(&fs::read_to_string(&file).unwrap(), false).unwrap();
        let layout = query(&doc, "layout").unwrap()[0];
        let path = find_node_path(&doc, layout).unwrap();
        let mut property = json!({"type":"property","key":"series"});
        if value {
            property["value"] = json!("bold");
        }
        let mut block = json!({"type":"block","tag":"layout","isBeginVariant":true,
            "children":[{"type":"property","key":"change_deleted","value":"2 123"},
                property,{"type":"text","text":text},{"type":"property","key":"change_unchanged"}]});
        if args {
            block["args"] = json!("Plain Layout");
        }
        let entries = json!([{"path":path,"children":vec![block;count]}]);
        let legacy = json!({"filePath":path_arg(&file),"entries":entries});
        fs::create_dir_all(&state.undo).unwrap();
        fs::write(state.undo.join("legacy.json"), legacy.to_string()).unwrap();
        let saved = lq::load_snapshot(&mut doc, "legacy", &state).unwrap();
        lq::save_snapshot(&doc, &file, &saved.entries, "fresh", &state).unwrap();
        prop_assert!(!state.undo.join("legacy.json").exists());
        let new: serde_json::Value =
            serde_json::from_slice(&fs::read(state.undo.join("fresh.json")).unwrap()).unwrap();
        prop_assert_eq!(new, legacy);
    }

    // A snapshot of the body and one of a nested paragraph can cover the
    // same nodes. Neither may reflect later edits to the other or the header.
    #[test]
    fn overlapping_snapshot_paths_restore_the_original_body_and_author_header(
        n in 1..12usize,
        reverse in any::<bool>(),
        tracked in any::<bool>(),
        suffix in "[a-zé字🙂]{1,15}",
        old_author in any::<bool>(),
    ) {
        let env =
            MutationSession::with_config(json!({"trackChanges":tracked, "authorName":"Alice"}));
        let mut body = String::new();
        for i in 0..n {
            body.push_str(&format!(
                "\\begin_layout Standard\nprefix{i}\n\\begin_inset Foot\nstatus collapsed\n\n\
                 \\begin_layout Plain Layout\nsecret{i}{suffix}\n\\end_layout\n\n\\end_inset\n\
                 \\series bold\nafter{i}\n\\series default\n\\end_layout\n\n"
            ));
        }
        body.push_str("\\begin_layout Section\nsentinel\n\\end_layout\n");
        let header = if old_author {
            AUTHORS
        } else {
            "\\author 2 \"Bob\"\n"
        };
        let file = env.write_lyx("nested.lyx", &body, header);
        let path = path_arg(&file);
        let before = fs::read(&file).unwrap();
        let selector = if reverse {
            "inset[Foot] layout text, layout[Standard]:first"
        } else {
            "layout[Standard]:first, inset[Foot] layout text"
        };
        let report = env.run(&["delete", path, selector]);
        let count = if tracked {
            "tracked_deleted_nodes"
        } else {
            "deleted_nodes"
        };
        prop_assert_eq!(report[count].as_u64(), Some(1 + n as u64), "{}", report);
        let saved = fs::read_to_string(&file).unwrap();
        prop_assert!(saved.contains("\nsentinel\n"));
        prop_assert_eq!(saved.matches("secret").count(), if tracked { n } else { 0 });
        let undo = env.run(&["undo", path]);
        prop_assert_eq!(undo["method"].as_str(), Some("snapshot"), "{}", undo);
        prop_assert_eq!(fs::read(&file).unwrap(), before);
    }
}
