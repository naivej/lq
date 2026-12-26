use super::*;
use proptest::prelude::*;

proptest! {
    #![proptest_config(crate::common::property_cases(14))]

    #[test]
    fn end_of_options_and_equals_keep_literal_values_including_help_and_version(
        switch in prop::sample::select(vec![
            "-h",
            "-V",
            "--",
            "--rich",
            "--version",
            "--help",
            "--find",
            "--text",
            "--replace-all",
            "--count",
            "-12",
        ]),
        suffix in prop_oneof![Just(String::new()), "=[A-Za-z0-9=]{1,14}", " [a-z]{2,9}"],
    ) {
        let env = MutationSession::new();
        let file = env.write_lyx(
            "text options.lyx",
            "\\begin_layout Standard\nInitial\n\\end_layout\n",
            "",
        );
        let path = path_arg(&file);
        let value = format!("{switch}{suffix}");
        let result = env.run(&["set", path, "layout", "--", &value]);
        prop_assert_eq!(&result["modified_nodes"], 1);
        let inserted = env.run(&[
            "insert",
            path,
            "layout",
            "after",
            "--layout=Standard",
            &format!("--text={value}"),
        ]);
        prop_assert_eq!(&inserted["matched_nodes"], 1);
        let read = env.run(&["read", path, "--text-only", "--", "layout[Standard]"]);
        let expected = format!("layout[Standard] {value}\n\nlayout[Standard] {value}\n");
        prop_assert_eq!(&read["text"], expected.as_str());
    }

    #[test]
    fn typed_flags_fail_before_mutating_and_identify_the_offending_option(
        option in prop::sample::select(vec![
            "--find",
            "--text",
            "--layout",
            "--cite",
            "--ref",
            "--formula",
            "--label",
            "--table",
            "--raw-file",
            "--table-file",
            "--footnote",
        ]),
        unknown in "[a-z]{1,10}",
        suffix in "[a-zA-Z0-9]{1,10}",
        command in prop::sample::select(lq::KNOWN_COMMANDS.to_vec()),
    ) {
        let env = MutationSession::new();
        let file = env.write_lyx(
            "flags.lyx",
            "\\begin_layout Standard\nOriginal\n\\end_layout\n",
            "",
        );
        let path = path_arg(&file);
        let before = fs::read(&file).unwrap();
        let tag = format!("--unknown-{unknown}");
        let result = env.run(&[command, path, &tag, "layout[Standard]"]);
        prop_assert_eq!(&result["code"], "INVALID_FLAG");
        let msg = result["message"].as_str().unwrap();
        prop_assert!(msg.contains(&tag) && !msg.contains("layout[Standard]"));
        let missing = if option == "--find" {
            env.run(&["set", path, "layout", "changed", option, "--replace-all"])
        } else {
            env.run(&["insert", path, "layout", "after", option, "--find"])
        };
        prop_assert_eq!(&missing["code"], "INVALID_FLAG");
        let msg = missing["message"].as_str().unwrap();
        prop_assert!(
            msg.contains(option) && msg.contains("requires a value"),
            "{}",
            msg
        );
        let flag = format!("--replace-all={suffix}");
        let bad = env.run(&["set", path, "layout", "changed", &flag]);
        prop_assert_eq!(&bad["code"], "INVALID_FLAG");
        prop_assert!(
            bad["message"]
                .as_str()
                .unwrap()
                .contains("does not take a value")
        );
        let extra = env.run(&["delete", path, "layout", &suffix]);
        prop_assert_eq!(&extra["code"], "INVALID_FLAG");
        prop_assert_eq!(fs::read(&file).unwrap(), before);
    }

    #[test]
    fn help_and_version_are_stateless_and_reject_accidental_values(
        command in prop::sample::select(lq::KNOWN_COMMANDS.to_vec()),
        help in prop::sample::select(vec!["-h", "--help"]),
        version in prop::sample::select(vec!["-V", "--version"]),
        value in "[a-zA-Z0-9]{1,12}",
        first in any::<bool>(),
    ) {
        let work = WorkDir::new();
        let call = |args: &[&str]| run_cli_no_home(args, work.path());
        let direct = if first {
            call(&[help, command])
        } else {
            call(&[command, help])
        };
        let topic = call(&["help", command, "--rich=never"]);
        prop_assert_eq!(direct.code, 0);
        prop_assert_eq!(topic.code, 0);
        prop_assert_eq!(direct.stdout, topic.stdout);
        let home = call(&[help]);
        prop_assert_eq!(call(&[version, help]).stdout, home.stdout);
        prop_assert_eq!(
            call(&[version]).stdout,
            concat!("lq ", env!("CARGO_PKG_VERSION"), "\n")
        );
        let accidental = if first {
            call(&[version, &value])
        } else {
            call(&[&format!("{version}={value}")])
        };
        prop_assert_eq!(err_code(&accidental), "INVALID_FLAG");
        prop_assert!(err_message(&accidental).contains("--version"));
        prop_assert!(!work.path().join(".lq").exists());
    }

    #[test]
    fn following_further_reading_preserves_text_or_selected_terminal_style(
        page in prop::sample::select(lq::HELP_PAGES),
        steps in prop::collection::vec((0usize..30, any::<bool>(), 0usize..3), 1..6),
        typo in "[a-zΑ-Ω字]{1,10}",
    ) {
        use lq::{
            RichMode, find_page, reach_of, render_page_rich, render_page_text, render_page_tty,
        };

        let work = WorkDir::new();
        let call = |args: &[&str]| run_cli_no_home(args, work.path());
        let mut current = &page;
        for (index, inline, mode) in steps {
            let reach = reach_of(current.id);
            let flag = ["never", "always", "auto"][mode];
            let out = if inline {
                call(&["help", reach, &format!("--rich={flag}")])
            } else {
                call(&["--rich", flag, "help", reach])
            };
            prop_assert_eq!(out.code, 0);
            prop_assert!(out.stderr.is_empty());
            let text = render_page_text(current);
            let rich = render_page_rich(current);
            prop_assert_eq!(
                render_page_tty(current, RichMode::Auto, true),
                rich.as_str()
            );
            prop_assert_eq!(
                render_page_tty(current, RichMode::Auto, false),
                text.as_str()
            );
            let expected = if mode == 1 { rich } else { text };
            prop_assert_eq!(out.stdout, expected + "\n");

            let links = current.further_reading;
            if links.is_empty() {
                current = &lq::HELP_PAGES[index % lq::HELP_PAGES.len()];
            } else {
                let target = links[index % links.len()].page;
                current = find_page(target).unwrap();
                prop_assert_eq!(lq::find_by_reach(reach_of(target)).unwrap().id, target);
            }
        }
        let missing = format!("{}-{typo}-?", reach_of(current.id));
        let bad = call(&["help", &missing]);
        prop_assert_eq!(err_code(&bad), "UNKNOWN_HELP_PAGE");
        prop_assert!(err_message(&bad).contains(&missing));
        let invalid = call(&["help", "--rich", &missing]);
        prop_assert_eq!(err_code(&invalid), "INVALID_FLAG");
        prop_assert!(err_message(&invalid).contains("--rich"));
        prop_assert!(!work.path().join(".lq").exists());
    }

    #[test]
    fn documents_keep_their_literal_path_and_unrelated_files_are_never_edited(
        suffix in
            prop::sample::select(vec!["LYX", "LyX", "lyX", "lyx", "lYx", "LYx", "lYX", "Lyx"]),
        other in prop::sample::select(vec!["txt", "lyx.bak", "lyx~", "bib", "pdf", "lyx.gz"]),
        name in "A[αé 字.]{1,7}",
        retired in prop::sample::select(vec!["new", "grep", "accept", "changes"]),
        dest in prop::sample::select(vec!["", "  ", "missing file", "unknown.lyx"]),
    ) {
        let env = MutationSession::new();
        let file = env.write_lyx(
            &format!("{name}.{suffix}"),
            "\\begin_layout Standard\nKeep\n\\end_layout\n",
            "\\textclass article\n",
        );
        let path = path_arg(&file);
        let original = fs::read(&file).unwrap();
        let rejected = file.with_extension(other);
        fs::write(&rejected, &original).unwrap();
        let error = env.run(&["delete", path_arg(&rejected), "layout"]);
        prop_assert_eq!(&error["code"], "INVALID_EXTENSION");
        prop_assert_eq!(&fs::read(&rejected).unwrap(), &original);

        let result = env.run(&[retired, dest, "--template", "missing.lyx"]);
        prop_assert_eq!(&result["code"], "UNKNOWN_COMMAND");
        prop_assert!(result.get("availableTemplates").is_none());
        prop_assert_eq!(fs::read_dir(env.work.path()).unwrap().count(), 2);
        let preview = env.run(&["preview", path]);
        let digest = lq::hash_text(std::str::from_utf8(&original).unwrap());
        prop_assert_eq!(
            preview["source"]["diskHash"].as_str(),
            Some(digest.as_str()),
            "{}",
            preview
        );
        let edit = env.run(&["set", path, "layout", "After"]);
        prop_assert_eq!(&edit["modified_nodes"], 1);
        prop_assert!(fs::read_to_string(&file).unwrap().contains("After"));
        env.run(&["undo", path]);
        prop_assert_eq!(&fs::read(file).unwrap(), &original);
        prop_assert_eq!(fs::read(rejected).unwrap(), original);
    }
}
