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
}
