use super::*;
use crate::cli::find::{matches_owner, owners};
use crate::parser::{parse, stream::windows};
use crate::text_utils::{NonOutputIndex, find_body};
use proptest::prelude::*;

proptest! {
    #[test]
    fn chunked_owner_counts_agree_with_a_tree_even_inside_ert_and_split_words(
        capacity in 1..150usize,
        rows in prop::collection::vec(
            (
                0..7usize,
                any::<bool>(),
                prop::sample::select(vec!["", "ax", "a", "界", "a-", "'", " "]),
            ),
            1..9,
        ),
        needle in prop::sample::select(vec![
            "ab",
            "a-b",
            "a'b",
            "a界",
            "界b",
            "b",
            "界",
            "...",
            "a\\b",
            "a\nb",
            r"(?s)^a.*b$",
            r"\b[A-Z]+\b",
            r"a\\b",
            "^",
            "missing",
        ]),
        word in any::<bool>(),
        regex in any::<bool>(),
        ignore in any::<bool>(),
        crlf in any::<bool>(),
        scope in prop::sample::select(vec![
            None,
            Some("layout"),
            Some("inset[Foot] layout"),
            Some("inset[ERT]"),
            Some("layout:note"),
            Some("inset[Note Note], layout[Plain]"),
            Some("document body"),
            Some("inset[Foot], inset[Note Note] layout, inset[ERT]"),
            Some("layout:property(emph), inset[Note] layout:contains(ab)"),
            Some("layout:contains(b):nth-match(2n+1):last"),
            Some("inset[ERT]:last"),
            Some("inset[Note] layout:last"),
            Some("layout:last:nth-match(even)"),
            Some("layout:nth-match(-2n+7):last:first"),
            Some("layout[Standard]:last"),
            Some("inset[Note]:not(inset[Foot]), layout:change(deleted)"),
            Some("layout:change(current):nth-match(odd), inset[Note] layout:first"),
            Some("body layout:contains(b):nth-match(2n+1), inset[ERT]:first"),
            Some("layout:not(inset[Foot]):contains(b), inset[Foot] layout:nth-match(-2n+7)"),
        ]),
    ) {
        let mut source = String::from("#LyX\n\\begin_document\n\\begin_body\n");
        for (kind, deleted, prefix) in rows {
            let between = [
                "\\backslash\n",
                "\\SpecialChar ldots\n",
                "\\emph on\n",
                "\\begin_inset ERT\n\\begin_layout Plain Layout\na\n\\end_layout\n\\begin_layout Plain Layout\nb\n\\end_layout\n\\end_inset\n",
                "\\begin_inset Foot\n\\begin_layout Plain Layout\nab\n\\end_layout\n\\end_inset\n",
                "\\begin_inset Note Note\n\\begin_layout Plain Layout\nab\n\\end_layout\n\\end_inset\n",
                "界\n",
            ][kind];
            let marker = if deleted {
                "\\change_deleted 2 3\n"
            } else {
                ""
            };
            source.push_str(&format!("\\begin_layout Standard\n{prefix}\n{marker}{between}\\change_unchanged\nb\n\\end_layout\n"));
        }
        source.push_str("\\end_body\n\\end_document");
        if crlf {
            source = source.replace('\n', "\r\n");
        }
        let Ok(pattern) = Pattern::new(needle, regex, ignore) else {
            return Ok(());
        };
        let doc = parse(&source, false).unwrap();
        let visibility = NonOutputIndex::new(&doc, doc.root());
        let selected = scope.map(|raw| crate::query::scoped_nodes(&doc, raw, &visibility).unwrap());
        let expected = owners(&doc, &find_body(&doc), &visibility, selected.as_ref())
            .filter(|&node| matches_owner(&doc, node, &pattern, word))
            .count();
        let plan = scope.map(|raw| ScanPlan::parse(raw, true).unwrap());
        let mut counter = WindowSearch::new(&pattern, word, plan.as_ref(), None).unwrap();
        let complete = windows(
            source.as_bytes(),
            capacity,
            HiddenInsets::needs_index,
            |w| counter.visit(w),
        )
        .unwrap();
        prop_assert!(complete);
        prop_assert_eq!(counter.finish(), Some(expected));
    }

    #[test]
    fn sparse_excerpts_keep_layouts_that_span_windows_and_addresses_on_both_sides(
        rows in prop::collection::vec(
            (0..5usize, any::<bool>(), any::<bool>(), any::<bool>()),
            2..18,
        ),
        capacity in 1..620usize,
        crlf in any::<bool>(),
        raw in prop::sample::select(vec![
            None,
            Some("layout"),
            Some("inset[Note],layout"),
            Some("inset[Foot] layout"),
            Some("inset[ERT]"),
            Some("layout:contains(hit):nth-match(odd)"),
            Some("layout[Standard]:last"),
            Some("inset[ERT]:last"),
            Some("inset[Note]:last"),
            Some("layout:contains(hit):nth-match(3n+2):last"),
            Some("layout:nth-match(-2n+9):last:first"),
            Some("inset[Note] layout:contains(hit),layout:contains(hit):first"),
            Some("layout:not(inset[Foot]):nth-match(3n+2), inset[Foot] layout:nth-match(even)"),
            Some("inset[Note]:not(text:change(deleted)), layout[Standard]:contains(word)"),
        ]),
        regex in any::<bool>(),
    ) {
        let mut text = String::from("#LyX\n\\begin_document\n\\begin_body\n");
        for (i, (k, outer, inner, indent)) in rows.into_iter().enumerate() {
            let kind = ["Flex Code", "Foot", "Note Note", "ERT", "Formula $x+y$"][k];
            let word = |include| if include { "hit" } else { "word" };
            if indent {
                text.push_str("\\begin_deeper\n");
            }
            text.push_str(&format!(
                concat!(
                    "\\begin_layout Standard\nouter {i}\n\\begin_inset {kind}\nstatus open\n",
                    "\\begin_layout Plain Layout\n{} Ω {i}\n\\end_layout\n\\end_inset\n",
                    "{} {i}\n\\end_layout\n\n",
                ),
                word(inner),
                word(outer),
                kind = kind,
                i = i,
            ));
            if indent {
                text.push_str("\\end_deeper\n");
            }
        }
        text.push_str("\\end_body\n\\end_document\n");
        if crlf {
            text = text.replace('\n', "\r\n");
        }
        let pattern = Pattern::new("hit", regex, false).unwrap_or_else(|e| panic!("{}", e.message));
        let scope = raw.map(|s| ScanPlan::parse(s, true).unwrap());
        let query = || Query {
            pattern: &pattern,
            word: false,
            source_lines: true,
        };
        let mut hits = Vec::new();
        let (n, hidden) = search(&text, &pattern, false, scope.as_ref(), Some(&mut hits))
            .unwrap()
            .unwrap();
        let expected = excerpts(&text, &mut hits, query(), hidden).unwrap();
        let mut captured = Capture::default();
        let mut stream =
            WindowSearch::new(&pattern, false, scope.as_ref(), Some(&mut captured)).unwrap();
        let complete = windows(text.as_bytes(), capacity, HiddenInsets::needs_index, |w| {
            stream.visit(w)
        })
        .unwrap();
        prop_assert!(complete);
        prop_assert_eq!(stream.finish(), Some(n));
        let actual = captured.excerpts(query()).unwrap();
        prop_assert_eq!(
            serde_json::to_value(actual).unwrap(),
            serde_json::to_value(expected).unwrap()
        );
    }

    #[test]
    fn literal_matches_need_only_a_prefix_across_wrapping_styles_and_input_windows(
        pieces in prop::collection::vec(("[ab字Ω]{0,6}", 0..5u8, any::<bool>()), 1..28),
        needle in prop_oneof![
            "[ab字Ω]{1,7}",
            Just("aab".to_owned()),
            Just("字Ω字".to_owned())
        ],
    ) {
        let pattern =
            Pattern::new(&needle, false, false).unwrap_or_else(|e| panic!("{}", e.message));
        let mut runs = vec![String::new()];
        let mut search = Search::new(false);
        for (piece, mode, cut) in &pieces {
            if *mode == 0 {
                search.node(
                    Syntax::Block {
                        tag: "inset",
                        args: Some("Foot"),
                        is_begin_variant: true,
                    },
                    true,
                    &pattern,
                    false,
                );
                runs.push(String::new());
            }
            if *mode == 2 {
                search.node(
                    Syntax::Property {
                        key: "emph",
                        value: Some("on"),
                    },
                    true,
                    &pattern,
                    false,
                );
            }
            let accepted = *mode != 1;
            if accepted {
                runs.last_mut().unwrap().push_str(piece);
            }
            search.node(Syntax::Text(piece), accepted, &pattern, false);
            if *cut {
                search = search.save();
            }
        }
        let actual = search.finish(&pattern, false);
        prop_assert_eq!(actual, runs.iter().any(|run| run.contains(&needle)));
    }

    #[test]
    fn saved_excerpts_use_the_same_runs_lines_and_markers_as_the_full_tree(
        groups in prop::collection::vec(prop::collection::vec(0..17usize, 0..25), 1..14),
        needle in prop::sample::select(vec![
            "α", "β", "αβ", "\\", "β α", "[αβ]+", "^α", "β$", "🙂", ".",
        ]),
        word in any::<bool>(),
        regex in any::<bool>(),
        source_lines in any::<bool>(),
        capacity in 1..120usize,
    ) {
        use crate::address::build_query_index;
        use crate::cli::find::Paragraphs;
        let mut text = String::from("#LyX\n\\begin_document\n\\begin_body\n");
        let parts = [
            "α\n",
            "β\n",
            "αβ β α\n",
            "🙂\n",
            "\\series bold\n",
            "\\change_deleted 1 101\n",
            "\\change_inserted 2 202\n",
            "\\change_unchanged\n",
            "\\SpecialChar ldots\n",
            "\\backslash\n",
            "α\\SpecialChar LyX\n",
            "\n",
            "\\begin_inset Foot\n\\begin_layout Plain Layout\nαβ🙂\n\\end_layout\n\\end_inset\n",
            "\\begin_inset space ~\n\\end_inset\n",
            "\\begin_inset Quotes eld\n\\end_inset\n",
            "\\begin_inset Note Note\n\\begin_layout Plain Layout\nα\n\\end_layout\n\\end_inset\n",
            "\\begin_deeper\nβ\n\\end_deeper\n",
        ];
        for group in groups {
            text.push_str("\\begin_layout Standard\n");
            for i in group {
                text.push_str(parts[i]);
            }
            text.push_str("\\end_layout\n");
        }
        text.push_str("\\end_body\n\\end_document\n");
        let pattern = Pattern::new(needle, regex && needle != "\\", false)
            .unwrap_or_else(|e| panic!("{}", e.message));
        let query = || Query {
            pattern: &pattern,
            word,
            source_lines,
        };
        let doc = parse(&text, false).unwrap();
        let index = build_query_index(&doc, doc.root());
        let expected = serde_json::to_string(&Paragraphs {
            doc: &doc,
            index: &index,
            selected: None,
            query: query(),
        })
        .unwrap();
        let mut capture = Capture::default();
        let mut stream = WindowSearch::new(&pattern, word, None, Some(&mut capture)).unwrap();
        let complete = windows(
            text.as_bytes(),
            capacity,
            HiddenInsets::needs_index,
            |window| stream.visit(window),
        )
        .unwrap();
        prop_assert!(complete);
        prop_assert!(stream.finish().is_some());
        let actual = capture.excerpts(query()).unwrap();
        prop_assert_eq!(serde_json::to_string(&actual).unwrap(), expected);
    }
}
