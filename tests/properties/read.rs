use crate::common::{MutationSession, path_arg};
use proptest::prelude::*;
use serde_json::{Value, json};
use std::fs;

fn tally(nodes: &[Value]) -> Value {
    let mut result = json!({});
    for node in nodes {
        let label = match node["type"].as_str().unwrap() {
            "block" => format!(
                "{}[{}]",
                node["tag"].as_str().unwrap(),
                node["args"].as_str().unwrap_or("").trim()
            ),
            "property" => format!("property[{}]", node["key"].as_str().unwrap()),
            other => other.into(),
        };
        let count = result[&label].as_u64().unwrap_or(0);
        result[label] = json!(count + 1);
    }
    result
}

proptest! {
    #![proptest_config(crate::common::property_cases(22))]

    // A selector with :nth-match(n) asks for every position on the same arm.
    // It exercises the full selector engine, including inherited change state.
    #[test]
    fn structural_reads_match_all_positions_and_counts_in_file_order(
        choices in prop::collection::vec(
            prop::sample::select(vec![
                "layout",
                "layout[Plain]",
                "layout[Plain Layout]",
                "layout[Standard]",
                "inset",
                "inset[CommandInset]",
                "property",
                "property[series]",
                "change_inserted",
                "branch",
                "modules",
                "header",
                "body",
                "preamble",
                "missing",
                "series[bold]",
                "layout[Section]",
            ]),
            1..7,
        ),
        rows in prop::collection::vec((any::<bool>(), 0..3usize, "[abéλ🙂 ]{0,14}"), 1..7),
        lines in any::<bool>(),
        crlf in any::<bool>(),
    ) {
        let env = MutationSession::with_config(json!({"sourceLines":lines}));
        let mut src = String::from(
            "#LyX\n\\lyxformat 643\n\\begin_document\n\\begin_header\n\\modules\ntheorems\n\\end_modules\n\\branch private\n\\selected 0\n\\end_branch\n\\begin_preamble\n\\begin_layout Section\n\\series bold\n\\end_preamble\n\\end_header\n\\begin_body\n",
        );
        for (section, kind, text) in rows {
            let layout = if section { "Section" } else { "Standard" };
            src.push_str(&format!("\\begin_layout {layout}\n{text}\n\\series bold\n"));
            src.push_str(["", "\\change_inserted 4 95\n", "\\change_deleted 2 80\n"][kind]);
            src.push_str("\\begin_inset Note Note\nstatus collapsed\n\n\\begin_layout Plain Layout\nnested\n\\change_inserted 3 9\nlocal\n\\change_unchanged\nouter\n\\end_layout\n\\end_inset\n");
            src.push_str("\\begin_inset CommandInset label\nname \"here\"\n\\end_inset\n\\begin_inset Formula\n\\begin_layout Standard\n\\series light\n\\end_inset\n");
            src.push_str("\\change_unchanged\n\\series default\nend\n\\end_layout\n\n");
        }
        src.push_str("\\end_body\n\\end_document\n");
        let file = env.write_file(
            "rich.lyx",
            &if crlf { src.replace('\n', "\r\n") } else { src },
        );
        let selector = choices.join(", ");
        let full = choices
            .iter()
            .map(|s| format!("{s}:nth-match(n)"))
            .collect::<Vec<_>>()
            .join(", ");
        let out = env.run(&["read", path_arg(&file), &selector]);
        let expected = env.run(&["read", path_arg(&file), &full]);
        prop_assert_eq!(&out, &expected, "{}", selector);
        let data = out["data"].as_array().unwrap();
        prop_assert_eq!(out["count"].as_u64(), Some(data.len() as u64));
        if lines {
            let locations: Vec<_> = data
                .iter()
                .map(|node| node["line"].as_u64().unwrap())
                .collect();
            prop_assert!(locations.windows(2).all(|w| w[0] < w[1]));
        } else {
            prop_assert!(data.iter().all(|node| node.get("line").is_none()));
        }
        let count = env.run(&["read", path_arg(&file), &selector, "--count"]);
        prop_assert_eq!(&count["count"], &tally(data));
        prop_assert!(count.get("data").is_none());
    }

    #[test]
    fn malformed_tail_never_emits_a_prefix_or_hides_a_parse_error(
        n in 1..16usize,
        depth in 0..5usize,
        crlf in any::<bool>(),
        tail in prop::sample::select(vec![
            "\\end_inset",
            "\\begin_body",
            "\\end_document",
            "\\begin_inset Formula\n\\end_body",
        ]),
    ) {
        let env = MutationSession::new();
        let body = "\\begin_layout Standard\nvalid\n\\end_layout\n".repeat(n);
        let src = format!("#LyX\n\\begin_document\n\\begin_body\n{body}{tail}");
        let src = if crlf { src.replace('\n', "\r\n") } else { src };
        let file = env.write_file("invalid.lyx", &src);
        let path = path_arg(&file);
        let message = lq::parse(&src, false).unwrap_err().message;
        let limit = depth.to_string();
        for args in [
            vec!["dump", path, "--depth", &limit],
            vec!["dump", path],
            vec!["read", path, "layout"],
            vec!["read", path, "layout", "--count"],
            vec!["dump", path, "--depth", "bad"],
        ] {
            let result = env.run(&args);
            prop_assert_eq!(result["code"].as_str(), Some("PARSE_ERROR"), "{:?}", args);
            prop_assert_eq!(result["message"].as_str(), Some(message.as_str()));
            prop_assert!(result.get("data").is_none() && result.get("count").is_none());
        }
        prop_assert_eq!(fs::read_to_string(&file).unwrap(), src);
    }
}
