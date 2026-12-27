use super::*;
use crate::common::{json_warnings, path_arg};
#[path = "counters.rs"]
mod counters;
#[path = "equations.rs"]
mod equations;
#[path = "outline.rs"]
mod outline_lists;
#[path = "picks.rs"]
mod picks;
use lq::{ProseProjection, extract_sentence_excerpt, parse, query};
use proptest::prelude::*;

proptest! {
    #![proptest_config(crate::common::property_cases(256))]

    // A deliberately simple model clips the enclosing sentence to the
    // requested budget. All offsets count Unicode scalars, including emoji.
    #[test]
    fn excerpt_boundaries_preserve_the_exact_selected_slice(
        raw in prop_oneof![
            6 => "[ab é中🙂。!?.！？\t\n]{0,240}",
            2 => ("[ 🙂中.?!]{0,20}", 100..2000usize, "[é?。 \t\n]{0,40}")
                .prop_map(|(a, gap, b)| format!("{a}{}{b}", " ".repeat(gap))),
            1 => ("[é中🙂a ]{1,15}", 1..500usize).prop_map(|(s, n)| s.repeat(n)),
        ],
        start in any::<usize>(),
        len in 0..26usize,
        budget in prop_oneof![8 => 0..100usize, 1 => Just(usize::MAX)],
    ) {
        let mut prose = ProseProjection::default();
        prose.text = raw;
        let chars: Vec<_> = prose.text.chars().collect();
        let start = start % (chars.len() + 1);
        let end = start + len;
        let actual = extract_sentence_excerpt(&prose, start..end, budget);
        if end > chars.len() || len > budget {
            prop_assert!(actual.is_none());
            return Ok(());
        }
        let result = actual.unwrap();
        let stop = |i: usize| {
            ".!?\n。！？".contains(chars[i]) && chars.get(i + 1).is_none_or(|ch| ch.is_whitespace())
        };
        let mut left = start;
        while left > 0 && !stop(left - 1) {
            left -= 1;
        }
        let mut right = end;
        if len == 0 || !stop(end - 1) {
            while right < chars.len() {
                right += 1;
                if stop(right - 1) {
                    break;
                }
            }
        }
        while left < start && chars[left].is_whitespace() {
            left += 1;
        }
        while right > end && chars[right - 1].is_whitespace() {
            right -= 1;
        }
        if right - left > budget {
            let before = (start - left).min((budget - len) / 2);
            left = (start - before).min(right - budget);
            right = left + budget;
        }
        prop_assert_eq!(result.start, start - left);
        prop_assert_eq!(result.end, end - left);
        prop_assert_eq!(result.text, chars[left..right].iter().collect::<String>());
    }
}

proptest! {
    #![proptest_config(crate::common::property_cases(12))]

    #[test]
    fn repeated_references_have_distinct_scalar_offsets_and_stable_global_positions(
        keys in prop::collection::vec(0..5usize, 2..26),
        pick in any::<usize>(),
        prefix in "[字é🙂a ]{1,50}",
        punctuation in prop::sample::select(vec![".", "!", "。", "？", ""]),
    ) {
        let session = MutationSession::new();
        let mut body = String::from("Prior sentence. ");
        body.push('\n');
        for (i, key) in keys.iter().enumerate() {
            body.push_str(&format!(
                "Index{i} {prefix}\n{}{punctuation} \n",
                reference(&format!("sec:{key}"))
            ));
        }
        let file = session.write_lyx(
            "refs.lyx",
            &layout("Standard", &body),
            "\\textclass article\n",
        );
        let report = outline(&session, &file, &["brokenrefs"]);
        let refs = report["items"].as_array().unwrap();
        prop_assert_eq!(refs.len(), keys.len());
        let doc = parse(&fs::read_to_string(&file).unwrap(), false).unwrap();
        let insets = query(&doc, "inset[CommandInset ref]").unwrap();
        for (i, row) in refs.iter().enumerate() {
            prop_assert_eq!(&row["nth"], i + 1);
            prop_assert_eq!(&row["status"], "missing");
            let excerpt = row["excerpt"].as_str().unwrap();
            prop_assert!(excerpt.chars().count() <= 200);
            let start = row["start"].as_u64().unwrap() as usize;
            let end = row["end"].as_u64().unwrap() as usize;
            prop_assert_eq!(
                excerpt
                    .chars()
                    .skip(start)
                    .take(end - start)
                    .collect::<String>(),
                format!("inset[CommandInset ref] (sec:{})", keys[i])
            );
            prop_assert!(
                excerpt
                    .chars()
                    .take(start)
                    .collect::<String>()
                    .contains(&format!("Index{i} ")),
                "{}",
                row
            );
            prop_assert_eq!(
                query(&doc, row["at"].as_str().unwrap()).unwrap(),
                vec![insets[i]]
            );
        }
        let slot = pick % refs.len();
        let selected = outline(
            &session,
            &file,
            &["brokenrefs", "--nth", &(slot + 1).to_string()],
        );
        prop_assert_eq!(&selected["items"], &json!([refs[slot]]));
    }

    #[test]
    fn first_active_definition_wins_and_usage_counts_ignore_deleted_and_hidden_insets(
        copies in 1..7usize,
        uses in 1..8usize,
        key in "sec:[a-z]{1,10}",
        hidden in 1..6usize,
    ) {
        let session = MutationSession::new();
        let note = inset(
            "Branch draft",
            &format!(
                "inverted 0\nstatus open\n{}",
                layout("Plain Layout", &(label(&key) + &reference(&key)))
            ),
        );
        let mut body = layout("Standard", &note.repeat(hidden));
        body.push_str(&layout(
            "Standard",
            &format!(
                "\\change_deleted 1 12\n{}{}\\change_unchanged\n",
                label(&key),
                reference(&key)
            ),
        ));
        for i in 0..copies {
            body.push_str(&layout("Section", &format!("Heading {i}\n{}", label(&key))));
        }
        body.push_str(&layout("Standard", &reference(&key).repeat(uses)));
        let file = session.write_lyx(
            "duplicate.lyx",
            &body,
            "\\textclass article\n\\branch draft\n\\selected 0\n\\end_branch\n",
        );
        let report = outline(&session, &file, &["label"]);
        let winner = report["labels"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["active"] == true)
            .unwrap();
        prop_assert_eq!(&winner["caption"], "Heading 0");
        prop_assert_eq!(&winner["use_count"], uses);
        let duplicates = report["duplicates"].as_array().unwrap();
        prop_assert_eq!(duplicates.len(), usize::from(copies > 1));
        if copies > 1 {
            prop_assert_eq!(
                duplicates[0]["definitions"].as_array().unwrap().len(),
                copies
            );
        }
        let scoped = outline(
            &session,
            &file,
            &["label", "--scope", "layout[Standard]:last"],
        );
        let refs = scoped["references"].as_array().unwrap();
        prop_assert_eq!(refs.len(), uses);
        for row in refs {
            prop_assert_eq!(&row["target"]["caption"], "Heading 0");
            prop_assert_eq!(&row["target"]["use_count"], uses);
        }
        let private = outline(
            &session,
            &file,
            &["label", "--scope", "inset[Branch draft]"],
        );
        prop_assert_eq!(private["labels"].as_array().unwrap().len(), hidden);
        prop_assert!(
            private["references"]
                .as_array()
                .unwrap()
                .iter()
                .all(|r| r["active"] == false)
        );
    }

    #[test]
    fn partial_includes_downgrade_missing_targets_and_preserve_saved_numbers(
        suffix in "[a-zé]{1,7}",
        kind in prop::sample::select(vec!["input", "include"]),
        gap in 0..3usize,
        count in 1..5usize,
    ) {
        let session = MutationSession::new();
        let path = format!("child %26 {suffix}.lyx");
        let child = session.write_lyx(
            &path,
            &layout(
                "Section",
                &("Child target\n".to_owned() + &label("sec:child")),
            ),
            "\\textclass article\n",
        );
        let mut body = layout("Section", "Parent\n").repeat(count);
        body.push_str(&layout(
            "Standard",
            &inset(
                "CommandInset include",
                &format!("LatexCommand {kind}\nfilename \"{path}\"\n"),
            ),
        ));
        body.push_str(&layout(
            "Standard",
            &(reference("sec:child") + &reference("sec:typo")),
        ));
        let file = session.write_lyx("parent.lyx", &body, "\\textclass article\n");
        let report = outline(&session, &file, &["label"]);
        let item = &report["references"][0];
        prop_assert_eq!(&item["target"]["file"], &path, "{}", report);
        prop_assert_eq!(&item["target"]["number"], &(count + 1).to_string());
        prop_assert_eq!(&item["nth"], 1);
        prop_assert!(item["target"].get("nth").is_none());
        prop_assert_eq!(&report["missing"][0]["key"], "sec:typo");
        let reason = match gap {
            0 => {
                fs::remove_file(&child).unwrap();
                "missing"
            }
            1 => {
                fs::write(&child, [0xff]).unwrap();
                "unreadable"
            }
            _ => {
                fs::write(&child, "# Interrupted save\n").unwrap();
                "parse_error"
            }
        };
        let audit = outline(
            &session,
            &file,
            &["brokenrefs", "--scope", item["host_at"].as_str().unwrap()],
        );
        prop_assert_eq!(&audit["coverage"]["unscanned"][0]["reason"], reason);
        let rows = audit["items"].as_array().unwrap();
        prop_assert_eq!(rows.len(), 2);
        prop_assert!(rows.iter().all(|row| row["status"] == "unverified"));
    }

    #[test]
    fn literal_ert_evidence_cannot_confirm_a_target_or_override_a_native_label(
        key in "safe:[a-z]{2,9}",
        native in any::<bool>(),
        repeated in 1..4usize,
    ) {
        let env = MutationSession::new();
        let ert = inset(
            "ERT",
            &format!(
                "status collapsed\n\\begin_layout Plain Layout\n\\backslash\nlabel{{{key}}}\n\\backslash\nlabel{{#1}}\n\\end_layout\n\
             \\begin_layout Plain Layout\n% \\backslash\nlabel{{commented}}\n\\end_layout\n"
            ),
        );
        let mut body = layout("Standard", &ert.repeat(repeated));
        if native {
            body.push_str(&layout("Section", &("Known\n".to_owned() + &label(&key))));
        }
        body.push_str(&layout("Standard", &reference(&key)));
        let file = env.write_lyx("evidence.lyx", &body, "\\textclass article\n");
        let report = outline(&env, &file, &["label"]);
        prop_assert_eq!(
            report["labels"].as_array().unwrap().len(),
            repeated + usize::from(native)
        );
        prop_assert_eq!(&report["missing"], &json!([]));
        prop_assert_eq!(
            report["unverified"].as_array().unwrap().len(),
            usize::from(!native)
        );
        if !native {
            prop_assert_eq!(
                report["unverified"][0]["ert_definitions"]
                    .as_array()
                    .unwrap()
                    .len(),
                repeated
            );
        }
    }

    #[test]
    fn each_caption_advances_its_own_counter_and_names_the_right_target(
        counts in prop::collection::vec((any::<bool>(), 1..4usize), 1..7),
    ) {
        let env = MutationSession::new();
        let mut counters = [0, 0];
        let mut body = String::new();
        let mut labels = Vec::new();
        let mut first_numbers = [Vec::new(), Vec::new()];
        for (table, n) in counts {
            let index = usize::from(table);
            let kind = if table { "table" } else { "figure" };
            let mut content = String::new();
            first_numbers[index].push((counters[index] + 1).to_string());
            for _ in 0..n {
                counters[index] += 1;
                let key = format!("{kind}:{}", counters[index]);
                let text = format!("Caption {}", labels.len());
                content.push_str(&caption(&format!("{text}\n{}", label(&key))));
                labels.push((key, counters[index].to_string(), text));
            }
            body.push_str(&layout("Standard", &float(kind, &content)));
        }
        let file = env.write_lyx("floats.lyx", &body, "\\textclass article\n");
        let audit = outline(&env, &file, &["label"]);
        let found = audit["labels"].as_array().unwrap();
        prop_assert_eq!(found.len(), labels.len());
        for (row, (key, number, text)) in found.iter().zip(labels) {
            prop_assert_eq!(&row["key"], &key);
            prop_assert_eq!(&row["number"], &number);
            prop_assert_eq!(&row["caption"], &text);
        }
        for (kind, expected) in ["figure", "table"].into_iter().zip(first_numbers) {
            if expected.is_empty() {
                continue;
            }
            let report = outline(&env, &file, &[kind]);
            let actual = report["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| row["number"].as_str().unwrap())
                .collect::<Vec<_>>();
            prop_assert_eq!(actual, expected);
        }
    }

    // LyX exports a separate externaldocument for the named file. A
    // matching local key cannot establish that the other document defines it.
    #[test]
    fn foreign_targets_do_not_claim_a_matching_local_label_or_hide_typos(
        key in "fig:[a-zé]{1,9}",
        companion in "[A-Z字]{1,6}",
        uses in 0..5usize,
        file_exists in any::<bool>(),
        reverse in any::<bool>(),
        cmd in prop::sample::select(vec!["pageref", "ref", "nameref", "cpageref"]),
    ) {
        let session = MutationSession::new();
        let path = format!("other @{companion}.lyx");
        if file_exists {
            session.write_lyx(
                &path,
                &layout("Section", &format!("Away\n{}", label(&key))),
                "\\textclass article\n",
            );
        }
        let mut keys = [key.as_str(), "sec:foreign", "sec:typo", "sec:known"];
        if reverse {
            keys.reverse();
        }
        let references = inset(
            "CommandInset ref",
            &format!(
                "LatexCommand {cmd}\nreference \"{}\"\nfilenames \"sec:foreign@{path},{key}@{path}\"\n",
                keys.join(",")
            ),
        );
        let body = layout(
            "Section",
            &format!("Home\n{}{}", label(&key), label("sec:known")),
        ) + &layout(
            "Standard",
            &format!("{references}{}", reference(&key).repeat(uses)),
        );
        let file = session.write_lyx("home.lyx", &body, "\\textclass article\n");
        let broken = outline(&session, &file, &["brokenrefs"]);
        let rows = broken["items"].as_array().unwrap();
        prop_assert_eq!(rows.len(), 3, "{}", broken);
        for (row, k) in rows
            .iter()
            .zip(keys.into_iter().filter(|k| *k != "sec:known"))
        {
            prop_assert_eq!(&row["key"], k);
            if k == "sec:typo" {
                prop_assert_eq!(&row["status"], "missing");
                prop_assert!(row.get("external_file").is_none());
            } else {
                prop_assert_eq!(&row["status"], "unverified");
                prop_assert_eq!(row["external_file"].as_str(), Some(path.as_str()));
                prop_assert!(row.get("target").is_none());
            }
        }
        let report = outline(&session, &file, &["label"]);
        prop_assert_eq!(&report["labels"][0]["use_count"], uses);
        prop_assert_eq!(&report["labels"][1]["use_count"], 1);
        prop_assert_eq!(report["unverified"].as_array().unwrap().len(), 2);
        prop_assert_eq!(&report["missing"][0]["key"], "sec:typo");
        prop_assert_eq!(
            report["unused"].as_array().unwrap().len(),
            usize::from(uses == 0)
        );
        prop_assert_eq!(&report["coverage"]["scanned_files"], &json!(["home.lyx"]));
    }

    #[test]
    fn ert_commands_after_unicode_and_comments_keep_their_backslash_line_and_rank(
        rows in prop::collection::vec(("[a-z🙂é字]{0,40}", 0..5u8), 1..18),
        crlf in any::<bool>(),
    ) {
        let env = MutationSession::with_config(json!({"sourceLines":true}));
        let mut raw = String::from("status collapsed\n");
        let mut expected = Vec::new();
        let mut nth = 0;
        for (i, (prefix, kind)) in rows.iter().enumerate() {
            let key = format!("k:{i}");
            let command = match kind {
                0 => format!("ref{{{key}}}"),
                1 => format!("cref{{{key},#1,{key}b}}"),
                2 => format!(
                    "eqref% {{ignored}}\n\\end_layout\n\\begin_layout Plain Layout\n{{{key}}}"
                ),
                3 => format!("label{{{key}}}"),
                _ => format!("ref{{{key}}}"),
            };
            raw.push_str(&format!("\\begin_layout Plain Layout\n{prefix}\n"));
            if *kind == 4 {
                raw.push_str("%\n");
            }
            let offset = raw.lines().count();
            raw.push_str(&format!("\\backslash\n{command}\n\\end_layout\n"));
            if *kind != 4 {
                nth += 1;
                expected.push((*kind == 3, key.clone(), nth, offset));
                if *kind == 1 {
                    nth += 1;
                    expected.push((false, format!("{key}b"), nth, offset));
                }
            }
        }
        let body = layout("Standard", &inset("ERT", &raw));
        let file = env.write_lyx("tex.lyx", &body, "\\textclass article\n");
        let source = std::fs::read_to_string(&file).unwrap();
        let base = source
            .lines()
            .position(|line| line == "status collapsed")
            .unwrap()
            + 1;
        if crlf {
            std::fs::write(&file, source.replace('\n', "\r\n")).unwrap();
        }
        let report = outline(&env, &file, &["label"]);
        let mut definitions = report["labels"].as_array().unwrap().iter();
        let mut unverified = report["unverified"].as_array().unwrap().iter();
        for (definition, key, nth, offset) in expected {
            let row = if definition {
                definitions.next()
            } else {
                unverified.next()
            }
            .unwrap();
            prop_assert_eq!(&row["source"], "ert");
            prop_assert_eq!(&row["key"], &key);
            prop_assert_eq!(&row["nth"], nth);
            prop_assert_eq!(&row["line"], base + offset);
        }
        prop_assert!(definitions.next().is_none());
        prop_assert!(unverified.next().is_none());
    }

    #[test]
    fn the_include_chain_shares_the_render_and_audit_nesting_limit(
        outer in 55..78usize,
        inner in 52..85usize,
        input in prop::sample::select(vec!["input", "include"]),
    ) {
        let env = MutationSession::new();
        let wrap = |layers: usize, text: String| {
            layout(
                "Standard",
                &format!(
                    "{}{}{}",
                    "\\begin_inset Box Frameless\nstatus open\n\n\\begin_layout Plain Layout\n"
                        .repeat(layers),
                    text,
                    "\\end_layout\n\n\\end_inset\n".repeat(layers),
                ),
            )
        };
        let include = |name: &str| {
            inset(
                "CommandInset include",
                &format!("LatexCommand {input}\nfilename \"{name}\"\n"),
            )
        };
        let header = "\\textclass article\n";
        env.write_lyx(
            "nested.lyx",
            &wrap(inner, "deep target\n".to_owned() + &label("deep")),
            header,
        );
        env.write_lyx("sibling.lyx", &layout("Standard", "after target\n"), header);
        let body = wrap(outer, include("nested.lyx"))
            + &layout("Standard", &(include("sibling.lyx") + &reference("deep")));
        let file = env.write_lyx("parent.lyx", &body, header);
        let fits = (4 + 2 * outer) + (4 + 2 * inner) <= 256;
        let report = outline(&env, &file, &["label"]);
        let gaps = report["coverage"]["unscanned"].as_array().unwrap();
        prop_assert_eq!(gaps.len(), usize::from(!fits), "{}", report["coverage"]);
        if !fits {
            prop_assert_eq!(&gaps[0]["reason"], "nesting_limit");
            prop_assert_eq!(&gaps[0]["file"], "nested.lyx");
        }
        let preview = env.run(&["preview", path_arg(&file)]);
        let html = preview["html"].as_str().unwrap();
        prop_assert_eq!(html.contains("deep target"), fits);
        prop_assert!(html.contains("after target"));
        prop_assert_eq!(
            json_warnings(&preview)
                .iter()
                .any(|w| w.contains("nested.lyx") && w.contains("nesting")),
            !fits
        );
    }

    #[test]
    fn interleaved_label_groups_keep_their_saved_reference_order_even_when_only_one_is_selected(
        known in 2..10usize,
        sequence in prop::collection::vec(0..14usize, 5..72),
        stride in 1..10usize,
        rank in any::<usize>(),
        label_pick in any::<bool>(),
        title in prop::sample::select(vec![
            "RÉSUMÉ 字",
            "Chapter & Part",
            "A tab\tinside",
            "Straße",
        ]),
    ) {
        let session = MutationSession::new();
        let name = |n: usize| format!("id{n}X");
        let mut body = layout("Section", &format!("{title}\n"));
        let mut groups = vec![Vec::new(); known];
        let mut missing = Vec::new();
        let mut refs = Vec::new();
        for i in 0..known {
            body.push_str(&layout("Standard", &label(&name(i))));
        }
        for (p, block) in sequence.chunks(stride).enumerate() {
            let mut paragraph = format!("Paragraph {p}🙂\n");
            for (offset, &n) in block.iter().enumerate() {
                let nth = known + p * stride + offset + 1;
                if n < known {
                    groups[n].push(nth);
                    refs.push(nth);
                } else {
                    missing.push(nth);
                }
                paragraph.push_str(&reference(&name(n)));
            }
            body.push_str(&layout("Standard", &paragraph));
        }
        let file = session.write_lyx("groups.lyx", &body, "\\textclass article\n");
        let report = outline(&session, &file, &["label"]);
        let ordinals = |rows: &Value| {
            rows.as_array()
                .unwrap()
                .iter()
                .map(|v| v["nth"].as_u64().unwrap() as usize)
                .collect::<Vec<_>>()
        };
        prop_assert_eq!(ordinals(&report["missing"]), missing);
        prop_assert_eq!(report["references"].as_array().unwrap().len(), 0);
        for (i, expected) in groups.iter().enumerate() {
            let row = &report["labels"][i];
            prop_assert_eq!(&row["key"], &name(i));
            prop_assert_eq!(&row["use_count"], expected.len());
            prop_assert_eq!(&ordinals(&row["references"]), expected);
            for reference in row["references"].as_array().unwrap() {
                prop_assert!(reference.get("key").is_none());
                let n = reference["nth"].as_u64().unwrap() as usize - known - 1;
                let text = reference["excerpt"].as_str().unwrap();
                let start = reference["start"].as_u64().unwrap() as usize;
                let end = reference["end"].as_u64().unwrap() as usize;
                prop_assert_eq!(
                    text.chars()
                        .skip(start)
                        .take(end - start)
                        .collect::<String>(),
                    format!("inset[CommandInset ref] ({})", name(sequence[n]))
                );
            }
        }
        // With the definitions outside the scope, each surviving reference
        // owns the same target title that the grouped report printed once.
        let caption = report["labels"][0]["caption"].as_str().unwrap();
        let by_title = outline(
            &session,
            &file,
            &[
                "label",
                "--scope",
                "inset[CommandInset ref]",
                "--filter",
                &caption.to_lowercase(),
            ],
        );
        prop_assert_eq!(ordinals(&by_title["references"]), refs);
        prop_assert_eq!(&by_title["unused"], &report["unused"]);
        let pos = if label_pick {
            rank % known + 1
        } else {
            known + rank % sequence.len() + 1
        };
        let picked = outline(&session, &file, &["label", "--nth", &pos.to_string()]);
        if label_pick {
            prop_assert_eq!(&picked["labels"], &json!([report["labels"][pos - 1]]));
        } else {
            let key = sequence[pos - known - 1];
            let field = if key < known { "references" } else { "missing" };
            prop_assert_eq!(ordinals(&picked[field]), vec![pos]);
            prop_assert_eq!(&picked[field][0]["key"], &name(key));
            if key < known {
                prop_assert_eq!(&picked[field][0]["target"]["caption"], caption);
                prop_assert_eq!(&picked[field][0]["target"]["use_count"], groups[key].len());
            }
        }
    }

    #[test]
    fn excerpts_on_either_side_of_an_inset_match_the_projected_sentence(
        left in prop::sample::select(vec!["End. ", "字？", "…", "α", "1.2", ""]),
        right in prop::sample::select(vec!["。 ", "x", "🙂", " !", "", "A. Next"]),
        repeat in 0..400usize,
        gap in 0..900usize,
        n in 1..7usize,
        key_len in 1..225usize,
    ) {
        let session = MutationSession::new();
        let mut body = String::new();
        let mut prose = ProseProjection::default();
        let mut expected = Vec::new();
        let space = " ".repeat(gap);
        for i in 0..n {
            let key = format!("k{i}{}", "é".repeat(key_len));
            let marker = format!("inset[CommandInset ref] ({key})");
            let before = format!("{}{}{}", "前🙂".repeat(repeat), left, space);
            let after = format!("{space}{right}{}", "α".repeat(repeat));
            body.push_str(&format!(
                "{before}\n\\emph on\n{}\\emph default\n{after}\n",
                reference(&key)
            ));
            prose.text.push_str(&before);
            prose.text.push(' ');
            let start = prose.text.chars().count();
            prose.text.push_str(&marker);
            expected.push(start..start + marker.chars().count());
            prose.text.push(' ');
            prose.text.push_str(&after);
        }
        let file = session.write_lyx(
            "nearby.lyx",
            &layout("Standard", &body),
            "\\textclass article\n",
        );
        let report = outline(&session, &file, &["brokenrefs"]);
        let rows = report["items"].as_array().unwrap();
        prop_assert_eq!(rows.len(), expected.len());
        for (row, span) in rows.iter().zip(expected) {
            if let Some(clip) = extract_sentence_excerpt(&prose, span, 200) {
                prop_assert_eq!(row["excerpt"].as_str(), Some(clip.text.as_str()));
                prop_assert_eq!(&row["start"], clip.start);
                prop_assert_eq!(&row["end"], clip.end);
            } else {
                prop_assert!(row.get("excerpt").is_none());
            }
        }
    }

    #[test]
    fn label_filters_join_each_shared_number_and_caption_to_only_its_own_key(
        name in prop::sample::select(vec![
            "An ending Σ",
            "A place é字",
            "Second\t Part",
            "INCİR",
            "  Two   spaces  ",
        ]),
        title in prop::sample::select(vec!["Name Σ", "ΛΟΓΟΣ", "A heading", "Symbols 🙂ß", ""]),
        suffix in prop::sample::select(vec!["Σ", "İ", "é", "🙂Φ", "K"]),
        per_title in 1..7usize,
        sample in any::<usize>(),
        how in 0..8usize,
        number in any::<bool>(),
    ) {
        let session = MutationSession::new();
        let mut body = layout("Standard", &label("loose"));
        for (i, heading) in [name, title, name].iter().enumerate() {
            body.push_str(&layout("Section", &format!("{heading}\n")));
            for j in 0..per_title {
                body.push_str(&layout("Standard", &label(&format!("K{i}{suffix}{j}"))));
            }
        }
        let file = session.write_lyx("shared.lyx", &body, "\\textclass article\n");
        let all = outline(&session, &file, &["label"]);
        let rows = all["labels"].as_array().unwrap();
        let chosen = &rows[1 + sample % (per_title * 3)];
        let field = |row: &Value, key: &str| row[key].as_str().unwrap_or("").to_owned();
        let displayed = field(chosen, "number");
        let caption = field(chosen, "caption");
        let key = field(chosen, "key");
        let last = caption.chars().next_back().unwrap_or(' ');
        let pattern = match how {
            0 => format!("{last} K"),
            1 => format!("{displayed} {caption}"),
            2 => key.clone(),
            3 => format!("{caption} {key}"),
            4 => String::from(" "),
            5 => format!("{last} {key}").to_lowercase(),
            6 => String::from("Ξ Λ"),
            _ => format!("{displayed} {caption} {key}").to_uppercase(),
        };
        let mut args = vec!["label", "--filter", &pattern];
        let numbered = number && !displayed.is_empty();
        if numbered {
            args.extend(["--number", &displayed]);
        }
        let matches = outline(&session, &file, &args);
        let expected = rows
            .iter()
            .filter(|row| {
                let number = field(row, "number");
                let value = [number.as_str(), &field(row, "caption"), &field(row, "key")]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ");
                (!numbered || number == displayed)
                    && value.to_lowercase().contains(&pattern.to_lowercase())
            })
            .cloned()
            .collect::<Vec<_>>();
        prop_assert_eq!(matches["labels"].as_array(), Some(&expected));
        prop_assert_eq!(&matches["unused"], &all["unused"]);
    }
}
