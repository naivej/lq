use super::*;
use lq::{EnvMap, StateScope, get_user_home_dir, resolve_init_state_paths, resolve_state_paths};
use proptest::prelude::*;
use serde_json::json;
use std::path::{Path, PathBuf};

fn config(path: &Path) -> serde_json::Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

proptest! {
    #![proptest_config(crate::common::property_cases(256))]

    #[test]
    fn native_and_git_bash_homes_choose_the_expected_profile(
        drive in "[a-zA-Z]",
        tail in "[a-zA-Z0-9 ]{1,18}",
        style in 0usize..4,
    ) {
        let profile = r"Z:\Profile";
        let native = format!(r"{}:\Users\{tail}", drive.to_ascii_uppercase());
        let home = match style {
            0 => format!("/{drive}/Users/{tail}"),
            1 => native.clone(),
            2 => format!("/home/{tail}"),
            _ => String::new(),
        };
        let env = EnvMap::from([
            ("USERPROFILE".into(), profile.into()),
            ("HOME".into(), home.clone()),
        ]);
        let expected = if cfg!(windows) {
            if style < 2 { &native } else { profile }
        } else if home.is_empty() {
            profile
        } else {
            &home
        };
        prop_assert_eq!(get_user_home_dir(Some(&env)), Some(PathBuf::from(expected)));
    }
}

proptest! {
    #![proptest_config(crate::common::property_cases(10))]

    #[test]
    fn nearest_project_marker_owns_config_cache_and_undo(
        levels in prop::collection::vec(any::<bool>(), 1..7),
        with_home in any::<bool>(),
        global in any::<bool>(),
    ) {
        let project = WorkDir::new();
        let home = IsolatedHome::new();
        let mut env = EnvMap::new();
        if with_home {
            env.insert("HOME".into(), path_arg(home.path()).into());
        }
        let mut cwd = project.path().to_owned();
        let mut target = cwd.join(".lq");
        fs::create_dir(&target).unwrap();
        for (index, marker) in levels.into_iter().enumerate() {
            cwd.push(format!("章节 {index}"));
            fs::create_dir(&cwd).unwrap();
            if marker {
                target = cwd.join(".lq");
                fs::create_dir(&target).unwrap();
            }
        }
        let paths = resolve_state_paths(&cwd, Some(&env)).unwrap();
        prop_assert_eq!(paths.scope, StateScope::Local);
        prop_assert_eq!(paths.config, target.join("config.json"));
        prop_assert_eq!(paths.cache, target.join("cache"));
        prop_assert_eq!(paths.undo, target.join("undo"));
        let init = resolve_init_state_paths(global, &cwd, Some(&env));
        let expected = if global {
            with_home.then(|| home.path().join(".lq"))
        } else {
            Some(target)
        };
        prop_assert_eq!(init.map(|paths| paths.root), expected);
    }

    #[test]
    fn init_keeps_unrelated_settings_and_never_inherits_a_different_scope(
        author in "[a-zA-Z]{1,12}",
        tracked in any::<bool>(),
        lines in any::<bool>(),
        limit in 0u32..100_000,
        invalid in prop::sample::select(vec![".5", "e1", "-1", " ", "x", "+1", "９"]),
    ) {
        let project = WorkDir::new();
        let home = IsolatedHome::new();
        let root = project.path().join(".lq");
        let nested = project.path().join("nested");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&nested).unwrap();
        let local_file = root.join("config.json");
        let global_file = home.path().join(".lq/config.json");
        let original = json!({"trackChanges":false, "maxCacheEntries":5, "authorName":"global", "refresh":"none"});
        fs::write(&global_file, original.to_string()).unwrap();

        let create = run_cli_no_home(
            &["init", "--max-cache-entries", &limit.to_string()],
            &nested,
        );
        prop_assert_eq!(create.code, 0);
        let created = json_stdout(&create);
        prop_assert_eq!(&created["scope"], "local");
        prop_assert_eq!(&created["data"]["authorName"], "lq user");
        prop_assert_eq!(&created["data"]["trackChanges"], true);
        prop_assert!(
            !common::json_warnings(&created)
                .iter()
                .any(|msg| msg.contains("config.json"))
        );
        let on = |b| if b { "on" } else { "off" };
        let update = run_cli_with(
            &[
                "init",
                "--track-changes",
                on(tracked),
                "--source-lines",
                on(lines),
                "--author-name",
                &author,
            ],
            &home,
            &nested,
        );
        prop_assert_eq!(update.code, 0);
        let local = config(&local_file);
        prop_assert_eq!(&local["trackChanges"], tracked);
        prop_assert_eq!(&local["authorName"], author.as_str());
        prop_assert_eq!(&local["sourceLines"], lines);
        prop_assert_eq!(&local["maxCacheEntries"], limit);
        prop_assert_eq!(config(&global_file), original);

        let before = fs::read(&local_file).unwrap();
        let bad = format!("{limit}{invalid}");
        let result = run_cli_with(&["init", "--max-cache-entries", &bad], &home, &nested);
        prop_assert_eq!(&json_stdout(&result)["code"], "INVALID_FLAG");
        let result = run_cli_with(
            &["init", "--global", "--source-lines", on(!lines)],
            &home,
            &nested,
        );
        prop_assert_eq!(result.code, 0);
        prop_assert_eq!(&config(&global_file)["sourceLines"], !lines);
        prop_assert_eq!(&config(&global_file)["maxCacheEntries"], 5);
        prop_assert_eq!(fs::read(&local_file).unwrap(), before);
        prop_assert!(!nested.join(".lq").exists());
    }

    #[test]
    fn a_project_snapshot_cannot_be_replayed_from_another_working_directory(
        before in "[A-Za-z]{1,18}",
        after in "[A-Za-z]{1,18}",
        lines in any::<bool>(),
    ) {
        let home = IsolatedHome::new();
        let project = WorkDir::new();
        let other = WorkDir::new();
        let files = MutationSession::new();
        for work in [&project, &other] {
            let root = work.path().join(".lq");
            fs::create_dir(&root).unwrap();
            fs::write(
                root.join("config.json"),
                json!({
                    "refresh":"none", "trackChanges":false, "sourceLines":lines,
                })
                .to_string(),
            )
            .unwrap();
        }
        let body = format!("\\begin_layout Standard\nBefore {before}\n\\end_layout\n");
        let file = files.write_lyx("outside the project.lyx", &body, "");
        let original = fs::read(&file).unwrap();
        let path = path_arg(&file);
        let result = run_cli_with(
            &["set", path, "layout", &format!("After {after}")],
            &home,
            project.path(),
        );
        prop_assert_eq!(result.code, 0);
        let saved = fs::read(&file).unwrap();
        prop_assert_ne!(&saved, &original);
        let missing = run_cli_with(&["undo", path], &home, other.path());
        prop_assert_ne!(missing.code, 0);
        prop_assert_eq!(fs::read(&file).unwrap(), saved);
        let undone = run_cli_with(&["undo", path], &home, project.path());
        prop_assert_eq!(&json_stdout(&undone)["method"], "snapshot");
        prop_assert_eq!(fs::read(&file).unwrap(), original);
        prop_assert!(!home.path().join(".lq/undo").exists());
    }
}
