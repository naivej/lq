use crate::common::{MutationSession, path_arg};
use lq::{AuthorError, parse, resolve_author_id, serialize};
use proptest::prelude::*;
use serde_json::json;
use std::fs;

fn document(header: &str, body: &str) -> lq::Document {
    parse(&format!("#LyX\n\\begin_document\n\\begin_header\n{header}\\end_header\n\\begin_body\n\\begin_layout Standard\n{body}\n\\end_layout\n\\end_body\n\\end_document\n"), false).unwrap()
}

proptest! {
    #![proptest_config(crate::common::property_cases(256))]

    // DL54, DL74, DL127 and the 0.9.8 reviewer-identity fixes. Generate an
    // ID in one document, then exercise legacy and orphan records in another.
    #[test]
    fn registering_an_author_is_stable_and_never_claims_an_occupied_id(
        name in "[A-Zé韓λ][a-zA-Zé漢🙂]{0,15}",
        malformed in 0..5u8,
        ts in 1..i32::MAX,
    ) {
        let mut fresh = document("", "first");
        let id = resolve_author_id(&mut fresh, &name).unwrap();
        let registered = serialize(&fresh);
        prop_assert_eq!(resolve_author_id(&mut fresh, &name), Ok(id));
        prop_assert_eq!(serialize(&fresh), registered.clone());
        prop_assert_eq!(registered.matches("\\author ").count(), 1);
        let mut other = document("\\textclass book\n", "unrelated");
        prop_assert_eq!(resolve_author_id(&mut other, &name), Ok(id));

        let record = match malformed {
            0 => format!("\\author {id} \"Someone Else\"\n"),
            1 => format!("\\author {id} \"{name}\" Reviewer\"\n"),
            2 => format!("\\author {id} \"{name}\"\n\\author {id} \"Conflict Name\"\n"),
            3 => format!("\\author {id} \"missing end\n"),
            _ => String::new(),
        };
        let mut occupied = document(
            &record,
            &format!("\\change_deleted {id} {ts}\nPast\n\\change_unchanged"),
        );
        let before = serialize(&occupied);
        let error = resolve_author_id(&mut occupied, &name).unwrap_err();
        if record.is_empty() {
            prop_assert_eq!(error, AuthorError::OrphanedChange(id));
        } else {
            prop_assert_eq!(
                error,
                AuthorError::IdInUse {
                    id,
                    name: (malformed == 0).then(|| "Someone Else".into())
                }
            );
        }
        prop_assert_eq!(serialize(&occupied), before);
    }

    #[test]
    fn unique_saved_authors_win_and_conflicting_names_are_order_independent(
        name in "[A-Zé][a-zéλ]{1,9}",
        left in 1..i32::MAX,
        right in i32::MIN..0,
        repeat in 1..5usize,
        spacing in prop::sample::select(vec![" ", "    ", "\t"]),
    ) {
        let first = format!("\\author {left}{spacing}\"{name}\" a@example.org\n").repeat(repeat);
        let second = format!("\\author {right} \"{name}\" b@example.org\n");
        let mut existing = document(&first, "good");
        let before = serialize(&existing);
        prop_assert_eq!(resolve_author_id(&mut existing, &name), Ok(left));
        prop_assert_eq!(serialize(&existing), before);
        for records in [format!("{first}{second}"), format!("{second}{first}")] {
            let mut ambiguous = document(&records, "ambiguous");
            let before = serialize(&ambiguous);
            prop_assert_eq!(
                resolve_author_id(&mut ambiguous, &name),
                Err(AuthorError::Ambiguous {
                    name: name.clone(),
                    ids: vec![right, left]
                })
            );
            prop_assert_eq!(serialize(&ambiguous), before);
        }
    }
}

proptest! {
    #![proptest_config(crate::common::property_cases(10))]

    #[test]
    fn unrepresentable_names_cannot_modify_settings_or_tracked_files(
        prefix in "[A-Za-zé]{1,7}",
        bad in prop::sample::select(vec!["\"", "\r", "\n", "\r\n"]),
        suffix in "[A-Za-zλ]{1,5}",
        global in any::<bool>(),
    ) {
        let name = format!("{prefix}{bad}{suffix}");
        let env = MutationSession::tracked(&name);
        let file = env.write_lyx(
            "name.lyx",
            "\\begin_layout Standard\noriginal\n\\end_layout\n",
            "",
        );
        let path = path_arg(&file);
        let before = fs::read(&file).unwrap();
        let config = env.home.path().join(".lq/config.json");
        let settings = fs::read(&config).unwrap();
        let mut args = vec!["init", "--author-name", &name];
        if global {
            args.push("--global");
        }
        let rejected = env.run(&args);
        prop_assert_eq!(rejected["code"].as_str(), Some("INVALID_FLAG"));
        prop_assert_eq!(fs::read(&config).unwrap(), settings);
        prop_assert!(!env.work.path().join(".lq/config.json").exists());
        for command in [
            vec!["set", path, "layout", "changed"],
            vec!["delete", path, "layout"],
            vec!["undo", path, "layout"],
        ] {
            let result = env.run(&command);
            prop_assert_eq!(result["code"].as_str(), Some("INVALID_CONFIG"));
            prop_assert!(
                result["message"]
                    .as_str()
                    .unwrap()
                    .contains("--author-name")
            );
            prop_assert_eq!(fs::read(&file).unwrap(), before.clone());
        }
        prop_assert_eq!(
            env.run(&["read", path, "layout"])["count"].as_u64(),
            Some(1)
        );
    }

    #[test]
    fn failed_authorship_checks_leave_the_last_effective_undo_intact(
        name in "[A-Za-z]{3,12}",
        collision in any::<bool>(),
        reverse in any::<bool>(),
        id in 1..9999i32,
    ) {
        let env = MutationSession::with_config(json!({"authorName":name}));
        let (header, expected) = if collision {
            let hash = resolve_author_id(&mut document("", ""), &name).unwrap();
            (
                format!("\\author {hash} \"Another Name\"\n"),
                "AUTHOR_ID_COLLISION",
            )
        } else {
            let ids = if reverse { [id, -id] } else { [-id, id] };
            (
                ids.map(|n| format!("\\author {n} \"{name}\"\n")).concat(),
                "AMBIGUOUS_AUTHOR",
            )
        };
        let file = env.write_lyx(
            "identity.lyx",
            "\\begin_layout Standard\noriginal\n\\end_layout\n",
            &header,
        );
        let path = path_arg(&file);
        let original = fs::read(&file).unwrap();
        let edit = env.run(&["set", path, "layout", "first"]);
        prop_assert_eq!(edit["modified_nodes"].as_u64(), Some(1));
        let updated = fs::read(&file).unwrap();
        env.run(&["init", "--global", "--track-changes", "on"]);
        for command in [
            vec!["set", path, "layout", "second"],
            vec!["delete", path, "layout"],
            vec![
                "insert", path, "layout", "after", "--layout", "Standard", "--text", "new",
            ],
        ] {
            let result = env.run(&command);
            prop_assert_eq!(result["code"].as_str(), Some(expected));
            prop_assert_eq!(fs::read(&file).unwrap(), updated.clone());
        }
        let undo = env.run(&["undo", path]);
        prop_assert_eq!(undo["method"].as_str(), Some("snapshot"));
        prop_assert_eq!(fs::read(&file).unwrap(), original);
    }
}
