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
    fn consecutive_edits_prune_only_their_own_snapshot_even_after_a_shared_result(
        size in 2..6usize,
        value in "[a-z字]{2,6}",
        reverse in any::<bool>(),
        churn in any::<bool>(),
        external in any::<bool>(),
    ) {
        let env = MutationSession::new();
        let files: Vec<_> = (0..size)
            .map(|i| {
                let file = env.write_lyx(
                    &format!("report {i}.lyx"),
                    &format!("\\begin_layout Standard\n{value} {i}\n\\end_layout\n"),
                    "",
                );
                let before = fs::read(&file).unwrap();
                (file, before)
            })
            .collect();
        std::thread::scope(|scope| {
            for (file, _) in &files {
                let env = &env;
                scope.spawn(move || {
                    let change = env.run(&["set", path_arg(file), "layout", "shared"]);
                    assert_eq!(change["modified_nodes"], 1, "{change}");
                    assert!(json_warnings(&change).is_empty(), "{change}");
                });
            }
        });
        let shared = fs::read(&files[0].0).unwrap();
        let mut files = files;
        if reverse {
            files.reverse();
        }
        for (i, (file, _)) in files.iter().enumerate() {
            prop_assert_eq!(fs::read(file).unwrap(), shared.clone());
            if churn && i % 2 == 0 {
                if external {
                    // Simulate an intervening save by LyX. Another file still
                    // owns the shared bytes used as this edit's starting point.
                    env.run(&["set", path_arg(file), "layout", &format!("prior-{i}")]);
                    fs::write(file, &shared).unwrap();
                }
                env.run(&["set", path_arg(file), "layout", &format!("new-{i}")]);
            }
        }
        let snapshots = || {
            fs::read_dir(env.home.path().join(".lq/undo"))
                .unwrap()
                .flatten()
                .filter(|f| f.path().extension().is_some_and(|e| e == "json"))
                .count()
        };
        prop_assert_eq!(snapshots(), size);
        for (i, (file, before)) in files.iter().enumerate() {
            let path = path_arg(file);
            let undo = env.run(&["undo", path]);
            prop_assert_eq!(&undo["method"], "snapshot", "{}", undo);
            let expected = if churn && i % 2 == 0 { &shared } else { before };
            prop_assert_eq!(&fs::read(file).unwrap(), expected);
            prop_assert_eq!(snapshots(), size - i - 1);
        }
    }

    // A read-only file still has a valid snapshot of the previous save.
    // A failed second write must neither publish new state nor retire it.
    #[test]
    fn failed_document_writes_preserve_the_last_successful_undo(
        count in 1..8usize,
        tracked in any::<bool>(),
        value in "[a-z字]{2,12}",
        insert in any::<bool>(),
    ) {
        let env =
            MutationSession::with_config(json!({"trackChanges":tracked, "authorName":"Alice"}));
        let body = "\\begin_layout Standard\nbefore\n\\end_layout\n".repeat(count);
        let file = env.write_lyx("locked.lyx", &body, AUTHORS);
        let path = path_arg(&file);
        let before = fs::read(&file).unwrap();
        let ok = env.run(&["set", path, "layout", "accepted", "--find", "before"]);
        prop_assert_eq!(&ok["modified_nodes"], count, "{}", ok);
        let previous = fs::read(&file).unwrap();
        let original = fs::metadata(&file).unwrap().permissions();
        let mut locked = original.clone();
        locked.set_readonly(true);
        fs::set_permissions(&file, locked).unwrap();
        // Root can bypass Unix permission bits. Only test a real denial.
        if fs::OpenOptions::new().write(true).open(&file).is_ok() {
            fs::set_permissions(&file, original).unwrap();
            return Ok(());
        }
        let failed = if insert {
            env.run(&[
                "insert",
                path,
                "layout:first",
                "after",
                "--layout",
                "Standard",
                "--text",
                &value,
            ])
        } else {
            env.run(&["delete", path, "layout:first"])
        };
        fs::set_permissions(&file, original).unwrap();
        prop_assert_eq!(&failed["code"], "WRITE_ERROR", "{}", failed);
        prop_assert_eq!(fs::read(&file).unwrap(), previous);
        let undo = env.run(&["undo", path]);
        prop_assert_eq!(&undo["method"], "snapshot", "{}", undo);
        prop_assert_eq!(fs::read(&file).unwrap(), before);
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
        padding in 0..2100usize,
        pretty in any::<bool>(),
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
        // The old writer puts the owner at EOF. Include escaped delimiters
        // and cross both the first and last read buffer boundaries.
        let text = format!(
            r#"{text}{}],"filePath":"other.lyx"}}"#,
            "字🙂".repeat(padding)
        );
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
        let encode = |snapshot: &serde_json::Value| {
            if pretty {
                serde_json::to_vec_pretty(snapshot).unwrap()
            } else {
                serde_json::to_vec(snapshot).unwrap()
            }
        };
        fs::write(state.undo.join("legacy.json"), encode(&legacy)).unwrap();
        let mut foreign = legacy.clone();
        foreign["filePath"] = json!(path_arg(&workspace.join("other.lyx")));
        let other = state.undo.join("other.json");
        fs::write(&other, encode(&foreign)).unwrap();
        let saved = lq::load_snapshot(&mut doc, "legacy", &state).unwrap();
        lq::save_snapshot(&doc, &file, &saved.entries, "fresh", &state).unwrap();
        prop_assert!(!state.undo.join("legacy.json").exists());
        prop_assert_eq!(fs::read(&other).unwrap(), encode(&foreign));
        let new: serde_json::Value =
            serde_json::from_slice(&fs::read(state.undo.join("fresh.json")).unwrap()).unwrap();
        prop_assert_eq!(new, legacy);
    }

    // No part of a corrupt snapshot may reach the arena, even when
    // earlier entries and siblings are entirely valid.
    #[test]
    fn a_corrupt_final_entry_never_leaves_detached_nodes_in_the_document(
        count in 1..9usize,
        damage in 0..6usize,
        depth in 300..2000usize,
        secret in "[a-zé字🙂]{1,18}",
    ) {
        let env = MutationSession::new();
        let root = env.work.path().join(".lq");
        fs::create_dir_all(&root).unwrap();
        let state = lq::resolve_state_paths(env.work.path(), None).unwrap();
        prop_assert_eq!(&state.root, &root);
        fs::create_dir_all(&state.undo).unwrap();
        let prefix = json!({"type":"text","text":secret}).to_string();
        let invalid = match damage {
            0 => r#"{"type":"text"}"#.to_string(),
            1 => r#"{"type":"block","tag":"inset","isBeginVariant":true,"children":null}"#
                .to_string(),
            2 => r#"{"type":"property","key":null}"#.to_string(),
            3 => r#"{"type":"block","tag":"layout","children":[]}"#.to_string(),
            4 => r#"{"type":"document","children":17}"#.to_string(),
            _ => format!(
                "{}{}{}",
                r#"{"type":"block","tag":"layout","isBeginVariant":true,"children":["#
                    .repeat(depth),
                prefix,
                "]}".repeat(depth)
            ),
        };
        let first = json!({"path":[0],"children":[{"type":"text","text":"previous"}]}).to_string();
        let children = format!("{},{}", vec![prefix; count].join(","), invalid);
        let json = format!(
            r#"{{"filePath":"owner","entries":[{first},{{"path":[1],"children":[{children}]}}]}}"#
        );
        fs::write(state.undo.join("invalid.json"), json).unwrap();
        let mut doc = parse("#LyX\n\\begin_document\n\\end_document\n", false).unwrap();
        let baseline = doc.clone();
        prop_assert!(lq::load_snapshot(&mut doc, "invalid", &state).is_none());
        prop_assert_eq!(doc, baseline);
    }

    #[test]
    fn saved_fields_in_any_order_restore_each_sibling_or_reject_the_whole_tree(
        levels in prop::collection::vec((any::<bool>(), any::<bool>(), 0..6usize), 1..123),
        word in "[a-zé字🙂\\\"\\\\]{1,15}",
        damage in 0..13usize,
    ) {
        let env = MutationSession::new();
        let root = env.work.path().join(".lq");
        fs::create_dir_all(root.join("undo")).unwrap();
        let state = lq::resolve_state_paths(env.work.path(), None).unwrap();
        let sample = json!(word).to_string();
        let leaf = format!(r#"{{"text":{sample},"type":"text"}}"#);
        let first = match damage {
            0 => format!(r#"{{"text":{sample},"type":"text","text":null}}"#),
            1 => r#"{"type":"property","value":null,"key":"color","value":"red"}"#.to_owned(),
            2 => r#"{"type":"block","tag":"layout","children":[],"children":[],"isBeginVariant":true}"#.to_owned(),
            3 => r#"{"type":"document","children":{}}"#.to_owned(),
            4 => r#"{"type":"text","text":"truncated","type":"block"}"#.to_owned(),
            5 => format!(r#"{{"children":[{leaf}],"type":"text","text":{sample}}}"#),
            6 => format!(r#"{{"key":"color","type":"property","children":[{leaf}]}}"#),
            _ => leaf.clone(),
        };
        let mut source = String::new();
        let mut suffix = Vec::new();
        for &(before, escape, count) in &levels {
            let tag = if escape {
                r#""t\u0061g":"lay\u006fut""#
            } else {
                r#""tag":"layout""#
            };
            let keys = format!(r#""isBeginVariant":true,"type":"block",{tag},"args":"Standard""#);
            source.push_str(r#"{"unknown":{"field":["}",false,"\""]},"#);
            if before {
                source.push_str(&keys);
                source.push(',');
            }
            source.push_str(r#""children":["#);
            source.push_str(&format!("{leaf},").repeat(count));
            let after = if before {
                "".to_owned()
            } else {
                format!(",{keys}")
            };
            suffix.push(format!(
                r#",{{"key":"emph","value":"on","type":"property"}}]{after}}}"#
            ));
        }
        source.push_str(&first);
        for end in suffix.into_iter().rev() {
            source.push_str(&end);
        }
        let snapshot =
            format!(r#"{{"entries":[{{"path":[],"children":[{source}]}}],"filePath":"sample"}}"#);
        fs::write(state.undo.join("nested.json"), snapshot).unwrap();
        let mut doc = parse("#LyX\n\\begin_document\n\\end_document\n", false).unwrap();
        let original = doc.clone();
        let result = lq::load_snapshot(&mut doc, "nested", &state);
        if damage < 7 {
            prop_assert!(result.is_none());
            prop_assert_eq!(doc, original);
        } else {
            let snapshot = result.unwrap();
            let mut node = snapshot.entries[0].children[0];
            for &(_, _, count) in &levels {
                let parent = doc.node(node);
                prop_assert_eq!(parent.children.len(), count + 2);
                for &child in &parent.children[..count] {
                    prop_assert_eq!(
                        &doc.node(child).kind,
                        &lq::NodeKind::Text { text: word.clone() }
                    );
                }
                let last = *parent.children.last().unwrap();
                prop_assert_eq!(
                    &doc.node(last).kind,
                    &lq::NodeKind::Property {
                        key: "emph".into(),
                        value: Some("on".into())
                    }
                );
                node = parent.children[count];
            }
            prop_assert_eq!(&doc.node(node).kind, &lq::NodeKind::Text { text: word });
        }
    }

    // A box and its paragraph add four levels of JSON. At 31 boxes
    // snapshots used to exceed the JSON reader's recursion limit.
    #[test]
    fn undo_restores_deleted_subtrees_deeper_than_the_json_recursion_limit(
        depth in 30..127usize,
        text in "[a-zé字🙂\\\\\"]{1,20}",
        all in any::<bool>(),
    ) {
        let env = MutationSession::new();
        let body = format!(
            "\\begin_layout Standard\n{}inside {text}\n{}\\end_layout\n\
             \\begin_layout Section\nsentinel\n\\end_layout\n",
            "\\begin_inset Box Frameless\nstatus open\n\n\\begin_layout Plain Layout\n"
                .repeat(depth),
            "\\end_layout\n\n\\end_inset\n".repeat(depth),
        );
        let file = env.write_lyx("nested.lyx", &body, "");
        let path = path_arg(&file);
        let before = fs::read(&file).unwrap();
        let selector = if all { "layout" } else { "layout[Standard]" };
        let output = env.run(&["delete", path, selector]);
        prop_assert_eq!(
            output["deleted_nodes"].as_u64(),
            Some(if all { depth as u64 + 2 } else { 1 }),
            "{}",
            output
        );
        prop_assert!(!fs::read_to_string(&file).unwrap().contains("inside"));
        let undo = env.run(&["undo", path]);
        prop_assert_eq!(&undo["method"], "snapshot", "{}", undo);
        prop_assert_eq!(fs::read(&file).unwrap(), before);
    }

    // An insertion or deletion changes a sibling list, but the surrounding
    // paragraphs already exist in the exact saved revision named by the hash.
    #[test]
    fn sibling_edits_keep_only_the_changed_ranges_and_survive_reopening(
        paragraphs in 6usize..100,
        index in any::<usize>(),
        operation in prop::sample::select(vec!["before", "after", "delete"]),
        tracked in any::<bool>(),
        break_lines in any::<bool>(),
        next in any::<usize>(),
        payload in "[a-zé字🙂]{1,16}",
    ) {
        let tracked = tracked && operation != "delete";
        let env = MutationSession::with_config(json!({
            "trackChanges":tracked, "authorName":"Alice", "refresh":"none", "sourceLines":true
        }));
        let at = index % paragraphs;
        let end = next % paragraphs;
        let count = 1 + usize::from(at != end);
        let mut body = String::new();
        for n in 0..paragraphs {
            let text = if at == n || end == n {
                "Chosen"
            } else {
                "Retain"
            };
            body.push_str(&format!(
                "\\begin_layout Standard\n{text} {n}\n\\begin_inset Foot\nstatus collapsed\n\n\\begin_layout Plain Layout\n{text} footnote {n}\n\\end_layout\n\n\\end_inset\nTail {n}\n\\end_layout\n\n"
            ));
        }
        let file = env.write_lyx("siblings.lyx", &body, AUTHORS);
        let path = path_arg(&file);
        let before = fs::read_to_string(&file).unwrap();
        let selector = "layout[Standard]:contains(Chosen)";
        let value = if break_lines {
            format!("Start\n{payload}\nEnd")
        } else {
            payload
        };
        if operation == "delete" {
            let report = env.run(&["delete", path, selector]);
            prop_assert_eq!(&report["deleted_nodes"], count, "{}", report);
        } else {
            let report = env.run(&[
                "insert", path, selector, operation, "--layout", "Standard", "--text", &value,
            ]);
            prop_assert_eq!(&report["matched_nodes"], count, "{}", report);
        }
        let saved = fs::read_to_string(&file).unwrap();
        prop_assert_ne!(&saved, &before);
        let home = env.home.path();
        let state = lq::resolve_state_paths(home, None).unwrap();
        let hash = lq::hash_text(&saved);
        let filename = state.undo.join(format!("{hash}.json"));
        let record = fs::read_to_string(&filename).unwrap();
        prop_assert!(
            !record.contains("Retain"),
            "included an unrelated sibling in {} bytes",
            record.len()
        );
        if operation == "delete" {
            prop_assert_eq!(record.matches("Chosen footnote").count(), count);
        }
        // The public API still returns an independently editable snapshot.
        let mut parsed = parse(&saved, false).unwrap();
        let snapshot = lq::load_snapshot(&mut parsed, &hash, &state).unwrap();
        let sibling = query(&parsed, "layout[Standard]:contains(Retain)").unwrap()[0];
        parsed.set_children(sibling, vec![]);
        for entry in snapshot.entries {
            let target = node_at_path(&parsed, &entry.path).unwrap();
            parsed.set_children(target, entry.children);
        }
        prop_assert_eq!(serialize(&parsed), before.clone());
        let undo = env.run(&["undo", path]);
        prop_assert_eq!(&undo["method"], "snapshot", "{}", undo);
        prop_assert_eq!(fs::read_to_string(&file).unwrap(), before);
        prop_assert!(!filename.exists());
    }

    // A compact snapshot depends on the post-edit tree. Never retain
    // nodes from an unrelated revision or a partially valid range.
    #[test]
    fn invalid_sibling_counts_fail_without_applying_any_entry(
        n in 3..40usize,
        damage in 0..10usize,
        other in "[a-z]{1,9}",
    ) {
        let env = MutationSession::with_config(json!({"trackChanges":false, "refresh":"none"}));
        let body = (0..n)
            .map(|i| format!("\\begin_layout Standard\nItem {i}\n\\end_layout\n\n"))
            .collect::<String>();
        let file = env.write_lyx("corrupt.lyx", &body, AUTHORS);
        let path = path_arg(&file);
        let report = env.run(&["delete", path, "layout:last"]);
        prop_assert_eq!(&report["deleted_nodes"], 1, "{}", report);
        let saved = fs::read_to_string(&file).unwrap();
        let state = lq::resolve_state_paths(env.home.path(), None).unwrap();
        let hash = lq::hash_text(&saved);
        let name = state.undo.join(format!("{hash}.json"));
        let bytes = fs::read(&name).unwrap();
        let mut different = parse(&saved.replace("Item 0", &other), false).unwrap();
        let copy = different.clone();
        prop_assert!(lq::load_snapshot(&mut different, &hash, &state).is_none());
        prop_assert_eq!(different, copy);
        let mut value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let range = &mut value["entries"][0]["children"];
        prop_assert!(range.is_object());
        let edit = range["edits"][0].clone();
        match damage {
            0 => range["count"] = json!(usize::MAX),
            1 => range["edits"][0]["start"] = json!(usize::MAX),
            2 => range["edits"][0]["end"] = json!(usize::MAX),
            3 => range["edits"][0]["restore"] = json!(null),
            4 => range["edits"][0]["restore"][0]["children"] = json!(false),
            5 => range["future"] = json!(true),
            6 => range["edits"][0]["end"] = json!(0),
            7 => range["edits"] = json!([edit, edit]),
            8 => range["edits"][0]["restore"] = json!([]),
            _ => range["count"] = json!(-1),
        }
        fs::write(&name, value.to_string()).unwrap();
        let mut doc = parse(&saved, false).unwrap();
        let snapshot = doc.clone();
        prop_assert!(lq::load_snapshot(&mut doc, &hash, &state).is_none());
        prop_assert_eq!(doc, snapshot);
        let invalid = env.run(&["undo", path]);
        prop_assert_eq!(&invalid["code"], "UNDO_STALE", "{}", invalid);
        prop_assert_eq!(fs::read_to_string(&file).unwrap(), saved);
        fs::write(&name, bytes).unwrap();
        let valid = env.run(&["undo", path]);
        prop_assert_eq!(&valid["method"], "snapshot", "{}", valid);
        prop_assert!(fs::read_to_string(&file).unwrap().contains(&body));
    }

    // Retrying a replacement with the same bytes must not displace
    // the snapshot of the last edit that actually changed the file.
    #[test]
    fn identical_saves_preserve_the_previous_edit(
        name in "[a-z]{2,9}",
        via_find in any::<bool>(),
        direct in any::<bool>(),
        late in any::<bool>(),
        long in any::<bool>(),
        siblings in 0usize..5,
        busy in any::<bool>(),
    ) {
        let env = MutationSession::with_config(json!({
            "sourceLines": true, "trackChanges": false, "refresh": "none"
        }));
        let mut body = String::new();
        for n in 0..siblings {
            body.push_str(&format!(
                "\\begin_layout Standard\nOther {n}\n\\end_layout\n"
            ));
        }
        if long {
            body.push_str("\\begin_layout Standard\n");
            body.push_str(&"字a".repeat(72000));
            body.push_str("\n\\end_layout\n");
        }
        let target = "\\begin_layout Standard\nOriginal\n\\end_layout\n";
        body.insert_str(if late { body.len() } else { 0 }, target);
        let file = env.write_lyx("identical.lyx", &body, "\\textclass article\n");
        let path = path_arg(&file);
        let before = fs::read_to_string(&file).unwrap();
        let directory = env.home.path().join(".lq/undo");
        if busy {
            fs::create_dir_all(&directory).unwrap();
            for i in 0..20 {
                let entry = json!({"filePath":format!("other{i}.lyx"), "entries":[]});
                fs::write(directory.join(format!("other{i}.json")), entry.to_string()).unwrap();
            }
        }
        let selector = match (direct, late) {
            (true, true) => "layout text:last",
            (true, false) => "layout text:first",
            (false, true) => "layout:last",
            (false, false) => "layout:first",
        };
        let edit = env.run(&["set", path, selector, &name]);
        prop_assert_eq!(&edit["modified_nodes"], 1, "{}", edit);
        let saved = fs::read_to_string(&file).unwrap();
        prop_assert_ne!(&before, &saved);
        let entry = directory.join(format!("{}.json", lq::hash_text(&saved)));
        let old = fs::read(&entry).unwrap();
        let mut retry = vec!["set", path, selector, &name];
        if via_find {
            retry.extend(["--find", name.as_str()]);
        }
        // A byte-identical retry should not make editors reload the file.
        let earlier = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(earlier)
            .unwrap();
        let stamped = fs::metadata(&file).unwrap().modified().unwrap();
        let result = env.run(&retry);
        prop_assert_eq!(&result["modified_nodes"], 1, "{}", result);
        prop_assert_eq!(fs::metadata(&file).unwrap().modified().unwrap(), stamped);
        prop_assert_eq!(fs::read_to_string(&file).unwrap(), saved);
        prop_assert!(
            fs::read(&entry).unwrap() == old,
            "lost the previous snapshot"
        );
        let restored = env.run(&["undo", path]);
        prop_assert_eq!(&restored["method"], "snapshot", "{}", restored);
        prop_assert_eq!(fs::read_to_string(&file).unwrap(), before);
        prop_assert!(!entry.exists());
    }

    // DL87 F6 also applies to the rows in changes and the undo file.
    // A missing paragraph must not turn into a reported edit merely
    // because another member of the selector had an occurrence.
    #[test]
    fn sparse_replacements_report_and_restore_only_the_original_hit_owners(
        size in 4..36usize,
        rank in any::<usize>(),
        tracked in any::<bool>(),
        overlap in any::<bool>(),
        swapped in any::<bool>(),
        note in any::<bool>(),
        multiline in any::<bool>(),
    ) {
        let env = MutationSession::with_config(json!({
            "sourceLines":true, "authorName":"Alice", "trackChanges":tracked
        }));
        let first = 1 + rank % (size - 2);
        let mut body = String::new();
        for n in 0..size {
            body.push_str("\\begin_layout Standard\n");
            if n == first || n == size - 1 {
                body.push_str(&format!("hit-{n} OLD\n"));
            } else {
                body.push_str(&format!("excluded-{n}\n"));
            }
            if note && n == 0 {
                body.push_str("\\begin_inset Note Note\nstatus collapsed\n\n\\begin_layout Plain Layout\nprivate OLD\n\\end_layout\n\n\\end_inset\n");
            }
            body.push_str("\\end_layout\n\n");
        }
        let file = env.write_lyx("sparse.lyx", &body, "\\textclass article\n");
        let path = path_arg(&file);
        let before = fs::read_to_string(&file).unwrap();
        let mut selector = if swapped {
            "layout[Standard]:last, layout[Standard]"
        } else {
            "layout[Standard], layout[Standard]:last"
        }
        .to_owned();
        if overlap {
            selector.push_str(", layout[Standard] text");
        }
        let value = if multiline { "new\nline" } else { "new" };
        let report = env.run(&["set", path, &selector, value, "--find", "OLD"]);
        prop_assert_eq!(&report["modified_nodes"], 2, "{}", report);
        let mut positions = vec![first, size - 1];
        if swapped {
            positions.reverse();
        }
        let expected_lines = |input: &str| {
            let lines: Vec<_> = input
                .lines()
                .enumerate()
                .filter_map(|(i, row)| (row == "\\begin_layout Standard").then_some(i + 1))
                .collect();
            positions.iter().map(|&n| lines[n]).collect::<Vec<_>>()
        };
        let saved = fs::read_to_string(&file).unwrap();
        let rows = report["changes"].as_array().unwrap();
        prop_assert_eq!(rows.len(), 2);
        for ((row, n), line) in rows.iter().zip(&positions).zip(expected_lines(&saved)) {
            prop_assert_eq!(&row["line"], line);
            prop_assert!(
                row["text"].as_str().unwrap().contains(&format!("hit-{n}")),
                "{}",
                row
            );
        }
        if note {
            prop_assert!(saved.contains("private OLD"));
        }
        let name = format!("{}.json", lq::hash_text(&saved));
        let snapshot = fs::read_to_string(env.home.path().join(".lq/undo").join(name)).unwrap();
        prop_assert!(!snapshot.contains("excluded-") && !snapshot.contains("private OLD"));
        let undo = env.run(&["undo", path]);
        let restored: Vec<_> = undo["changes"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["label"] != "header")
            .map(|row| row["line"].as_u64().unwrap() as usize)
            .collect();
        prop_assert_eq!(restored, expected_lines(&before));
        prop_assert_eq!(fs::read_to_string(&file).unwrap(), before);
    }

    // A tracked paragraph stays in place. It must not drag untouched
    // siblings (or private notes inside them) into the undo file.
    #[test]
    fn tracked_paragraph_deletions_restore_the_target_lines_without_copying_neighbors(
        count in 2..35usize,
        start in any::<usize>(),
        second in any::<usize>(),
        nested in any::<bool>(),
        old_author in any::<bool>(),
    ) {
        let env = MutationSession::with_config(json!({
            "sourceLines":true, "trackChanges":true, "authorName":"Alice"
        }));
        let a = start % count;
        let b = second % count;
        let mut body = String::new();
        for i in 0..count {
            let author = if old_author && i == a {
                "\\change_inserted 1 9\n"
            } else {
                ""
            };
            let end = if author.is_empty() {
                ""
            } else {
                "\\change_unchanged\n"
            };
            body.push_str(&format!(
                "\\begin_layout Standard\n{author}Target-{i}.\n{end}\\end_layout\n\n"
            ));
            if nested {
                body.push_str(
                    "\\begin_layout Labeling\nKeep\n\\begin_inset Note Note\nstatus collapsed\n\n\
                     \\begin_layout Plain Layout\nPrivate memo\n\\end_layout\n\n\\end_inset\n\\end_layout\n"
                );
            }
        }
        let file = env.write_lyx("tracked.lyx", &body, AUTHORS);
        let before = fs::read_to_string(&file).unwrap();
        let lines: Vec<_> = before
            .lines()
            .enumerate()
            .filter_map(|(i, s)| (s == "\\begin_layout Standard").then_some(i + 1))
            .collect();
        let sel = format!(
            "layout[Standard]:nth-match({}),layout[Standard]:nth-match({})",
            a + 1,
            b + 1
        );
        let path = path_arg(&file);
        let report = env.run(&["delete", path, &sel]);
        let n = if a == b { 1 } else { 2 };
        prop_assert_eq!(&report["tracked_deleted_nodes"], n, "{}", report);
        let bytes = fs::read_to_string(&file).unwrap();
        let name = format!("{}.json", lq::hash_text(&bytes));
        let snapshot = fs::read_to_string(env.home.path().join(".lq/undo").join(name)).unwrap();
        prop_assert_eq!(snapshot.matches("Target-").count(), n as usize);
        prop_assert!(!snapshot.contains("Private memo"));
        let undo = env.run(&["undo", path]);
        prop_assert_eq!(&undo["method"], "snapshot", "{}", undo);
        let mut targets = vec![lines[a], lines[b]];
        targets.dedup();
        let restored: Vec<_> = undo["changes"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["label"] != "header")
            .map(|row| row["line"].as_u64().unwrap() as usize)
            .collect();
        prop_assert_eq!(restored, targets);
        prop_assert_eq!(fs::read_to_string(&file).unwrap(), before);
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
        let undo_file = fs::read_dir(env.home.path().join(".lq/undo"))
            .unwrap()
            .flatten()
            .map(|entry| entry.path())
            .find(|p| p.extension().is_some_and(|ext| ext == "json"))
            .unwrap();
        let bytes = fs::read_to_string(undo_file).unwrap();
        let snapshot: serde_json::Value = serde_json::from_str(&bytes).unwrap();
        // The body covers all n inner paragraphs. The header is independent.
        prop_assert_eq!(snapshot["entries"].as_array().unwrap().len(), 2);
        prop_assert_eq!(bytes.matches("secret").count(), n);
        let undo = env.run(&["undo", path]);
        prop_assert_eq!(undo["method"].as_str(), Some("snapshot"), "{}", undo);
        prop_assert_eq!(fs::read(&file).unwrap(), before);
    }

    // DL87 F5, DL94, DL102 and DL103. A no-op needs a specific next step.
    // It must leave both the file and the previous snapshot untouched.
    #[test]
    fn replay_distinguishes_wrong_owner_wrong_level_and_absent_changes(
        kind in 0..7usize,
        count in 1..6usize,
        token in "[a-z字]{2,10}",
        registered in any::<bool>(),
        deleted in any::<bool>(),
    ) {
        let env = MutationSession::tracked(if registered { "Alice" } else { "Visitor" });
        let change = if deleted { "deleted" } else { "inserted" };
        let mark = format!("\\change_{change} 2 99\n{token}\n\\change_unchanged\n");
        let nested = format!(
            "\\begin_inset Foot\nstatus collapsed\n\\begin_layout Plain Layout\n{mark}\\end_layout\n\\end_inset\n"
        );
        let (inside, selector, sub, phrase) = match kind {
            0 => ("", "layout[Standard]", None, "No tracked changes"),
            1 => (&mark[..], "layout[Standard]", None, "none belong to author"),
            2 => (
                &mark[..],
                "layout[Standard]",
                Some(token.as_str()),
                "another author",
            ),
            3 => (
                &mark[..],
                "layout[Standard]",
                Some("ABSENT"),
                "No tracked change matching",
            ),
            4 => (&nested[..], "layout[Standard]", None, "nested inside"),
            5 => (
                &mark[..],
                "layout[Standard] text",
                None,
                "only text/property",
            ),
            _ => (
                &mark[..],
                "layout[Standard] property[emph]",
                None,
                "only text/property",
            ),
        };
        let body = format!(
            "\\begin_layout Standard\n\\emph on\nKEEP\n\\emph default\n{inside}\\end_layout\n"
        )
        .repeat(count);
        let file = env.write_lyx(
            "diagnostics.lyx",
            &body,
            &format!("{AUTHORS}\\language english\n"),
        );
        let path = path_arg(&file);
        let before = fs::read(&file).unwrap();
        let set = env.run(&["set", path, "header property[language]", "german"]);
        prop_assert_eq!(&set["modified_nodes"], 1, "{}", set);
        let changed = fs::read(&file).unwrap();
        let mut args = vec!["undo", path, selector];
        args.extend(sub);
        let result = env.run(&args);
        prop_assert_eq!(&result["undone_changes"], 0, "{}", result);
        prop_assert_eq!(&result["method"], "replay");
        prop_assert_eq!(result["changes"].as_array().unwrap().len(), 0);
        let warning = json_warnings(&result).join(" ");
        prop_assert!(warning.contains(phrase), "{}", result);
        if kind == 1 || kind == 2 {
            prop_assert!(
                warning.contains(if registered { "Alice" } else { "Visitor" }),
                "{}",
                result
            );
        }
        prop_assert_eq!(fs::read(&file).unwrap(), changed);
        let snapshot = env.run(&["undo", path]);
        prop_assert_eq!(&snapshot["method"], "snapshot", "{}", snapshot);
        prop_assert_eq!(fs::read(file).unwrap(), before);
    }

    // DL102 and DL103 F1. The blast-radius warning counts paragraphs with
    // actual reverts separately from the number of reverted change regions.
    #[test]
    fn replay_reports_matched_blocks_affected_blocks_and_complete_labels(
        n in 2..8usize,
        m in 1..5usize,
        needle in proptest::sample::select(vec!["run", "字", "🙂", "é"]),
        repeat in 1..85usize,
        filtered in any::<bool>(),
    ) {
        let env = MutationSession::tracked("Alice");
        let mut body = String::new();
        let mut labels = Vec::new();
        for p in 0..n {
            body.push_str("\\begin_layout Standard\n");
            let mine = p % 2 == 0;
            for i in 0..m {
                let token = if i % 2 == 0 {
                    needle.repeat(repeat)
                } else {
                    "SPARE".to_owned()
                };
                let kind = if (p + i) % 2 == 0 {
                    "deleted"
                } else {
                    "inserted"
                };
                let text = format!("{token}({p},{i})");
                body.push_str(&format!(
                    "\\change_{kind} {} 100\n{text}\n\\change_unchanged\n|\n",
                    if mine { 1 } else { 2 }
                ));
                if mine && (!filtered || i % 2 == 0) {
                    let mut short = text;
                    if short.len() > 60 {
                        while short.len() > 60 {
                            short.pop();
                        }
                        short.push_str("...");
                    }
                    labels.push(format!("change_{kind}{{{short}}}"));
                }
            }
            body.push_str("\\end_layout\n");
        }
        let file = env.write_lyx("report.lyx", &body, AUTHORS);
        let path = path_arg(&file);
        let before = fs::read(&file).unwrap();
        let mut args = vec!["undo", path, "layout"];
        if filtered {
            args.push(needle);
        }
        let replay = env.run(&args);
        prop_assert_eq!(
            replay["undone_changes"].as_u64(),
            Some(labels.len() as u64),
            "{}",
            replay
        );
        let actual = replay["changes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["label"].as_str().unwrap())
            .collect::<Vec<_>>();
        prop_assert_eq!(actual, labels);
        let warnings = json_warnings(&replay).join(" ");
        prop_assert!(
            warnings.contains(&format!("matches {n} nodes")),
            "{}",
            warnings
        );
        prop_assert!(
            warnings.contains(&format!("in {} of them", n.div_ceil(2))),
            "{}",
            warnings
        );
        prop_assert!(warnings.contains("lq undo"), "{}", warnings);
        let unchanged = fs::read(&file).unwrap();
        let repeated = env.run(&args);
        prop_assert_eq!(&repeated["undone_changes"], 0, "{}", repeated);
        prop_assert_eq!(fs::read(&file).unwrap(), unchanged);
        env.run(&["undo", path]);
        prop_assert_eq!(fs::read(file).unwrap(), before);
    }

    // DL127 F1. Rejecting the second author's deletion makes the first
    // replacement current text before the first author's remaining deletion.
    #[test]
    fn rejecting_an_edit_to_another_authors_insertion_follows_the_lyx_reject_chain(
        original in "[a-fé]{1,12}",
        first in "[g-z字]{1,12}",
        second in "[A-Z🙂]{1,12}",
        flip in any::<bool>(),
        text in any::<bool>(),
    ) {
        let (a, b) = if flip {
            ("Bob", "Alice")
        } else {
            ("Alice", "Bob")
        };
        let one = MutationSession::tracked(a);
        let two = MutationSession::tracked(b);
        let body = format!("\\begin_layout Standard\n<{original}>\n\\end_layout\n");
        let file = one.write_lyx("reject.lyx", &body, AUTHORS);
        let path = path_arg(&file);
        let selector = if text { "layout text" } else { "layout" };
        let edit = one.run(&["set", path, selector, &first, "--find", &original]);
        prop_assert_eq!(&edit["modified_nodes"], 1, "{}", edit);
        let edit = two.run(&["set", path, selector, &second, "--find", &first]);
        prop_assert_eq!(&edit["modified_nodes"], 1, "{}", edit);
        let undo = two.run(&["undo", path, "layout"]);
        prop_assert_eq!(&undo["undone_changes"], 2, "{}", undo);
        let saved = fs::read_to_string(&file).unwrap();
        let expected = format!("\\change_deleted {} ", if flip { 2 } else { 1 });
        prop_assert!(saved.contains(&expected), "{}", saved);
        prop_assert!(!saved.contains(&format!("\n{second}\n")), "{}", saved);
        prop_assert!(
            saved
                .split_once(&expected)
                .unwrap()
                .0
                .contains(&format!("\n{first}\n")),
            "{}",
            saved
        );
        let undo = one.run(&["undo", path, "layout"]);
        prop_assert_eq!(&undo["undone_changes"], 1, "{}", undo);
        let saved = fs::read_to_string(file).unwrap();
        let after = saved
            .split_once("\\begin_layout Standard\n")
            .unwrap()
            .1
            .split_once("\\end_layout")
            .unwrap()
            .0;
        prop_assert_eq!(after, format!("<\n{first}\n{original}\n>\n"));
    }

    #[test]
    fn restoring_wide_child_lists_preserves_interleaved_text_properties_and_insets(
        copies in 30..155usize,
        word in "[a-zé字🙂\"\\\\]{1,16}",
        tracked in any::<bool>(),
        insert in any::<bool>(),
        wrapped in any::<bool>(),
    ) {
        let env =
            MutationSession::with_config(json!({"authorName":"Alice","trackChanges":tracked}));
        let mut body = String::new();
        for n in 0..copies {
            if !wrapped || n == 0 {
                body.push_str("\\begin_layout Standard\n");
            }
            body.push_str(&format!(
                "before {n}\n\\series bold\nword {word}\n\\series default\n"
            ));
            if n % 2 == 0 {
                body.push_str(&format!(
                    "\\begin_inset Foot\nstatus collapsed\n\n\\begin_layout Plain Layout\nnote {n} {word}\n\\end_layout\n\n\\end_inset\n"
                ));
            }
            body.push_str(&format!(
                "\\change_deleted 2 {}\nold {word}\n\\change_unchanged\nafter {n}\n",
                900 + n
            ));
            if !wrapped || n + 1 == copies {
                body.push_str("\\end_layout\n");
            }
        }
        let file = env.write_lyx("wide.lyx", &body, AUTHORS);
        let path = path_arg(&file);
        let before = fs::read(&file).unwrap();
        if insert {
            env.run(&[
                "insert",
                path,
                "layout[Standard]:last",
                "after",
                "--layout",
                "Standard",
                "--text",
                "added",
            ]);
        } else {
            env.run(&["set", path, "layout[Standard]", "start", "--find", "before"]);
        }
        prop_assert_ne!(fs::read(&file).unwrap(), before.clone());
        let undo = env.run(&["undo", path]);
        prop_assert_eq!(&undo["method"], "snapshot", "{}", undo);
        prop_assert_eq!(fs::read(&file).unwrap(), before);
    }


    // Supplying a table over stdin lets a second writer save after lq has
    // parsed the file, with no sleeps or assumptions about process startup.
    #[test]
    fn a_newer_save_during_input_survives_and_keeps_the_previous_undo(
        copies in 1..6usize,
        padding in prop::sample::select(vec![0usize, 123, 131072, 262143]),
        action in 0..5usize,
        tracked in any::<bool>(),
        word in "[a-z字]{2,8}",
    ) {
        use std::io::Write;
        let env =
            MutationSession::with_config(json!({"trackChanges":tracked,"authorName":"Alice"}));
        let body = format!(
            "\\begin_layout Standard\n{}start\n\\end_layout\n{}",
            "X".repeat(padding),
            "\\begin_layout Standard\nbefore\n\\end_layout\n".repeat(copies)
        );
        let file = env.write_lyx("changed.lyx", &body, AUTHORS);
        let path = path_arg(&file);
        let before = fs::read(&file).unwrap();
        let edited = env.run(&["set", path, "layout:last", "original"]);
        prop_assert_eq!(&edited["modified_nodes"], 1, "{}", edited);
        let input = fs::read_to_string(&file).unwrap();
        let other = match action {
            0 => None,
            1 => Some(input.replace("start", "other")),
            2 => Some(input.replace("start", "s")),
            3 => Some(input.replace("start", &format!("later-{word}"))),
            _ => Some(input.clone()),
        };
        let result = env.pipe_input(
            &["insert", path, "layout:last", "after", "--table-file", "-"],
            |mut pipe| {
                pipe.write_all(&vec![b' '; 2 * 1024 * 1024]).unwrap();
                match &other {
                    None => fs::remove_file(&file).unwrap(),
                    Some(text) => fs::write(&file, text).unwrap(),
                }
                pipe.write_all(br#"[["cell"]]"#).unwrap();
            },
        );
        if action == 4 {
            prop_assert_eq!(&result["matched_nodes"], 1, "{}", result);
            let undo = env.run(&["undo", path]);
            prop_assert_eq!(&undo["method"], "snapshot", "{}", undo);
            prop_assert_eq!(fs::read_to_string(&file).unwrap(), input);
        } else {
            prop_assert_eq!(&result["code"], "WRITE_ERROR", "{}", result);
            prop_assert!(
                result["message"].as_str().unwrap().contains("read"),
                "{}",
                result
            );
            prop_assert_eq!(fs::read_to_string(&file).ok(), other);
            fs::write(&file, &input).unwrap();
            let undo = env.run(&["undo", path]);
            prop_assert_eq!(&undo["method"], "snapshot", "{}", undo);
            prop_assert_eq!(fs::read(&file).unwrap(), before);
        }
    }
}
