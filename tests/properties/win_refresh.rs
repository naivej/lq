use super::*;
use proptest::prelude::*;

proptest! {
    #![proptest_config(crate::common::property_cases(12))]

    #[test]
    fn only_confirmed_switches_allow_saving_and_post_errors_keep_the_written_edit(
        save_first in any::<bool>(),
        error_at in 0usize..5,
        disabled in any::<bool>(),
        crlf in any::<bool>(),
        noise_len in 0usize..1300,
        stem in "[a-zA-Z0-9]{1,12}",
    ) {
        let mode = if save_first { "save-reload" } else { "reload" };
        let env = MutationSession::with_config(serde_json::json!({"refresh": mode}));
        let name = format!("LyX 2.5 文档 {stem}.lyx");
        let doc = env.write_lyx(
            &name,
            "\\begin_layout Standard\nOriginal\n\\end_layout\n",
            "",
        );
        let before = fs::read(&doc).unwrap();
        let switch = format!("buffer-switch:{}", doc.display());
        let mut expected = Vec::new();
        if save_first {
            expected.extend([switch.as_str(), "buffer-write"]);
        }
        expected.extend([switch.as_str(), "buffer-reload"]);
        let fail = error_at < expected.len() && !(disabled && expected[error_at] == "buffer-write");
        let blocked = save_first && fail && error_at < 2;
        if fail {
            expected.truncate(error_at + 1);
        }

        let mut number = 0;
        let (result, commands) = refresh_mutation(&env, &doc, |client, function| {
            // Include a longer client ID, a different command, and a partial
            // final line. Pipeline reads can split the response at any byte.
            let noise = "x".repeat(noise_len);
            let foreign = format!("ERROR:{client}0:{function}:{noise}\nINFO:{client}:other:\n");
            let reply = if number == error_at {
                let reason = if disabled {
                    "Command disabled"
                } else {
                    "Document not loaded"
                };
                format!("ERROR:{client}:{function}:{reason}")
            } else {
                format!("INFO:{client}:{function}:")
            };
            number += 1;
            let end = if crlf { "\r\n" } else { "\n" };
            format!("{foreign}{reply}{end}ERROR:{client}:{function}:truncated")
        });
        prop_assert_eq!(commands, expected);
        if blocked {
            prop_assert_eq!(&result["code"], "REFRESH_PRE_ERROR");
            prop_assert_eq!(fs::read(&doc).unwrap(), before);
        } else {
            prop_assert_eq!(&result["modified_nodes"], 1);
            prop_assert!(fs::read_to_string(&doc).unwrap().contains("Changed"));
            let warnings = common::json_warnings(&result);
            prop_assert_eq!(warnings.len(), usize::from(fail));
            if fail {
                prop_assert!(warnings[0].contains("The file was written successfully."));
                prop_assert!(warnings[0].contains("LyX reported an error"));
                prop_assert!(warnings[0].contains(path_arg(&doc)));
            }
        }
    }
}
