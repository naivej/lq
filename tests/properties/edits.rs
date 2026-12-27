use crate::common::{MutationSession, json_warnings, path_arg};
use proptest::prelude::*;
use serde_json::json;
use std::fs;

// Interpret the saved flat marker stream independently of the parser's change
// walker. The inputs below use a single paragraph with no nested layouts.
#[derive(Default, Debug)]
struct Views {
    accepted: String,
    original: String,
    inserted: String,
    deleted: String,
    unchanged: String,
}

fn views(saved: &str) -> Views {
    let mut result = Views::default();
    let mut marker = "";
    let lines = saved
        .lines()
        .skip_while(|s| !s.starts_with("\\begin_layout "))
        .skip(1);
    for line in lines.take_while(|s| *s != "\\end_layout") {
        if line.starts_with("\\change_") {
            marker = line.split_whitespace().next().unwrap();
            continue;
        }
        if line.starts_with('\\') {
            continue;
        }
        if marker != "\\change_deleted" {
            result.accepted.push_str(line);
        }
        if marker != "\\change_inserted" {
            result.original.push_str(line);
        }
        match marker {
            "\\change_deleted" => &mut result.deleted,
            "\\change_inserted" => &mut result.inserted,
            _ => &mut result.unchanged,
        }
        .push_str(line);
    }
    result
}

const AUTHORS: &str = "\\author 1 \"Alice\"\n\\author 2 \"Bob\"\n";

proptest! {
    #![proptest_config(crate::common::property_cases(14))]

    #[test]
    fn find_tracks_only_the_changed_middle_with_a_reversible_saved_order(
        prefix in "[a-z🙂é]{0,8}",
        suffix in "[a-z字è]{0,8}",
        old in "[A-E漢]{1,5}",
        new in "[P-Zλ]{1,5}",
        repeat in 1..5usize,
        direct in any::<bool>(),
        track in any::<bool>(),
        shape in 0..3usize,
    ) {
        let env = MutationSession::with_config(
            json!({"authorName":"Alice","trackChanges":track,"sourceLines":true}),
        );
        let old = if shape == 1 && !prefix.is_empty() {
            ""
        } else {
            &old
        };
        let new = if shape == 2 && !suffix.is_empty() {
            ""
        } else {
            &new
        };
        let find = format!("{prefix}{old}{suffix}");
        let replacement = format!("{prefix}{new}{suffix}");
        let text = find.repeat(repeat);
        let body = format!("\\begin_layout Standard\n{text}\n\\end_layout\n");
        let file = env.write_lyx("trim.lyx", &body, AUTHORS);
        let original = fs::read(&file).unwrap();
        let path = path_arg(&file);
        let selector = if direct { "layout text" } else { "layout" };
        let edit = env.run(&["set", path, selector, &replacement, "--find", &find]);
        prop_assert_eq!(edit["modified_nodes"].as_u64(), Some(1), "{}", edit);
        let saved = fs::read_to_string(&file).unwrap();
        let actual = views(&saved);
        prop_assert_eq!(actual.accepted, replacement.repeat(repeat), "{}", saved);
        if track {
            prop_assert_eq!(actual.original, text);
            prop_assert_eq!(actual.unchanged, format!("{prefix}{suffix}").repeat(repeat));
            prop_assert_eq!(actual.deleted, old.repeat(repeat));
            prop_assert_eq!(actual.inserted, new.repeat(repeat));
            prop_assert!(saved.contains("\\tracking_changes true"));
            let changes = env.run(&["outline", path, "change"]);
            let markers: Vec<_> = saved
                .lines()
                .enumerate()
                .filter(|(_, line)| {
                    line.starts_with("\\change_inserted ") || line.starts_with("\\change_deleted ")
                })
                .collect();
            let items = changes["items"].as_array().unwrap();
            prop_assert_eq!(items.len(), markers.len());
            for (item, (line, marker)) in items.iter().zip(markers) {
                prop_assert_eq!(item["line"].as_u64(), Some(line as u64 + 1));
                prop_assert_eq!(item["author"].as_i64(), Some(1));
                prop_assert!(
                    marker.starts_with(&format!("\\change_{} 1 ", item["kind"].as_str().unwrap())),
                    "{}",
                    marker
                );
                prop_assert!(item.get("paragraph_break").is_none());
            }
            if !old.is_empty() && !new.is_empty() {
                prop_assert_eq!(items[0]["kind"].as_str(), Some("inserted"));
            }
        } else {
            prop_assert!(!saved.contains("\\change_"));
        }
        let undo = env.run(&["undo", path]);
        prop_assert_eq!(undo["method"].as_str(), Some("snapshot"));
        prop_assert_eq!(fs::read(&file).unwrap(), original);
    }

    // DL90/92/106. A leftmost hit outside the selected style or across an
    // inset may overlap a real match. The latter must still be considered.
    #[test]
    fn repeated_styled_matches_use_original_offsets_and_do_not_cross_insets(
        units in prop::collection::vec((any::<bool>(), 1..5usize, 1..6usize), 1..13),
        letter in prop::sample::select(vec!["a", "é", "字", "🙂"]),
        tracked in any::<bool>(),
        property in prop::sample::select(vec!["emph on", "series bold", "shape italic"]),
        add_only in any::<bool>(),
    ) {
        let mut source = "\\begin_layout Standard\n".to_owned();
        let env =
            MutationSession::with_config(json!({"authorName":"Alice","trackChanges":tracked}));
        let key = property.split_whitespace().next().unwrap();
        let mut expected = String::new();
        let mut original = String::new();
        let mut insets = 0;
        let mut hits = 0;
        let find = letter.repeat(2);
        let replacement = if add_only {
            format!("{find}X")
        } else {
            format!("{letter}X")
        };
        for (inset, leading, pairs) in units {
            let prefix = letter.repeat(leading);
            source.push_str(&format!("{prefix}\n\\{property}\n"));
            if inset {
                source.push_str(&format!(
                    "{letter}\n\\begin_inset Formula $x$\n\\end_inset\n"
                ));
                insets += 1;
            }
            for _ in 0..pairs {
                source.push_str(&format!("{letter}\n\\family roman\n{letter}\n"));
            }
            source.push_str(&format!("\\{key} default\n|\n"));
            let start = format!("{prefix}{}", if inset { letter } else { "" });
            expected.push_str(&format!("{start}{}|", replacement.repeat(pairs)));
            original.push_str(&format!("{start}{}|", find.repeat(pairs)));
            hits += pairs;
        }
        source.push_str("\\end_layout\n");
        let file = env.write_lyx("styled.lyx", &source, AUTHORS);
        let path = path_arg(&file);
        let before = fs::read(&file).unwrap();
        let selector = format!("layout:property({key})");
        let result = env.run(&["set", path, &selector, &replacement, "--find", &find]);
        prop_assert_eq!(result["modified_nodes"].as_u64(), Some(1), "{}", result);
        prop_assert!(
            json_warnings(&result)
                .join(" ")
                .contains(&format!("{hits} occurrence")),
            "{}",
            result
        );
        let saved = fs::read_to_string(&file).unwrap();
        let view = views(&saved);
        prop_assert_eq!(view.accepted, expected, "{}", saved);
        if tracked {
            prop_assert_eq!(view.original, original);
        }
        prop_assert_eq!(saved.matches("\\begin_inset Formula $x$").count(), insets);
        env.run(&["undo", path]);
        prop_assert_eq!(fs::read(&file).unwrap(), before);
    }

    #[test]
    fn setting_multiple_selected_runs_only_replaces_those_original_runs(
        runs in prop::collection::vec((any::<bool>(), 0..4usize), 1..18),
        reverse in any::<bool>(),
        current_only in any::<bool>(),
        find in any::<bool>(),
    ) {
        let env = MutationSession::tracked("Alice");
        let mut source = "\\begin_layout Standard\n".to_owned();
        let mut expected = String::new();
        let mut selected = 0;
        for (i, (style, kind)) in std::iter::once((true, 0)).chain(runs).enumerate() {
            let kind = if current_only { 0 } else { kind };
            let text = format!("old{i}");
            source.push_str(if style {
                "\\emph on\n"
            } else {
                "\\emph default\n"
            });
            source.push_str(
                [
                    "",
                    "\\change_inserted 1 120\n",
                    "\\change_inserted 2 122\n",
                    "\\change_deleted 2 121\n",
                ][kind],
            );
            source.push_str(&format!("{text}\n\\change_unchanged\n\\emph default\n|\n"));
            if style && (kind != 3 || !find) {
                selected += 1;
                expected.push_str(&if find {
                    format!("New{i}")
                } else {
                    "New".to_string()
                });
            } else if kind != 3 {
                expected.push_str(&text);
            }
            expected.push('|');
        }
        source.push_str("\\change_deleted 2 143\n\\end_layout\n");
        let file = env.write_lyx("runs.lyx", &source, AUTHORS);
        let path = path_arg(&file);
        let before = fs::read(&file).unwrap();
        let selector = if reverse {
            "layout text:property(emph):last, layout text:property(emph)"
        } else {
            "layout text:property(emph)"
        };
        let mut args = vec!["set", path, selector, "New"];
        if find {
            args.extend(["--find", "old"]);
        }
        let result = env.run(&args);
        prop_assert!(
            result["modified_nodes"].as_u64().is_some_and(|v| v > 0),
            "{}",
            result
        );
        if !find {
            prop_assert_eq!(result["modified_nodes"].as_u64(), Some(selected));
        }
        let saved = fs::read_to_string(&file).unwrap();
        prop_assert_eq!(views(&saved).accepted, expected, "{}", saved);
        prop_assert!(
            saved.contains("\\change_deleted 2 143\n\\end_layout"),
            "{}",
            saved
        );
        env.run(&["undo", path]);
        prop_assert_eq!(fs::read(&file).unwrap(), before);
    }

    // DL77, DL84–90, DL98, DL106. An accepted phrase can cross formatting
    // and already-rejected text. A following inset must stay outside the edit.
    #[test]
    fn replacing_a_styled_span_preserves_foreign_deletions_and_the_following_inset(
        left in "[a-jé]{1,9}",
        right in "[k-z字]{1,9}",
        deleted in "[A-Z🙂]{1,8}",
        ts in 1..i32::MAX,
        style in prop::sample::select(vec!["emph on", "series bold", "shape italic"]),
        inset in prop::sample::select(vec![
            "CommandInset ref",
            "CommandInset citation",
            "CommandInset label",
            "Quotes erd",
            "Note Note",
        ]),
    ) {
        let env = MutationSession::tracked("Alice");
        let marker = format!("\\change_deleted 2 {ts}\n{deleted}");
        let close = style.split_whitespace().next().unwrap();
        let trailing = format!("\\begin_inset {inset}\n\\end_inset");
        let body = format!(
            "\\begin_layout Standard\nhead:\n{left}\n\\{style}\n{marker}\n\\change_unchanged\n\\{close} default\n{right}\n{trailing}\n\\end_layout\n"
        );
        let file = env.write_lyx("span.lyx", &body, AUTHORS);
        let path = path_arg(&file);
        let original = fs::read(&file).unwrap();
        let edit = env.run(&[
            "set",
            path,
            "layout[Standard]",
            "NEW",
            "--find",
            &format!("{left}{right}"),
        ]);
        prop_assert_eq!(edit["modified_nodes"].as_u64(), Some(1), "{}", edit);
        let saved = fs::read_to_string(&file).unwrap();
        let actual = views(&saved);
        prop_assert_eq!(actual.accepted, "head:NEW", "{}", saved);
        prop_assert_eq!(actual.original, format!("head:{left}{deleted}{right}"));
        prop_assert!(saved.contains(&marker), "{}", saved);
        prop_assert!(saved.contains(&trailing));
        let last_change = saved
            .split_once(&trailing)
            .unwrap()
            .0
            .lines()
            .rev()
            .find(|s| s.starts_with("\\change_"));
        prop_assert_eq!(last_change, Some("\\change_unchanged"));
        env.run(&["undo", path]);
        prop_assert_eq!(fs::read(&file).unwrap(), original);
    }

    #[test]
    fn selected_text_is_a_hard_boundary_even_inside_one_coauthors_run(
        count in 2..9usize,
        position in any::<usize>(),
        ts in 1..i32::MAX,
        full in any::<bool>(),
    ) {
        let at = position % count;
        let env = MutationSession::tracked("Alice");
        let lines: Vec<_> = (0..count).map(|i| format!("word{i}")).collect();
        let opener = format!("\\change_inserted 2 {ts}");
        let body = format!(
            "\\begin_layout Standard\n{opener}\n{}\n\\change_unchanged\n\\end_layout\n",
            lines.join("\n")
        );
        let file = env.write_lyx("scope.lyx", &body, AUTHORS);
        let path = path_arg(&file);
        let before = fs::read(&file).unwrap();
        let selector = format!("layout text:change(inserted):nth-match({})", at + 1);
        let pair = format!("{}word", at.min(count - 2));
        let no_match = env.run(&["set", path, &selector, "joined", "--find", &pair]);
        prop_assert_eq!(no_match["code"].as_str(), Some("NO_MATCH"));
        prop_assert_eq!(fs::read(&file).unwrap(), before.clone());
        let mut args = vec!["set", path, &selector, "new"];
        if !full {
            args.extend(["--find", "word"]);
        }
        let edit = env.run(&args);
        prop_assert_eq!(edit["modified_nodes"].as_u64(), Some(1), "{}", edit);
        let saved = fs::read_to_string(&file).unwrap();
        let mut expected = lines.clone();
        expected[at] = if full {
            "new".into()
        } else {
            format!("new{at}")
        };
        prop_assert_eq!(views(&saved).accepted, expected.concat(), "{}", saved);
        let intact: Vec<_> = lines
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != at)
            .map(|(_, s)| s.as_str())
            .collect();
        let mut current = "";
        let mut foreign = String::new();
        for line in saved.lines() {
            if line.starts_with("\\change_") {
                current = line;
            }
            if current == opener && !line.starts_with('\\') {
                foreign.push_str(line);
            }
        }
        for word in intact {
            prop_assert!(foreign.contains(word), "missing {} in {}", word, saved);
        }
        if !full {
            prop_assert!(json_warnings(&edit).join(" ").contains("1 occurrence"));
        }
        env.run(&["undo", path]);
        prop_assert_eq!(fs::read(&file).unwrap(), before);
    }

    #[test]
    fn replacing_layout_prose_leaves_the_saved_paragraph_break_and_other_authors_intact(
        terminal in prop::sample::select(vec!["inserted", "deleted"]),
        text in "[a-zé]{1,10}",
        ts in 1..i32::MAX,
        with_text in any::<bool>(),
        find in any::<bool>(),
    ) {
        let env = MutationSession::tracked("Alice");
        let end = format!("\\change_{terminal} 2 {ts}");
        let tail = if with_text { "tail\n" } else { "" };
        let body = format!(
            "\\begin_layout Standard\n{text}\n{end}\n{tail}\\end_layout\n\\begin_layout Standard\nnext\n\\end_layout\n"
        );
        let file = env.write_lyx("break.lyx", &body, AUTHORS);
        let path = path_arg(&file);
        let before = fs::read(&file).unwrap();
        let mut args = vec!["set", path, "layout:first", "NEW"];
        if find {
            args.extend(["--find", &text]);
        }
        let edit = env.run(&args);
        prop_assert_eq!(edit["modified_nodes"].as_u64(), Some(1), "{}", edit);
        let saved = fs::read_to_string(&file).unwrap();
        let last = saved
            .split_once("\\end_layout")
            .unwrap()
            .0
            .lines()
            .rev()
            .find(|s| s.starts_with("\\change_"));
        prop_assert_eq!(last, Some(end.as_str()), "{}", saved);
        let changes = env.run(&["outline", path, "change"]);
        let breaks: Vec<_> = changes["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["paragraph_break"] == true)
            .collect();
        prop_assert_eq!(breaks.len(), 1, "{}", saved);
        prop_assert_eq!(breaks[0]["author"].as_i64(), Some(2));
        prop_assert_eq!(
            breaks[0]["ts"].as_str().unwrap().parse::<i32>().unwrap(),
            ts
        );
        env.run(&["undo", path]);
        prop_assert_eq!(fs::read(&file).unwrap(), before);
    }

    // DL123–127. Rejecting one's own pending insertion consumes it. Foreign
    // pending text is reviewable, and prior deletions retain their ownership.
    #[test]
    fn deleting_mixed_authorship_is_idempotent_without_replacing_the_undo_snapshot(
        runs in prop::collection::vec((0..4usize, any::<bool>()), 1..10),
        repeats in 1..4usize,
        styled in any::<bool>(),
    ) {
        let env = MutationSession::tracked("Alice");
        let mut body = String::from("\\begin_layout Standard\nkeep-for-review\n");
        let mut expected = String::from("keep-for-review");
        let mut foreign = String::new();
        for (i, (kind, closed)) in runs.into_iter().enumerate() {
            let marker = ["inserted 1", "inserted 2", "deleted 2", "deleted 1"][kind];
            let text = format!("run{i}.");
            body.push_str(&format!("\\change_{marker} {}\n", i + 10));
            if styled {
                body.push_str("\\emph on\n");
            }
            body.push_str(&format!("{text}\n"));
            if styled {
                body.push_str("\\emph default\n");
            }
            if closed {
                body.push_str("\\change_unchanged\n");
            }
            if kind != 0 {
                expected.push_str(&text);
            }
            if kind == 2 {
                foreign.push_str(&text);
            }
        }
        body.push_str("\\change_unchanged\n\\end_layout\n");
        let file = env.write_lyx("delete.lyx", &body, AUTHORS);
        let path = path_arg(&file);
        let before = fs::read(&file).unwrap();
        let args = ["delete", path, "layout"];
        let result = env.run(&args);
        prop_assert_eq!(
            result["tracked_deleted_nodes"].as_u64(),
            Some(1),
            "{}",
            result
        );
        let saved = fs::read_to_string(&file).unwrap();
        let actual = views(&saved);
        prop_assert_eq!(actual.accepted, "", "{}", saved);
        prop_assert_eq!(actual.deleted, expected, "{}", saved);
        let mut theirs = String::new();
        let mut owned = false;
        for line in saved.lines() {
            if line.starts_with("\\change_") {
                owned = line.starts_with("\\change_deleted 2 ");
            }
            if owned && !line.starts_with('\\') {
                theirs.push_str(line);
            }
        }
        prop_assert_eq!(theirs, foreign);
        for _ in 0..repeats {
            let result = env.run(&args);
            prop_assert_eq!(result["tracked_deleted_nodes"].as_u64(), Some(0));
            prop_assert_eq!(fs::read_to_string(&file).unwrap(), saved.clone());
        }
        let undo = env.run(&["undo", path]);
        prop_assert_eq!(undo["method"].as_str(), Some("snapshot"));
        prop_assert_eq!(fs::read(&file).unwrap(), before);
    }

    #[test]
    fn tracking_guards_leave_property_and_empty_deletions_untouched(
        key in prop::sample::select(vec!["series", "emph", "family", "shape"]),
        value in "[a-z]{2,12}",
        count in 1..5usize,
    ) {
        let env = MutationSession::tracked("Alice");
        let empty = format!("\\begin_layout Standard\n\\{key} {value}\n\\end_layout\n");
        let file = env.write_lyx("empty.lyx", &empty.repeat(count), AUTHORS);
        let path = path_arg(&file);
        let before = fs::read(&file).unwrap();
        let property = format!("layout property[{key}]");
        for selector in [&property[..], "layout"] {
            let result = env.run(&["delete", path, selector]);
            prop_assert_eq!(result["code"].as_str(), Some("TRACKING_ERROR"));
            prop_assert_eq!(fs::read(&file).unwrap(), before.clone());
        }
        let changed = env.run(&["set", path, &property, "default"]);
        prop_assert_eq!(changed["modified_nodes"].as_u64(), Some(count as u64));
        let after = fs::read_to_string(&file).unwrap();
        prop_assert_eq!(after.matches(&format!("\\{key} default")).count(), count);
        prop_assert!(!after.contains("\\change_"));
        env.run(&["undo", path]);
        prop_assert_eq!(fs::read(&file).unwrap(), before);
    }

    // DL59–61. Whitespace at either end does not consume the visible
    // excerpt budget. Clipping may not skip an incomplete Unicode scalar.
    #[test]
    fn edit_and_snapshot_summaries_only_clip_trimmed_complete_characters(
        leading in 0..170usize,
        trailing in 0..90usize,
        units in 1..100usize,
        word in prop::sample::select(vec!["A", "é", "字", "🙂", "A 🙂"]),
        split in 0..75usize,
        gap in 0..90usize,
    ) {
        let env = MutationSession::new();
        let left = format!("{}{}", " ".repeat(leading), word.repeat(split));
        let right = format!(
            "{}{}{}",
            " ".repeat(gap),
            word.repeat(units),
            " ".repeat(trailing)
        );
        let body = format!(
            "\\begin_layout Standard\n{left}\n\\emph on\n{right}\n\\emph default\n\\end_layout\n"
        );
        let file = env.write_lyx("spaces.lyx", &body, "");
        let path = path_arg(&file);
        let before = fs::read(&file).unwrap();
        let source = format!("{left}{right}");
        let expected = |limit| {
            let mut text = source.trim().to_owned();
            if text.len() > limit {
                while text.len() > limit {
                    text.pop();
                }
                text.push_str("...");
            }
            text
        };
        let edit = env.run(&["delete", path, "layout"]);
        prop_assert_eq!(&edit["changes"][0]["text"], &expected(80), "{}", edit);
        let undo = env.run(&["undo", path]);
        let label = undo["changes"][0]["label"].as_str().unwrap();
        prop_assert!(
            label.ends_with(&format!("\"{}\"", expected(60))),
            "{}",
            undo
        );
        prop_assert_eq!(fs::read(file).unwrap(), before);
    }

    // DL48/53/61/69/87. A selector can match more nodes than actually
    // contain the needle. Count text and property hits separately.
    #[test]
    fn property_edits_name_the_key_and_report_the_actual_match_count(
        count in 1..7usize,
        repeated in 1..6usize,
        missed in 1..5usize,
        tracked in any::<bool>(),
        key in prop::sample::select(vec!["family", "series", "shape", "color"]),
    ) {
        let env =
            MutationSession::with_config(json!({"authorName":"Alice","trackChanges":tracked}));
        let matching = format!(
            "\\begin_layout Standard\n\\{key} {}\nword\n\\end_layout\n",
            "OLD".repeat(repeated)
        );
        let other = format!("\\begin_layout Standard\n\\{key} unchanged\nword\n\\end_layout\n");
        let file = env.write_lyx(
            "properties.lyx",
            &(matching.repeat(count) + &other.repeat(missed)),
            AUTHORS,
        );
        let path = path_arg(&file);
        let expected = fs::read_to_string(&file).unwrap();
        let selector = format!("property[{key}]");
        let result = env.run(&["set", path, &selector, "new", "--find", "OLD"]);
        prop_assert_eq!(
            result["modified_nodes"].as_u64(),
            Some(count as u64),
            "{}",
            result
        );
        let warnings = json_warnings(&result).join("\n");
        prop_assert!(
            warnings.contains(&format!("property ({} occurrence", count * repeated)),
            "{}",
            warnings
        );
        prop_assert!(
            warnings.contains(&format!("matches {} nodes", count + missed)),
            "{}",
            warnings
        );
        prop_assert_eq!(result["changes"].as_array().unwrap().len(), count);
        for row in result["changes"].as_array().unwrap() {
            prop_assert_eq!(&row["label"], &selector);
        }
        prop_assert_eq!(
            fs::read_to_string(&file).unwrap(),
            expected.replace("OLD", "new")
        );
        env.run(&["undo", path]);
        prop_assert_eq!(fs::read_to_string(file).unwrap(), expected);
    }

    // DL48, DL92, DL103 and DL106. Multiple selector arms can reach one
    // paragraph through different owners. Count each original hit exactly once.
    #[test]
    fn enclosing_and_direct_targets_share_one_search_on_the_saved_text(
        tracked in any::<bool>(),
        reverse in any::<bool>(),
        copies in 1..8usize,
        lines in 1..6usize,
        word in prop::sample::select(vec!["word", "é", "字", "🙂"]),
    ) {
        let env =
            MutationSession::with_config(json!({"authorName":"Alice","trackChanges":tracked}));
        let original = format!("{}|\n", word.repeat(copies)).repeat(lines);
        let body = format!("\\begin_layout Standard\n{original}\\end_layout\n");
        let file = env.write_lyx("once.lyx", &body, AUTHORS);
        let path = path_arg(&file);
        let before = fs::read(&file).unwrap();
        let selector = if reverse {
            "layout text, layout"
        } else {
            "layout, layout text"
        };
        let replacement = format!("{word}X");
        let result = env.run(&["set", path, selector, &replacement, "--find", word]);
        let warnings = json_warnings(&result).join(" ");
        prop_assert!(
            warnings.contains(&format!("matched {} occurrence", copies * lines)),
            "{}",
            result
        );
        prop_assert_eq!(result["modified_nodes"].as_u64(), Some(1), "{}", result);
        let saved = fs::read_to_string(&file).unwrap();
        prop_assert_eq!(
            views(&saved).accepted,
            original.replace('\n', "").replace(word, &replacement),
            "{}",
            saved
        );
        env.run(&["undo", path]);
        prop_assert_eq!(fs::read(file).unwrap(), before);
    }

    #[test]
    fn a_union_preserves_each_runs_own_change_and_property_scope(
        reverse in any::<bool>(),
        text in any::<bool>(),
        tracked in any::<bool>(),
        copies in 1..5usize,
        property in prop::sample::select(vec!["emph on", "series bold", "shape italic"]),
    ) {
        let env =
            MutationSession::with_config(json!({"authorName":"Alice","trackChanges":tracked}));
        let name = property.split_whitespace().next().unwrap();
        let roles = [
            ("inserted", true),
            ("deleted", false),
            ("current", true),
            ("inserted", false),
            ("deleted", true),
            ("current", false),
        ];
        let mut body = "\\begin_layout Standard\n".to_owned();
        let mut accepted = String::new();
        for (i, (kind, style)) in roles.into_iter().enumerate() {
            if style {
                body.push_str(&format!("\\{property}\n"));
            }
            if kind != "current" {
                body.push_str(&format!("\\change_{kind} 2 {}\n", 200 + i));
            }
            let run = "old".repeat(copies);
            body.push_str(&format!("{run}\n"));
            if kind != "current" {
                body.push_str("\\change_unchanged\n");
            }
            if style {
                body.push_str(&format!("\\{name} default\n"));
            }
            body.push_str("|\n");
            if style && (tracked || kind != "deleted") {
                accepted.push_str(&"New".repeat(copies));
            } else if kind != "deleted" {
                accepted.push_str(&run);
            }
            accepted.push('|');
        }
        body.push_str("\\end_layout\n");
        let file = env.write_lyx("scopes.lyx", &body, AUTHORS);
        let path = path_arg(&file);
        let before = fs::read(&file).unwrap();
        let target = if text { "layout text" } else { "layout" };
        let mut arms = ["current", "deleted", "inserted"]
            .map(|region| format!("{target}:property({name}):change({region})"));
        if reverse {
            arms.reverse();
        }
        let selector = arms.join(", ");
        let result = env.run(&["set", path, &selector, "New", "--find", "old"]);
        let saved = fs::read_to_string(&file).unwrap();
        let warnings = json_warnings(&result).join(" ");
        prop_assert!(
            warnings.contains(&format!("matched {} occurrence", 3 * copies)),
            "{}\n{}",
            result,
            saved
        );
        prop_assert_eq!(views(&saved).accepted, accepted, "{}", saved);
        prop_assert_eq!(
            result["modified_nodes"].as_u64(),
            Some(if text { 3 } else { 1 }),
            "{}",
            result
        );
        if tracked {
            prop_assert_eq!(
                views(&saved).deleted.matches("old").count(),
                4 * copies,
                "{}",
                saved
            );
            prop_assert!(saved.contains("\\change_deleted 2 201"), "{}", saved);
            prop_assert!(saved.contains("\\change_deleted 2 204"), "{}", saved);
        } else {
            prop_assert_eq!(
                views(&saved).deleted,
                format!("{}{}", "old".repeat(copies), "New".repeat(copies)),
                "{}",
                saved
            );
        }
        env.run(&["undo", path]);
        prop_assert_eq!(fs::read(file).unwrap(), before);
    }

    #[test]
    fn nested_and_direct_scopes_only_grant_access_to_the_runs_they_selected(
        reverse in any::<bool>(),
        target in
            prop::sample::select(vec!["layout[Plain Layout]", "layout[Plain Layout] text"]),
        deleted in any::<bool>(),
        tracked in any::<bool>(),
        copies in 1..6usize,
    ) {
        let env =
            MutationSession::with_config(json!({"authorName":"Alice","trackChanges":tracked}));
        let region = if deleted { "deleted" } else { "inserted" };
        let run = "old".repeat(copies);
        let body = format!(
            "\\begin_layout Standard\n\\emph on\nold\n\\emph default\n\\begin_inset Caption Standard\n\\begin_layout Plain Layout\n\\emph on\n{run}\n\\emph default\n\\change_{region} 2 123\n{run}\n\\change_unchanged\n{run}\n\\end_layout\n\\end_inset\n\\end_layout\n"
        );
        let file = env.write_lyx("caption.lyx", &body, AUTHORS);
        let path = path_arg(&file);
        let before = fs::read(&file).unwrap();
        let mut arms = [
            "layout[Standard]:property(emph)".to_owned(),
            format!("{target}:change({region})"),
        ];
        if reverse {
            arms.reverse();
        }
        let result = env.run(&["set", path, &arms.join(", "), "NEW", "--find", "old"]);
        let saved = fs::read_to_string(&file).unwrap();
        let count = 1 + 2 * copies;
        let warnings = json_warnings(&result).join(" ");
        prop_assert!(
            warnings.contains(&format!("matched {count} occurrence")),
            "{}\n{}",
            result,
            saved
        );
        prop_assert_eq!(saved.matches("NEW").count(), count, "{}", saved);
        prop_assert_eq!(
            saved.matches("old").count(),
            if tracked { count + copies } else { copies },
            "{}",
            saved
        );
        env.run(&["undo", path]);
        prop_assert_eq!(fs::read(file).unwrap(), before);
    }

    // DL106 B1, DL120 A3. LyX exports the original deletion under its
    // original reviewer. The new author can only reject their own revision.
    #[test]
    fn a_phrase_across_deleted_and_current_runs_requires_both_scopes(
        left in "[a-fé]{1,7}",
        right in "[g-z字]{1,8}",
        text in any::<bool>(),
        reverse in any::<bool>(),
    ) {
        let env = MutationSession::tracked("Bob");
        let original = format!(
            "\\begin_layout Standard\nBEFORE\n\\change_deleted 1 123\n{left}\n\\change_unchanged\n{right}\nAFTER\n\\end_layout\n"
        );
        let file = env.write_lyx("both.lyx", &original, AUTHORS);
        let path = path_arg(&file);
        let before = fs::read(&file).unwrap();
        let phrase = format!("{left}{right}");
        let target = if text { "layout text" } else { "layout" };
        let mut scopes = ["current", "deleted"].map(|kind| format!("{target}:change({kind})"));
        for arm in &scopes {
            let fail = env.run(&["set", path, arm, "NEW", "--find", &phrase]);
            prop_assert_eq!(fail["code"].as_str(), Some("NO_MATCH"), "{}", fail);
            prop_assert_eq!(fs::read(&file).unwrap(), before.clone());
        }
        if reverse {
            scopes.reverse();
        }
        let ok = env.run(&["set", path, &scopes.join(", "), "NEW", "--find", &phrase]);
        prop_assert_eq!(ok["modified_nodes"].as_u64(), Some(1), "{}", ok);
        let saved = fs::read_to_string(&file).unwrap();
        prop_assert_eq!(views(&saved).accepted, "BEFORENEWAFTER", "{}", saved);
        prop_assert!(
            saved.contains(&format!(
                "\\change_deleted 1 123\n{left}\n\\change_deleted 2 "
            )),
            "{}",
            saved
        );
        let replay = env.run(&["undo", path, "layout"]);
        prop_assert_eq!(replay["undone_changes"].as_u64(), Some(2), "{}", replay);
        let restored = fs::read_to_string(&file).unwrap();
        prop_assert_eq!(
            views(&restored).accepted,
            format!("BEFORE{right}AFTER"),
            "{}",
            restored
        );
        prop_assert_eq!(views(&restored).deleted, left, "{}", restored);
        prop_assert!(restored.contains("\\change_deleted 1 123"), "{}", restored);
    }

    // DL84/85 and DL120. Each direct target is one saved text run. The
    // last existing paragraph break is outside all of those replacements.
    #[test]
    fn mixed_run_batches_preserve_review_ownership_order_and_terminal_breaks(
        extra in prop::collection::vec((0..4usize, any::<bool>()), 0..16),
        value in "[A-Zé字🙂]{1,9}",
        reverse in any::<bool>(),
        break_kind in prop::sample::select(vec!["inserted", "deleted"]),
        union in any::<bool>(),
    ) {
        let env = MutationSession::tracked("Alice");
        let mut body = "\\begin_layout Standard\n".to_owned();
        let mut expected = String::new();
        let mut statuses = Vec::new();
        let mut all = vec![(0, true), (1, true), (2, true), (3, true), (0, false)];
        all.extend(extra);
        if reverse {
            all.reverse();
        }
        let mut count = 0;
        for (i, (kind, select)) in all.into_iter().enumerate() {
            let word = format!("word{i}!");
            if select {
                body.push_str("\\emph on\n");
            }
            let marker = match kind {
                0 => String::new(),
                1 => format!("\\change_inserted 1 {}\n", 200 + i),
                2 => format!("\\change_inserted 2 {}\n", 200 + i),
                _ => format!("\\change_deleted 2 {}\n", 200 + i),
            };
            body.push_str(&format!("{marker}{word}\n"));
            if kind != 0 {
                body.push_str("\\change_unchanged\n");
            }
            if select {
                body.push_str("\\emph default\n");
            }
            body.push_str("|\n");
            let inserted = (value.clone(), "change_inserted 1");
            if select {
                count += 1;
                expected.push_str(&value);
                if kind == 0 {
                    statuses.push((word, "change_deleted 1"));
                    statuses.push(inserted);
                } else {
                    statuses.push(inserted);
                    if kind != 1 {
                        statuses.push((
                            word,
                            if kind == 3 {
                                "change_deleted 2"
                            } else {
                                "change_deleted 1"
                            },
                        ));
                    }
                }
            } else {
                if kind != 3 {
                    expected.push_str(&word);
                }
                statuses.push((
                    word,
                    [
                        "",
                        "change_inserted 1",
                        "change_inserted 2",
                        "change_deleted 2",
                    ][kind],
                ));
            }
            expected.push('|');
            statuses.push(("|".to_owned(), ""));
        }
        let end = format!("\\change_{break_kind} 2 987\n\\end_layout\n");
        body.push_str(&end);
        let file = env.write_lyx("alternating.lyx", &body, AUTHORS);
        let path = path_arg(&file);
        let before = fs::read(&file).unwrap();
        let selector = if union {
            "layout text:property(emph):change(inserted), layout text:property(emph):last, layout text:property(emph)"
        } else {
            "layout text:property(emph)"
        };
        let result = env.run(&["set", path, selector, &value]);
        prop_assert_eq!(result["modified_nodes"].as_u64(), Some(count), "{}", result);
        let saved = fs::read_to_string(&file).unwrap();
        prop_assert_eq!(views(&saved).accepted, expected, "{}", saved);
        prop_assert!(saved.contains(&end), "{}", saved);
        let mut marker = "";
        let mut expected = statuses.into_iter();
        for line in saved
            .lines()
            .skip_while(|line| !line.starts_with("\\begin_layout"))
            .skip(1)
            .take_while(|line| *line != "\\end_layout")
        {
            if line == "\\change_unchanged" {
                marker = "";
            } else if line.starts_with("\\change_") {
                marker = line[1..].rsplit_once(' ').unwrap().0;
            } else if !line.starts_with('\\') && !line.is_empty() {
                prop_assert_eq!(
                    expected.next(),
                    Some((line.to_owned(), marker)),
                    "{}",
                    saved
                );
            }
        }
        prop_assert_eq!(expected.next(), None);
        env.run(&["undo", path]);
        prop_assert_eq!(fs::read(file).unwrap(), before);
    }

    // One source line can have many matches. Neither their count nor their
    // contents should change where an untracked replacement wraps the file.
    #[test]
    fn dense_replacements_preserve_physical_lines_and_all_saved_occurrences(
        prefix in "[a-zé字]{0,5}",
        suffix in "[a-zé字]{0,5}",
        separator in "[-+., !🙂]{0,4}",
        word in "[A-Z漢🙂]{1,8}",
        count in 120..460usize,
        tracked in any::<bool>(),
        direct in any::<bool>(),
    ) {
        let env =
            MutationSession::with_config(json!({"authorName":"Alice","trackChanges":tracked}));
        let find = format!("{prefix}@{suffix}");
        let replacement = format!("{prefix}{word}{suffix}");
        let original = format!("{find}{separator}").repeat(count);
        let expected = original.replace(&find, &replacement);
        let body = format!("\\begin_layout Standard\nPRE\n{original}\nPOST\n\\end_layout\n");
        let file = env.write_lyx("dense.lyx", &body, AUTHORS);
        let before = fs::read(&file).unwrap();
        let path = path_arg(&file);
        let selector = if direct { "layout text" } else { "layout" };
        let result = env.run(&["set", path, selector, &replacement, "--find", &find]);
        prop_assert!(
            json_warnings(&result)
                .join(" ")
                .contains(&format!("{count} occurrence")),
            "{}",
            result
        );
        let saved = fs::read_to_string(&file).unwrap();
        let view = views(&saved);
        prop_assert_eq!(view.accepted, format!("PRE{expected}POST"));
        if tracked {
            prop_assert_eq!(view.original, format!("PRE{original}POST"));
            prop_assert_eq!(view.inserted, word.repeat(count));
            prop_assert_eq!(view.deleted, "@".repeat(count));
        } else {
            prop_assert!(saved.contains(&body.replace(&find, &replacement)));
        }
        env.run(&["undo", path]);
        prop_assert_eq!(fs::read(&file).unwrap(), before);
    }

    #[test]
    fn spanning_replacement_keeps_markers_used_by_skipped_prose(
        count in 1..90usize,
        text in "[a-z🙂é]{1,12}",
        hidden in any::<bool>(),
        tracked in any::<bool>(),
    ) {
        let env =
            MutationSession::with_config(json!({"authorName":"Alice","trackChanges":tracked}));
        let props = "\\family roman\n\\series bold\n\\emph on\n".repeat(count);
        let omitted = if hidden {
            format!("\\change_deleted 2 11\n{text}\n\\change_unchanged\n")
        } else {
            String::new()
        };
        let body =
            format!("\\begin_layout Standard\nOpenA\n{props}{omitted}BClose\n\\end_layout\n");
        let file = env.write_lyx("skip.lyx", &body, AUTHORS);
        let before = fs::read(&file).unwrap();
        let path = path_arg(&file);
        let result = env.run(&["set", path, "layout", "X", "--find", "AB"]);
        prop_assert_eq!(result["modified_nodes"].as_u64(), Some(1), "{}", result);
        let saved = fs::read_to_string(&file).unwrap();
        let actual = views(&saved);
        prop_assert_eq!(actual.accepted, "OpenXClose");
        prop_assert_eq!(
            saved.matches("\\family roman").count(),
            if hidden { count } else { 0 }
        );
        if hidden {
            prop_assert!(
                saved.contains(&format!("\\change_deleted 2 11\n{text}\n")),
                "{}",
                saved
            );
        }
        if tracked {
            prop_assert_eq!(
                actual.original,
                format!("OpenA{}BClose", if hidden { text.as_str() } else { "" })
            );
        }
        env.run(&["undo", path]);
        prop_assert_eq!(fs::read(&file).unwrap(), before);
    }

    // Searching with the CLI's traversal index must agree with the library
    // when the same paragraph is edited in isolation. Adjacent wrapped lines
    // share styles and markers until a saved property changes their scope.
    #[test]
    fn wrapped_paragraph_matches_the_library_and_the_selected_review_projection(
        runs in prop::collection::vec((any::<bool>(), 0..3usize, 1..25usize), 1..24),
        target in 0..3usize,
        key in prop::sample::select(vec!["emph on", "series bold", "shape italic"]),
        find in prop::sample::select(vec!["word", "🙂好", "aé𐐀"]),
        replacement in prop::sample::select(vec!["new", "N🙂", "X Y"]),
    ) {
        let marks = [
            "\\change_unchanged",
            "\\change_inserted 2 11",
            "\\change_deleted 2 17",
        ];
        let changes = ["current", "inserted", "deleted"];
        let property = key.split_whitespace().next().unwrap();
        let mut body = "\\begin_layout Standard\n".to_string();
        let mut accepted = String::new();
        let mut original = String::new();
        let mut count = 0;
        for (styled, region, n) in runs.into_iter().chain([(true, target, 2)]) {
            let style = if styled {
                key.to_owned()
            } else {
                format!("{property} default")
            };
            body.push_str(&format!("\\{style}\n{}\n", marks[region]));
            for _ in 0..n {
                let selected = styled && region == target;
                count += usize::from(selected);
                for ch in find.chars() {
                    body.push(ch);
                    body.push('\n');
                }
                body.push_str("|\n");
                let run = format!("{}|", if selected { replacement } else { find });
                if region != 2 {
                    accepted.push_str(&run);
                }
                if region != 1 {
                    original.push_str(&run);
                }
            }
        }
        body.push_str("\\change_unchanged\n\\end_layout\n");
        let selector = format!("layout:property({property}):change({})", changes[target]);
        let env = MutationSession::with_config(json!({"trackChanges":false}));
        let file = env.write_lyx("wrapped.lyx", &body, AUTHORS);
        let source = fs::read_to_string(&file).unwrap();
        let mut doc = lq::parse(&source, false).unwrap();
        let layout = lq::query(&doc, "layout").unwrap()[0];
        let scope = lq::build_scope_predicate(&selector).unwrap();
        let change = lq::apply_cross_node_replace(
            &mut doc,
            layout,
            find,
            replacement,
            false,
            1,
            "9",
            scope.as_ref(),
            None,
        );
        prop_assert_eq!(change.match_count, count);
        doc.set_children(layout, change.new_children);
        let path = path_arg(&file);
        env.run(&["set", path, &selector, replacement, "--find", find]);
        let saved = fs::read_to_string(&file).unwrap();
        let projection = views(&saved);
        prop_assert_eq!(projection.accepted, accepted);
        prop_assert_eq!(projection.original, original);
        prop_assert_eq!(saved, lq::serialize(&doc));
        env.run(&["undo", path]);
        prop_assert_eq!(fs::read_to_string(&file).unwrap(), source);
    }

    // Use the library's independent, fully attributed map as an oracle
    // for nested editor scopes. Every run has its own saved timestamp.
    #[test]
    fn revising_an_inset_retains_its_parent_and_sibling_authorship(
        authors in prop::collection::vec((any::<bool>(), any::<bool>()), 1..13),
        timestamp in 1_000_000_000..1_700_000_000u32,
        inherited in any::<bool>(),
        direct in any::<bool>(),
        crlf in any::<bool>(),
    ) {
        let env = MutationSession::with_config(json!({"authorName":"Alice","trackChanges":false}));
        let mut body = "\\begin_layout Standard\nBefore\n".to_owned();
        let outer = if inherited {
            "change_inserted"
        } else {
            "change_deleted"
        };
        body.push_str(&format!("\\{outer} 2 {timestamp}\n\\begin_inset Foot\nstatus open\n\n\\begin_layout Plain Layout\nstart\n"));
        for (i, (deleted, other)) in authors.iter().enumerate() {
            let region = if *deleted {
                "change_deleted"
            } else {
                "change_inserted"
            };
            let author = 1 + usize::from(*other);
            body.push_str(&format!(
                "\\{region} {author} {}\nword{i}\n\\change_unchanged\n|\n",
                timestamp + 1 + i as u32
            ));
        }
        body.push_str(
            "needle\nend\n\\end_layout\n\\end_inset\n\\change_unchanged\nAfter\n\\end_layout\n",
        );
        let file = env.write_lyx("nested.lyx", &body, AUTHORS);
        if crlf {
            let source = fs::read_to_string(&file).unwrap();
            fs::write(&file, source.replace('\n', "\r\n")).unwrap();
        }
        let source = fs::read_to_string(&file).unwrap();
        let mut doc = lq::parse(&source, false).unwrap();
        let owner = lq::query(&doc, "layout[Plain Layout]").unwrap()[0];
        let states = lq::build_traversal_state_index(&doc, doc.root());
        let revision = if inherited { "inserted" } else { "deleted" };
        let selector = if direct {
            format!("layout[Plain Layout] text:change({revision})")
        } else {
            format!("layout[Plain Layout]:change({revision})")
        };
        let scope = lq::build_scope_predicate(&selector).unwrap();
        let edits = lq::apply_cross_node_replace(
            &mut doc,
            owner,
            "needle",
            "fresh",
            false,
            1,
            "1",
            scope.as_ref(),
            states.get(&owner),
        );
        prop_assert_eq!(edits.match_count, 1);
        doc.set_children(owner, edits.new_children);
        let path = path_arg(&file);
        env.run(&["set", path, &selector, "fresh", "--find", "needle"]);
        let saved = fs::read_to_string(&file).unwrap();
        prop_assert!(
            saved.contains(&format!("\\{outer} 2 {timestamp}")),
            "{}",
            saved
        );
        prop_assert_eq!(saved, lq::serialize(&doc));
        env.run(&["undo", path]);
        // Saved files, including undo, use the serializer's LF convention.
        prop_assert_eq!(
            fs::read_to_string(file).unwrap(),
            source.replace("\r\n", "\n")
        );
    }

    #[test]
    fn whole_value_replacement_subsumes_direct_text_and_change_markers(
        tracked in any::<bool>(),
        reverse in any::<bool>(),
        kind in 0..4usize,
        repeat in 1..5usize,
        word in prop::sample::select(vec!["new", "Ω字", "before", "changed"]),
    ) {
        let env = MutationSession::with_config(
            json!({"authorName":"Alice","trackChanges":tracked,"sourceLines":true}),
        );
        let old = "before\n\\change_deleted 2 909\npast\n\\change_inserted 2 910\nchanged\n\\change_unchanged\n.\n".repeat(repeat);
        let body = format!("\\begin_layout Standard\n{old}\\end_layout\n");
        let other = [
            "layout text",
            "layout text:change(inserted)",
            "layout property[change_inserted]",
            "layout text, layout property[change_deleted], layout property[change_unchanged]",
        ][kind];
        let selector = if reverse {
            format!("{other}, layout")
        } else {
            format!("layout, {other}")
        };
        let file = env.write_lyx("overlap.lyx", &body, AUTHORS);
        let path = path_arg(&file);
        let before = fs::read(&file).unwrap();
        let result = env.run(&["set", path, &selector, word]);
        prop_assert_eq!(result["modified_nodes"].as_u64(), Some(1), "{}", result);
        let saved = fs::read_to_string(&file).unwrap();
        prop_assert_eq!(views(&saved).accepted, word, "{}", saved);
        let mut marker = "";
        let mut past = 0;
        for line in saved.lines() {
            if line.starts_with("\\change_") {
                marker = line;
            } else if line == "past" {
                prop_assert_eq!(marker, "\\change_deleted 2 909", "{}", saved);
                past += 1;
            }
        }
        prop_assert_eq!(past, repeat, "{}", saved);
        env.run(&["undo", path]);
        prop_assert_eq!(fs::read(file).unwrap(), before);
    }

    #[test]
    fn pending_text_does_not_select_literal_backslashes_in_the_same_paragraph(
        track in any::<bool>(),
        region in prop::sample::select(vec!["inserted", "deleted"]),
        copies in 1..5usize,
        word in "[a-z字é]{2,8}",
        phrase in 0..5u8,
    ) {
        // A backslash is prose for layout searches, but is stored as a
        // property and never returned by a direct text selector.
        let env = MutationSession::with_config(json!({"authorName":"Alice","trackChanges":track}));
        let slashes = "\\backslash\n".repeat(copies);
        let body = format!(
            "\\begin_layout Standard\nLeft\n{slashes}\\change_{region} 2 123\n{word}\n\\backslash\nEnd\n\\change_unchanged\nRight\n\\end_layout\n"
        );
        let file = env.write_lyx("literal.lyx", &body, AUTHORS);
        let path = path_arg(&file);
        let before = fs::read(&file).unwrap();
        let selector = format!("layout text:change({region})");
        let find = match phrase {
            0 => "\\".to_owned(),
            1 => format!("\\{word}"),
            2 => format!("{word}\\"),
            3 => format!("{word}\\End"),
            _ => "\\".repeat(copies),
        };
        let result = env.run(&["set", path, &selector, "unsafe", "--find", &find]);
        prop_assert_eq!(result["code"].as_str(), Some("NO_MATCH"), "{}", result);
        prop_assert_eq!(fs::read(&file).unwrap(), before.clone());

        let edit = env.run(&["set", path, "layout", "literal", "--find", "\\"]);
        prop_assert_eq!(edit["modified_nodes"].as_u64(), Some(1), "{}", edit);
        let count = copies + usize::from(region == "inserted");
        let report = json_warnings(&edit).join("\n");
        prop_assert!(
            report.contains(&format!("layout[Standard] ({count} occurrence")),
            "{}",
            report
        );
        env.run(&["undo", path]);
        prop_assert_eq!(fs::read(file).unwrap(), before);
    }

    // DL48/53/61/69/87. Presentation follows the first successful
    // selector arm for each label, even when the edit walks the body in order.
    #[test]
    fn replacement_summaries_group_repeated_labels_in_first_hit_order(
        branches in prop::collection::vec((0..9u8, 0usize..5), 1..28),
        reverse in any::<bool>(),
        tracked in any::<bool>(),
    ) {
        let env =
            MutationSession::with_config(json!({"authorName":"Alice","trackChanges":tracked}));
        let mut body = String::from(
            "\\begin_layout Title\nredred\n\\end_layout\n\\begin_layout Section\n\\color red\nred\n\\end_layout\n",
        );
        let mut groups = Vec::<(String, usize)>::new();
        let mut nodes = 3;
        for (number, hits) in branches {
            let name = format!("Branch Variant{number}");
            body.push_str(&format!(
                "\\begin_layout Standard\n\\begin_inset {name}\nstatus open\n\n\\begin_layout Plain Layout\nx{}\n\\end_layout\n\\end_inset\n\\end_layout\n",
                "red".repeat(hits)
            ));
            if hits > 0 {
                nodes += 1;
                let label = format!("inset[{name}]");
                if let Some((_, total)) = groups.iter_mut().find(|(old, _)| *old == label) {
                    *total += hits;
                } else {
                    groups.push((label, hits));
                }
            }
        }
        let file = env.write_lyx("summary.lyx", &body, AUTHORS);
        let path = path_arg(&file);
        let before = fs::read(&file).unwrap();
        let mut labels = vec![
            ("property".into(), 1),
            ("layout[Section]".into(), 1),
            ("text".into(), 2),
        ];
        let selector = if reverse {
            labels.extend(groups);
            "property[color], layout[Section], layout[Title] text, inset[Branch], layout[Section] text"
        } else {
            groups.append(&mut labels);
            labels = groups;
            "inset[Branch], property[color], layout[Section] text, layout[Section], layout[Title] text"
        };
        let result = env.run(&["set", path, selector, "blue", "--find", "red"]);
        let warnings = json_warnings(&result).join("\n");
        let total = labels.iter().map(|(_, n)| n).sum::<usize>();
        let summary = labels
            .into_iter()
            .map(|(name, n)| {
                let suffix = if n == 1 { "" } else { "s" };
                format!("{name} ({n} occurrence{suffix})")
            })
            .collect::<Vec<_>>()
            .join(", ");
        prop_assert_eq!(
            result["modified_nodes"].as_u64(),
            Some(nodes as u64),
            "{}",
            result
        );
        prop_assert!(
            warnings.contains(&format!(
                "matched {total} occurrences of 'red' across {nodes} node(s): {summary}."
            )),
            "{}",
            warnings
        );
        prop_assert_eq!(
            fs::read_to_string(&file).unwrap().matches("blue").count(),
            total
        );
        env.run(&["undo", path]);
        prop_assert_eq!(fs::read(file).unwrap(), before);
    }

    // LyX's LaTeX export of the unedited example contains
    // "Before \emph{styled} end". An identical untracked --find used
    // to flatten that phrase into a single unformatted line.
    #[test]
    fn untracked_identical_phrases_preserve_formatting_and_reviewers(
        value in "[a-zé字🙂]{1,10}",
        repeats in 1..6usize,
        style in
            prop::sample::select(vec!["emph on", "bar under", "series bold", "shape italic"]),
        pending in any::<bool>(),
        deleted in any::<bool>(),
        wrapped in any::<bool>(),
    ) {
        let env = MutationSession::with_config(json!({"trackChanges":false, "refresh":"none"}));
        let change = if pending {
            "\\change_inserted 2 179\n"
        } else {
            ""
        };
        let end = if pending { "\\change_unchanged\n" } else { "" };
        let hidden = if deleted {
            "\\change_deleted 2 101\nformer\n\\change_unchanged\n"
        } else {
            ""
        };
        let start = if wrapped { "Be\nfore " } else { "Before " };
        let key = style.split_whitespace().next().unwrap();
        let lines =
            format!("{start}\n{hidden}\\{style}\n{change}{value}\n{end}\\{key} default\n end\n");
        let body = format!(
            "\\begin_layout Standard\n{}\\end_layout\n",
            lines.repeat(repeats)
        );
        let file = env.write_lyx("keep-style.lyx", &body, AUTHORS);
        let path = path_arg(&file);
        let phrase = format!("Before {value} end");
        let before = fs::read_to_string(&file).unwrap();
        let result = env.run(&["set", path, "layout[Standard]", &phrase, "--find", &phrase]);
        prop_assert_eq!(&result["modified_nodes"], 1, "{}", result);
        let message = json_warnings(&result).join("\n");
        prop_assert!(
            message.contains(&format!("matched {repeats} occurrence")),
            "{}",
            message
        );
        prop_assert_eq!(fs::read_to_string(&file).unwrap(), before);
    }
}
