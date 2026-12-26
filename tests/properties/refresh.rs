use super::*;
use proptest::prelude::*;

proptest! {
    #![proptest_config(crate::common::property_cases(256))]

    #[test]
    fn lyx_commands_preserve_the_entire_path_and_split_only_the_first_space(
        pid in any::<u32>(),
        nonce in any::<u64>(),
        name in "[^\\u{0000}\\r\\n]{0,50}",
        reload in any::<bool>(),
    ) {
        let client = format!("lq{pid}-{nonce}");
        let path = format!(r"C:\LyX 2.5\用户\{name}.lyx");
        let switch = format!("buffer-switch {path}");
        let line = build_pipe_command(&client, &switch);
        let expected = format!("LYXCMD:{client}:buffer-switch:{path}\n");
        prop_assert_eq!(line, expected);
        let function = if reload {
            "buffer-reload"
        } else {
            "buffer-write"
        };
        let expected = format!("LYXCMD:{client}:{function}\n");
        prop_assert_eq!(build_pipe_command(&client, function), expected);
        let mode = if reload {
            RefreshMode::Reload
        } else {
            RefreshMode::None
        };
        prop_assert_eq!(refresh_pre_step(&path, mode), RefreshPreStep::Ok);
    }

    #[test]
    fn last_exact_client_reply_wins_over_neighbors_and_protocol_noise(
        suffix in any::<u64>(),
        replies in prop::collection::vec((0u8..6, any::<bool>(), "[A-Z :0-9]{0,24}"), 0..35),
        trailing in any::<bool>(),
    ) {
        let client = format!("lq{suffix}");
        let mut expected = None;
        let mut rows = Vec::new();
        for (kind, error, body) in replies {
            let status = if error { "ERROR" } else { "INFO" };
            let row = match kind {
                0 => format!("{status}:{client}1:{body}"),
                1 => format!("NOTIFY:{client}:{body}"),
                2 => format!(" {status}:{client}:{body}"),
                3 => format!("{status}:other:{client}:{body}"),
                _ => {
                    let value = format!("{status}:{client}:buffer-reload:{body}");
                    expected = Some(value.clone());
                    value
                }
            };
            rows.push(row);
        }
        let mut stream = rows.join("\n");
        if trailing {
            stream.push('\n');
        }
        prop_assert_eq!(filter_responses(&stream, &client), expected);
    }
}
