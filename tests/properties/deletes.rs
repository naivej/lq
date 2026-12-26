use super::*;
use proptest::prelude::*;

proptest! {
    #![proptest_config(crate::common::property_cases(14))]

    // DL123/125/126. Formatting immediately before a run belongs to its
    // first content, even across a change opener. Adjacent deletions by the
    // same author coalesce. A final open region includes the paragraph break.
    #[test]
    fn whole_paragraph_deletion_folds_properties_and_insets_by_reviewer(
        runs in prop::collection::vec((0..4usize, any::<bool>(), 1..5usize), 1..10),
        trailing_break in any::<bool>(),
        before in any::<bool>(),
    ) {
        let env = MutationSession::tracked("Bob");
        let mut layout = String::from("\\begin_layout Standard\n");
        let mut expected = Vec::<String>::new();
        let mut previous = 0;
        for (i, &(kind, inset, n)) in runs.iter().enumerate() {
            let author = if kind == 2 { 1 } else { 2 };
            if previous != author {
                expected.push(format!("cd:{author}"));
                previous = author;
            }
            layout.push_str(&"\\emph on\n".repeat(n));
            expected.extend(vec!["emph=on".to_owned(); n]);
            if kind > 0 {
                let marker = ["", "inserted 1", "deleted 1", "deleted 2"][kind];
                layout.push_str(&format!("\\change_{marker} {}\n", 1200 + i));
            }
            if inset {
                layout.push_str(&format!("\\begin_inset Formula $x_{i}$\n\\end_inset\n"));
                expected.push("inset".into());
            } else {
                layout.push_str(&format!("text{i}\n"));
                expected.push(format!("text{i}"));
            }
            if kind > 0 {
                layout.push_str("\\change_unchanged\n");
            }
        }
        if previous != 2 {
            expected.push("cd:2".into());
        }
        layout.push_str("\\emph default\n");
        if trailing_break {
            layout.push_str("\\change_inserted 1 1700010000\n");
        }
        layout.push_str("tail\n\\end_layout\n");
        expected.extend(["emph=default".to_owned(), "tail".to_owned()]);
        if !trailing_break {
            expected.push("cu".into());
        }

        let untouched = "\\begin_layout Section\n\\change_inserted 1 1\n\\change_unchanged\nsentinel\n\\end_layout\n";
        let body = if before {
            format!("{untouched}{layout}")
        } else {
            format!("{layout}{untouched}")
        };
        let file = env.write_lyx("fold.lyx", &body, ALICE_AND_BOB);
        let path = path_arg(&file);
        let initial = read(&file);
        let result = env.run(&["delete", path, "layout[Standard]"]);
        prop_assert_eq!(
            result["tracked_deleted_nodes"].as_u64(),
            Some(1),
            "{}",
            result
        );
        let doc = parse_file(&file);
        let children = layout_children(&doc, usize::from(before));
        prop_assert_eq!(
            render_sequence(&doc, &children),
            expected,
            "{}",
            read(&file)
        );
        prop_assert_eq!(max_marker_depth(&doc, &children), 1);
        prop_assert!(read(&file).contains(untouched));
        env.run(&["undo", path]);
        prop_assert_eq!(read(&file), initial);
    }

    // Selecting part of another reviewer's insertion temporarily replaces
    // its marker. Own inserted text disappears. Surviving prefixes, suffixes
    // and an inserted paragraph break keep their original attribution.
    #[test]
    fn deleting_a_slice_of_pending_text_preserves_the_surrounding_run(
        author in 1..=2usize,
        prefix in 0..6usize,
        suffix in 0..6usize,
        removed in 1..6usize,
        open in any::<bool>(),
        timestamp in 111..999999999u32,
    ) {
        let env = MutationSession::tracked("Alice");
        let marker = format!("\\change_inserted {author} {timestamp}");
        let body = format!(
            "\\begin_layout Standard\n{marker}\n{}{}{}{}\\end_layout\n\n\\begin_layout Standard\nend\n\\end_layout\n",
            "prefix\n".repeat(prefix),
            "remove\n".repeat(removed),
            "suffix\n".repeat(suffix),
            if open { "" } else { "\\change_unchanged\n" }
        );
        let file = env.write_lyx("slice.lyx", &body, ALICE_AND_BOB);
        let path = path_arg(&file);
        let start = read(&file);
        let selector = (1..=removed)
            .map(|i| format!("layout text:nth-match({})", prefix + i))
            .collect::<Vec<_>>()
            .join(", ");
        let result = env.run(&["delete", path, &selector]);
        prop_assert_eq!(
            result["tracked_deleted_nodes"].as_u64(),
            Some(removed as u64),
            "{}",
            result
        );
        let doc = parse_file(&file);
        let children = first_layout_children(&doc);
        let mut expected = Vec::<String>::new();
        let opener = format!("change_inserted={author} {timestamp}");
        if prefix > 0 || (author == 1 && (suffix > 0 || open)) {
            expected.push(opener.clone());
        }
        expected.extend(vec!["prefix".to_owned(); prefix]);
        if author != 1 {
            expected.push("cd:1".into());
            expected.extend(vec!["remove".to_owned(); removed]);
            if suffix > 0 || open {
                expected.push(opener);
            }
        }
        expected.extend(vec!["suffix".to_owned(); suffix]);
        if !open && !expected.is_empty() {
            expected.push("cu".into());
        }
        prop_assert_eq!(
            render_sequence(&doc, &children),
            expected,
            "{}",
            read(&file)
        );
        prop_assert!(max_marker_depth(&doc, &children) <= 1);
        env.run(&["undo", path]);
        prop_assert_eq!(read(&file), start);
    }
}
