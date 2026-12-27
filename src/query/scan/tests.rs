use super::*;
use crate::parser::parse;
use crate::query::query;
use proptest::prelude::*;
use std::collections::BTreeMap;

fn source(rows: Vec<(usize, usize, usize, bool, bool)>, selected: bool) -> String {
    let mut text = format!(
        "#LyX\n\\begin_document\n\\begin_header\n\\branch bar\n\\selected {}\n\\end_branch\n\\end_header\n\\begin_body\n",
        i32::from(selected),
    );
    let markers = ["unchanged", "inserted 1 71", "deleted 2 84"];
    let kinds = [
        "Foot",
        "Note Note",
        "Note Comment",
        "Note Greyedout",
        "Branch bar",
    ];
    for (kind, outer, inner, inverted, styled) in rows {
        let style = if styled { "\\emph on\n" } else { "" };
        let inversion = if inverted && kind == 4 {
            "inverted true\n"
        } else {
            ""
        };
        text.push_str(&format!(
            "\\begin_layout Standard\n{style}A\n\\change_{}\nΩ\n\\begin_inset {}\n{inversion}status open\n\
             \\begin_layout Plain Layout\nprefix\n\\change_{}\nword\n\\change_unchanged\n\\backslash\n\
             text\n\\emph default\nsuffix\n\\end_layout\n\\end_inset\nZ\n\\change_unchanged\n.\n\\end_layout\n",
            markers[outer], kinds[kind], markers[inner],
        ));
    }
    text.push_str("\\end_body\n\\end_document\n");
    text
}

// Parser ordinals correspond to the document arena after its synthetic root.
// Compare the full set of matching positions, even for count-only unions.
fn positions(text: &str, selector: &str) -> (Vec<usize>, Vec<usize>) {
    let doc = parse(text, false).unwrap();
    let nodes = query(&doc, selector).unwrap();
    let mut expected = Vec::new();
    let mut counts = BTreeMap::<String, usize>::new();
    for id in nodes {
        expected.push(id.index() - 1);
        *counts.entry(doc.kind(id).label().to_string()).or_default() += 1;
    }
    let plan = ScanPlan::parse(selector, true).expect("streamable selector arms");
    let mut actual = Vec::new();
    let selection = plan.select(text).unwrap().unwrap();
    let mut pos = 0;
    visit_document(text, |_, _, _| {
        if selection[0].contains(pos) {
            actual.push(pos);
        }
        pos += 1;
    })
    .unwrap();

    let tally = plan.counts(text).unwrap().unwrap().finish();
    assert_eq!(tally, counts, "{selector}");
    expected.sort_unstable();
    (expected, actual)
}

proptest! {
    #[test]
    fn nested_exclusions_preserve_descendants_note_permissions_and_inherited_state(
        rows in prop::collection::vec((0..5usize, 0..3usize, 0..3usize, any::<bool>(), any::<bool>()), 1..8),
        selected in any::<bool>(),
        filters in prop::collection::vec(
            (
                prop::sample::select(vec!["layout", "body", "inset", "inset[Note]", "inset[Branch bar]", "text", "property"]),
                prop::sample::select(vec![
                    ":not(inset[Foot])", ":not(text:property(emph))", ":not(layout:not(text))",
                    ":not(text)", ":not(property[emph]):not(inset[Note]):change(current)",
                    ":not(inset:not(text))", ":not(text:note)",
                    ":not(:property(emph):change(deleted))", ":not(:note(Note))",
                    ":note(Comment):not(inset)", ":not(:not(text)):property(emph=default)",
                ]),
            ), 1..5),
    ) {
        let text = source(rows, selected);
        let query = filters.into_iter().map(|(tag, filter)| format!("{tag}{filter}"))
            .collect::<Vec<_>>().join(", ");
        let (expected, actual) = positions(&text, &query);
        prop_assert_eq!(actual, expected, "{}", query);
    }

    #[test]
    fn phrases_respect_revision_boundaries_and_each_arms_own_visibility(
        rows in prop::collection::vec((0..5usize, 0..3usize, 0..3usize, any::<bool>(), any::<bool>()), 1..7),
        selected in any::<bool>(),
        filters in prop::collection::vec(
            (
                prop::sample::select(vec![
                    "layout", "layout[Plain]", "inset[Note]", "body", "inset[Branch bar]",
                    "inset[Note Comment]", "inset", "property", "layout:note",
                ]),
                prop::sample::select(vec![
                    "AΩ", "AZ", "ΩZ", "Z.", "word", "prefixword", "prefix\\text",
                    "word\\text", "textsuffix", "status open", "prefix", "inverted",
                ]),
                0..6u8,
            ), 1..5),
    ) {
        let text = source(rows, selected);
        let query = filters.into_iter().map(|(tag, phrase, test)| {
            let contains = format!(":contains('{phrase}')");
            match test {
                0 => format!("{tag}{contains}"),
                1 => format!("{tag}:not({contains})"),
                2 => format!("{tag}:not(inset[Note]{contains})"),
                3 => format!("{tag}:not(layout{contains}):not(inset[Foot])"),
                4 => format!("{tag}{contains}:contains('prefix'):property(emph)"),
                _ => format!("{tag}:change(inserted):not({contains}):not(text:property(emph))"),
            }
        }).collect::<Vec<_>>().join(", ");
        let (expected, actual) = positions(&text, &query);
        prop_assert_eq!(actual, expected, "{}", query);
    }

    #[test]
    fn fragmented_search_handles_overlapping_prefixes_and_multibyte_breaks(
        parts in prop::collection::vec(("[abΩ字🙂]{1,6}", 0..3usize), 1..16),
        needle in "[abΩ字🙂]{1,7}",
    ) {
        let mut text = String::from("#LyX\n\\begin_layout Standard\n");
        let mut accepted = String::new();
        let mut original = String::new();
        for (piece, kind) in parts {
            let marker = ["unchanged", "inserted 2 200", "deleted 1 100"][kind];
            text.push_str(&format!("\\change_{marker}\n{piece}\n"));
            if kind != 2 {
                accepted.push_str(&piece);
            }
            if kind != 1 {
                original.push_str(&piece);
            }
        }
        text.push_str("\\end_layout\n");
        let query = format!("layout:contains('{needle}')");
        let (expected, actual) = positions(&text, &query);
        prop_assert_eq!(actual.len(), usize::from(accepted.contains(&needle) || original.contains(&needle)));
        prop_assert_eq!(actual, expected, "{}", query);
    }

    // The closing event for a nested match arrives before its parent.
    // Apply the ordinal to each arm in opening order before deduplication.
    #[test]
    fn each_ordinal_counts_its_own_preorder_including_nested_matches(
        rows in prop::collection::vec(
            (
                0..5usize,
                0..3usize,
                0..3usize,
                any::<bool>(),
                any::<bool>(),
            ),
            1..13,
        ),
        selected in any::<bool>(),
        arms in prop::collection::vec(
            (
                prop::sample::select(vec![
                    "layout",
                    "layout[Standard]",
                    "layout:contains('word')",
                    "inset[Note]",
                    "property",
                    "text",
                    "text:change(inserted)",
                    "inset:note",
                    "layout:not(inset[Note])",
                    "layout:property(emph)",
                    "layout:not(:contains(prefix))",
                    "inset[Branch bar]",
                    "layout:change(deleted)",
                ]),
                prop::collection::vec(
                    prop::sample::select(vec![
                        ":first",
                        ":last",
                        ":nth-match(-3n+8)",
                        ":nth-match(even)",
                        ":nth-match(2n-3)",
                        ":nth-match(4n+3)",
                        ":nth-match(2147483647n+1)",
                        ":nth-match(9)",
                        ":nth-match(n)",
                        ":nth-match(odd)",
                        ":nth-match(-n+6)",
                    ]),
                    1..4,
                ),
            ),
            1..7,
        ),
        with_plain in any::<bool>(),
    ) {
        let text = source(rows, selected);
        let mut selector = arms
            .into_iter()
            .map(|(tag, filters)| format!("{tag}{}", filters.join("")))
            .collect::<Vec<_>>()
            .join(", ");
        if with_plain {
            selector.push_str(", layout[Plain], inset:change(deleted)");
        }
        let (expected, actual) = positions(&text, &selector);
        prop_assert_eq!(actual, expected, "{}", selector);
    }

    #[test]
    fn overlapping_unions_cross_word_and_filter_boundaries(
        padding in prop::sample::select(vec![
            0usize, 1, 60, 61, 62, 63, 64, 65, 124, 125, 126, 127, 128, 129,
        ]),
        arms in prop_oneof![1..12usize, Just(63), Just(64)],
        stride in 1..17usize,
        include_all in any::<bool>(),
    ) {
        let body = "w\n".repeat(padding);
        let text = format!(
            "#LyX\n\\begin_layout Standard\n{body}\\emph on\nx\n\\begin_inset Foot\n\
             \\begin_layout Plain Layout\n{body}y\n\\end_layout\n\\end_inset\nz\n\\end_layout\n",
        );
        let selector = (0..arms)
            .map(|i| {
                if i == 0 && include_all {
                    return "text".to_string();
                }
                let tag = ["text", "text:property(emph)", "layout", "property", "inset"][i % 5];
                format!("{tag}:nth-match({stride}n+{})", i + 1)
            })
            .collect::<Vec<_>>()
            .join(", ");
        let (expected, actual) = positions(&text, &selector);
        prop_assert_eq!(actual, expected, "{}", selector);
    }

    #[test]
    fn split_counts_preserve_open_properties_exclusions_and_both_revisions(
        rows in prop::collection::vec(
            (
                0..5usize,
                0..3usize,
                0..3usize,
                any::<bool>(),
                any::<bool>(),
            ),
            1..9,
        ),
        size in 1..155usize,
        selected in any::<bool>(),
        arms in prop::collection::vec(
            prop::sample::select(vec![
                "text",
                "text:property(emph)",
                "layout:change(deleted)",
                "inset",
                "inset[Note]:contains('prefixword')",
                "layout:not(text:property(emph))",
                "inset:not(layout:contains('word'))",
                "layout:contains('word\\text')",
                "layout:contains('Z.')",
                "body:contains('prefix\\text')",
                "property",
                "layout:note",
                "text:change(inserted)",
                "layout[Standard]",
                "inset[Foot]",
                "layout text",
                "document body layout:property(emph)",
                "inset[Note] layout text",
                "layout[Standard] inset[Foot] layout:contains('word')",
            ]),
            1..6,
        ),
    ) {
        let mut text = source(rows, selected);
        if !text.contains("Branch ") {
            text = text.replace("\\branch bar", "# no branch").replace("\\end_branch", "");
        }
        let selector = arms.join(", ");
        let doc = parse(&text, false).unwrap();
        let mut expected = BTreeMap::<String, usize>::new();
        for id in query(&doc, &selector).unwrap() {
            *expected
                .entry(doc.kind(id).label().to_string())
                .or_default() += 1;
        }
        let plan = ScanPlan::parse(&selector, true).unwrap();
        let mut counts = plan.counter();
        let indexed = plan.needs_visibility && text.contains("Branch ");
        let completed = crate::parser::stream::windows(
            text.as_bytes(),
            size,
            |chunk| plan.needs_visibility && HiddenInsets::needs_index(chunk),
            |window| counts.visit(window),
        ).unwrap();
        prop_assert_eq!(completed, !indexed);
        if completed {
            prop_assert_eq!(counts.finish(), Some(expected), "{}", selector);
        }
    }

    #[test]
    fn streamed_ordinals_share_opening_order_and_keep_each_labels_count(
        rows in prop::collection::vec(
            (
                0..4usize,
                0..3usize,
                0..3usize,
                any::<bool>(),
                any::<bool>(),
            ),
            1..10,
        ),
        size in 1..189usize,
        arms in prop::collection::vec(
            (
                prop::sample::select(vec![
                    "layout",
                    "inset",
                    "inset[Note]",
                    "text",
                    "text:property(emph)",
                    "property",
                    "body:not(layout:note)",
                    "layout:contains('prefix')",
                    "inset:change(deleted)",
                    "layout:note",
                    "body layout[Standard] text:change(inserted)",
                    "inset[Note] text",
                    "layout[Standard] inset:note",
                    "body layout[Plain] text:property(emph)",
                ]),
                prop::sample::select(vec![
                    ":first",
                    ":last",
                    ":nth-match(odd)",
                    ":nth-match(-2n+7)",
                    ":nth-match(2n+3):last",
                    ":nth-match(5):first",
                    ":nth-match(n)",
                    ":nth-match(99999)",
                ]),
            ),
            1..9,
        ),
        overlap in any::<bool>(),
    ) {
        let text = source(rows, false);
        let mut query = arms
            .into_iter()
            .map(|(tag, ps)| format!("{tag}{ps}"))
            .collect::<Vec<_>>()
            .join(", ");
        if overlap {
            query.push_str(", text:property(emph), inset[Note]");
        }
        let plan = ScanPlan::parse(&query, true).unwrap();
        let mut counter = plan.counter();
        let expected = plan.counts(&text).unwrap().unwrap().finish();
        let complete = crate::parser::stream::windows(
            text.as_bytes(),
            size,
            |_| false,
            |window| counter.visit(window),
        )
        .unwrap();
        prop_assert!(complete);
        prop_assert_eq!(counter.finish(), Some(expected), "{}", query);
    }

    #[test]
    fn diverse_labels_replay_without_wrapping_an_ordinal_to_another_name(
        distinct in prop::sample::select(vec![1usize, 2, 32, 254, 255, 256, 257, 258, 513]),
        shift in 0..513usize,
        stride in 1..17usize,
        size in 100..2500usize,
    ) {
        let mut text = String::from("#LyX\n");
        let mut expected = BTreeMap::<String, usize>::new();
        for i in 0..(distinct * 2) {
            let code = (i + shift) % distinct;
            text.push_str(&format!("\\begin_layout Code{code}\n#{i}\n\\end_layout\n"));
            if i % stride == 0 || i == distinct * 2 - 1 {
                *expected.entry(format!("layout[Code{code}]")).or_default() += 1;
            }
        }
        let query = format!("layout:nth-match({stride}n+1), layout:last");
        let plan = ScanPlan::parse(&query, true).unwrap();
        let mut counter = plan.counter();
        let completed = crate::parser::stream::windows(
            text.as_bytes(),
            size,
            |_| false,
            |window| counter.visit(window),
        )
        .unwrap();
        prop_assert!(completed);
        let fast = counter.finish();
        prop_assert_eq!(fast.is_some(), distinct <= 256);
        let actual = fast.unwrap_or_else(|| plan.counts(&text).unwrap().unwrap().finish());
        prop_assert_eq!(actual, expected);
    }

    #[test]
    fn single_reads_return_the_same_subtree_at_the_same_line_with_inherited_revision(
        rows in prop::collection::vec(
            (
                0..4usize,
                0..3usize,
                0..3usize,
                any::<bool>(),
                any::<bool>(),
            ),
            1..9,
        ),
        size in 1..650usize,
        tag in prop::sample::select(vec![
            "text",
            "text:property(emph)",
            "text:change(deleted)",
            "property",
            "inset",
            "inset[Foot]",
            "inset:note",
            "inset[Note]:contains('word')",
            "layout[Standard]",
            "layout",
            "layout:property(emph)",
            "layout:contains('word')",
            "layout:change(inserted)",
            "layout:note",
            "layout:not(inset[Note])",
            "body layout:property(emph)",
            "layout[Standard] text:change(deleted)",
            "inset[Foot] layout text",
            "inset[Note] text",
            "missing",
        ]),
        end in prop::sample::select(vec![
            ":first", ":last", ":nth-match(1)", ":nth-match(3)", ":nth-match(999)",
            ":nth-match(odd):last", ":nth-match(-2n+6):first", ":nth-match(3n):last",
            ":nth-match(2n+1):nth-match(3)", ":last:nth-match(2)", ":first:last",
        ]),
        newline in prop::sample::select(vec!["\n", "\r\n"]),
    ) {
        let text = source(rows, true).replace('\n', newline);
        let selector = format!("{tag}{end}");
        let ast = parse(&text, false).unwrap();
        let nodes = query(&ast, &selector).unwrap();
        let index = crate::traversal::TraversalIndex::regions(&ast);
        let plan = ScanPlan::parse(&selector, false).unwrap();
        let mut single = plan.single().expect("single result");
        let complete = crate::parser::stream::windows(
            text.as_bytes(),
            size,
            |_| false,
            |window| single.visit(window),
        )
        .unwrap();
        prop_assert!(complete);
        let Some((picked, region)) = single.finish().unwrap() else {
            prop_assert!(size < 550, "{} {}", size, selector);
            return Ok(());
        };
        let results = picked.children(picked.root());
        prop_assert_eq!(results.len(), nodes.len(), "{}", selector);
        if let Some(&expected) = nodes.first() {
            let actual = results[0];
            prop_assert_eq!(picked.line(actual), ast.line(expected));
            let original = index
                .get(&expected)
                .map_or(TextRegion::Current, crate::text_utils::traversal_region);
            prop_assert_eq!(region, original);
            let json = |doc: &crate::ast::Document, id| {
                serde_json::to_value(crate::annotated::Annotated::node(doc, id, region, None))
                    .unwrap()
            };
            prop_assert_eq!(json(&picked, actual), json(&ast, expected));
        }
    }

    #[test]
    fn a_decided_rank_survives_a_later_block_of_unbounded_length(
        bytes in 34..167usize,
        index in 1..8usize,
        n in 1..9usize,
    ) {
        let mut text = String::from("#LyX\n");
        for i in 1..=index + 5 {
            text.push_str(&format!(
                "\\begin_layout Standard\npicked {i}\n\\end_layout\n"
            ));
        }
        text.push_str("\\begin_layout Standard\n");
        text.push_str(&"word\n".repeat(bytes * n));
        text.push_str("\\end_layout\n");
        let plan = ScanPlan::parse(&format!("layout:nth-match({index})"), false).unwrap();
        let mut single = plan.single().unwrap();
        let complete =
            crate::parser::stream::windows(text.as_bytes(), bytes, |_| false, |w| single.visit(w))
                .unwrap();
        prop_assert!(complete);
        let (ast, _) = single.finish().unwrap().expect("earlier rank is fixed");
        let node = ast.children(ast.root())[0];
        prop_assert_eq!(ast.line(node), Some((2 + (index - 1) * 3) as u32));
    }

    #[test]
    fn saved_and_mutable_arenas_agree_on_edit_visibility_and_changes(
        rows in prop::collection::vec(
            (
                0..5usize,
                0..3usize,
                0..3usize,
                any::<bool>(),
                any::<bool>(),
            ),
            1..7,
        ),
        selected in any::<bool>(),
        plain in any::<bool>(),
        visible in any::<bool>(),
        prose in any::<bool>(),
        selector in prop::sample::select(vec![
            "layout",
            "layout[Standard]:last",
            "layout text",
            "text:change(current)",
            "text:change(deleted), layout",
            "layout:contains(word)",
            "inset[Note] text",
            "inset[Branch bar] layout",
            "layout:property(emph)",
            "inset:note(Comment)",
            "text",
        ]),
    ) {
        use crate::query::select_edits;
        use crate::text_utils::{NonOutputIndex, traversal_region};
        let mut rows = rows;
        if visible {
            for row in &mut rows {
                row.0 = if row.0 % 2 == 0 { 0 } else { 3 };
            }
        }
        let mut text = source(rows, selected);
        if plain {
            text = text
                .lines()
                .filter(|s| !s.starts_with("\\change_"))
                .collect::<Vec<_>>()
                .join("\n");
        }
        let mut library = parse(&text, false).unwrap();
        let mut saved = crate::parser::parse_saved(std::sync::Arc::new(text), false)
            .unwrap()
            .document;
        // Materializing and then editing nodes can introduce the first
        // marker or hidden block after parsing. Always revisit that tree.
        for step in 0..2 {
            if step == 1 {
                for doc in [&mut library, &mut saved] {
                    let inset = query(doc, "inset:first").unwrap()[0];
                    if let NodeKind::Block { args, .. } = &mut doc.node_mut(inset).kind {
                        *args = Some("Note Comment".into());
                    }
                    let layout = query(doc, "layout:first").unwrap()[0];
                    let mark = crate::ast::alloc_prop(doc, "change_deleted", Some("3 823"));
                    doc.children_mut(layout).insert(0, mark);
                }
            }
            let a = select_edits(&library, selector, prose, true).unwrap();
            let b = select_edits(&saved, selector, prose, true).unwrap();
            prop_assert_eq!(a.nodes, b.nodes);
            let left = NonOutputIndex::new(&library, library.root());
            let right = NonOutputIndex::new(&saved, saved.root());
            for i in 0..saved.node_count() {
                let id = crate::ast::NodeId::from_index(i);
                prop_assert!(left.enclosing(id).eq(right.enclosing(id)));
                prop_assert_eq!(
                    a.traversal
                        .get(&id)
                        .map_or(TextRegion::Current, traversal_region),
                    b.traversal
                        .get(&id)
                        .map_or(TextRegion::Current, traversal_region)
                );
            }
        }
    }

    #[test]
    fn saved_preorder_and_recursive_selection_agree_for_tag_collisions_and_rank_chains(
        rows in prop::collection::vec(
            (
                0..5usize,
                0..3usize,
                0..3usize,
                any::<bool>(),
                any::<bool>(),
            ),
            1..11,
        ),
        selected in any::<bool>(),
        parts in prop::collection::vec(
            (
                prop::sample::select(vec![
                    "layout",
                    "layout[Plain Layout]",
                    "inset[Foot]",
                    "text",
                    "property[text]",
                    "property",
                    "emph",
                    "layout:contains(word)",
                    "layout:not(inset[Foot])",
                    "text:property(emph)",
                    "inset:change(deleted)",
                ]),
                prop::collection::vec(
                    prop_oneof![
                        Just(":first".to_owned()),
                        Just(":last".to_owned()),
                        (-6i32..7, -5i32..18).prop_map(|(a, b)| format!(":nth-match({a}n{b:+})")),
                        (1..21usize).prop_map(|n| format!(":nth-match({n})"))
                    ],
                    0..6,
                ),
            ),
            1..5,
        ),
    ) {
        let text = source(rows, selected).replace(
            "prefix\n",
            "prefix\n\\text fake\n\\layout alternate\n\\inset fake\n",
        );
        let plain = parse(&text, false).unwrap();
        let saved = crate::parser::parse_saved(std::sync::Arc::new(text), false)
            .unwrap()
            .document;
        let selector = parts
            .into_iter()
            .map(|(name, ranks)| format!("{name}{}", ranks.concat()))
            .collect::<Vec<_>>()
            .join(", ");
        let groups = crate::query::parse_selector(&selector).unwrap();
        prop_assert_eq!(
            crate::query::select_groups(&saved, &groups),
            crate::query::select_groups(&plain, &groups),
            "{}",
            selector
        );
        prop_assert_eq!(
            query(&saved, &selector),
            query(&plain, &selector),
            "{}",
            selector
        );
    }

    #[test]
    fn ancestor_chains_follow_strict_paths_and_share_visibility_only_within_an_arm(
        rows in prop::collection::vec(
            (
                0..5usize,
                0..3usize,
                0..3usize,
                any::<bool>(),
                any::<bool>(),
            ),
            1..7,
        ),
        selected in any::<bool>(),
        arms in prop::collection::vec(
            (
                prop::sample::select(vec![
                    "body",
                    "document body",
                    "layout",
                    "layout layout",
                    "layout[Plain]",
                    "inset[Note]",
                    "body inset[Note Comment]",
                    "inset[Branch bar]",
                    "layout[Standard] inset",
                    "layout inset[Foot] layout",
                    "body body",
                    "text",
                    "property[emph]",
                    "unknown",
                ]),
                prop::sample::select(vec![
                    "text",
                    "layout",
                    "inset",
                    "text:change(inserted)",
                    "text:note",
                    "layout:contains('word')",
                    "inset:not(layout:contains('suffix'))",
                    "text:property(emph)",
                    "layout:not(text)",
                    "property[emph]",
                ]),
            ),
            1..7,
        ),
    ) {
        let text = source(rows, selected);
        let selector = arms
            .into_iter()
            .map(|(prefix, target)| format!("{prefix} {target}"))
            .collect::<Vec<_>>()
            .join(", ");
        let (expected, actual) = positions(&text, &selector);
        prop_assert_eq!(actual, expected, "{}", selector);
    }

    #[test]
    fn streaming_scopes_visit_the_same_blocks_as_subtree_unions(
        rows in prop::collection::vec(
            (
                0..5usize,
                0..3usize,
                0..3usize,
                any::<bool>(),
                any::<bool>(),
            ),
            1..7,
        ),
        selected in any::<bool>(),
        arms in prop::collection::vec(
            prop::sample::select(vec![
                "document",
                "body",
                "layout",
                "inset",
                "inset[Note]",
                "inset[Note Comment] layout",
                "inset[Note Note]",
                "inset[Branch] layout",
                "inset[Branch bar]",
                "layout:note",
                "body layout:note(Comment)",
                "layout[Plain]",
                "layout layout",
                "inset[Foot]",
                "body inset layout",
                "property[emph]",
                "layout text",
                "text:note",
                "inset:note(Note)",
                "layout:property(emph)",
                "layout:contains(prefix):not(inset[Foot])",
                "body layout:change(inserted):last",
                "inset[Branch] layout:property(emph):nth-match(odd)",
                "inset[Note] layout:contains(word):first",
                "inset[Note]:not(text:change(deleted))",
                "layout:note(Comment):contains(prefix)",
                "inset:note(Note):last",
                "body text:nth-match(3)",
                "property:change(current), layout:not(inset[Note]):nth-match(2n+3)",
            ]),
            1..7,
        ),
    ) {
        use crate::query::scoped_nodes;
        let text = source(rows, selected);
        let selector = arms.join(", ");
        let doc = parse(&text, false).unwrap();
        let visibility = crate::text_utils::NonOutputIndex::new(&doc, doc.root());
        let expected = scoped_nodes(&doc, &selector, &visibility).unwrap();
        let plan = ScanPlan::parse(&selector, true).unwrap();
        let hidden = HiddenInsets::scan(&text).unwrap();
        for _ in 0..2 {
            let mut scope = plan.scoped_blocks(&text).unwrap().unwrap();
            let mut index = 0;
            visit_document(&text, |depth, line, kind| {
                index += 1;
                let selected = scope.includes(depth,line,kind,&hidden);
                if matches!(kind, Syntax::Block { .. }) {
                    let id = crate::ast::NodeId::from_index(index);
                    assert_eq!(selected, expected.contains(id), "{selector} at line {line}");
                }
            })
            .unwrap();
        }
    }

    #[test]
    fn text_unions_assign_each_run_to_its_first_matching_arm_after_ranking(
        rows in prop::collection::vec(
            (
                0..5usize,
                0..3usize,
                0..3usize,
                any::<bool>(),
                any::<bool>(),
            ),
            1..8,
        ),
        active in any::<bool>(),
        arms in prop::collection::vec(
            prop::sample::select(vec![
                "layout",
                "property",
                "text:change(deleted)",
                "text:first",
                "text:nth-match(odd)",
                "inset[Foot] text",
                "layout[Plain] text:property(emph)",
                "text:change(inserted):nth-match(3n+1)",
                "layout[Plain]:last",
                "text:note",
                "inset[Note] layout",
                "layout:contains(word)",
                "layout[Standard] text:nth-match(-2n+7)",
                "text",
                "layout text",
                "property:first",
                "text:nth-match(2n+3):last",
            ]),
            1..9,
        ),
        insert_at in 0..12usize,
    ) {
        use crate::query::query_in_document_order;
        let mut parts = arms;
        parts.insert(insert_at.min(parts.len()), "text:change(current)");
        let raw = parts.join(", ");
        let text = source(rows, active);
        let doc = parse(&text, false).unwrap();
        let expected = query_in_document_order(&doc, &raw)
            .unwrap()
            .into_iter()
            .map(|id| id.index() - 1)
            .collect::<Vec<_>>();
        let plan = ScanPlan::parse(&raw, false).expect("mixed prose arms");
        let result = plan.select(&text).unwrap().expect("disjoint ranked paths");
        let actual = result
            .iter()
            .flat_map(|set| set.0.positions())
            .collect::<Vec<_>>();
        prop_assert_eq!(actual, expected, "{}", raw);
    }

    #[test]
    fn strict_descendant_ranks_use_the_same_ancestor_order_as_path_expansion(
        rows in prop::collection::vec(
            (
                0..5usize,
                0..3usize,
                0..3usize,
                any::<bool>(),
                any::<bool>(),
            ),
            1..9,
        ),
        selected in any::<bool>(),
        depth in 0..6usize,
        prefix in prop::collection::vec(
            prop::sample::select(vec![
                "body",
                "layout",
                "layout[Standard]",
                "layout",
                "layout:contains('word')",
                "inset",
                "inset[Note]",
                "layout:not(:note)",
                "inset[Foot]",
                "layout:property(emph)",
                "inset:change(inserted)",
                "property",
                "text",
            ]),
            1..5,
        ),
        end in prop::sample::select(vec![
            "text",
            "property[emph]",
            "layout",
            "inset",
            "layout:change(inserted)",
            "text:property(emph)",
            "inset:note",
            "layout:contains('suffix')",
            "emph",
        ]),
        rank in prop::sample::select(vec![
            "",
            ":last",
            ":first",
            ":last:first",
            ":last:nth-match(2)",
            ":first:nth-match(odd)",
            ":nth-match(3n+1):last",
        ]),
    ) {
        let nested = format!(
            "prefix\n\\text fake\n\\layout alternate\n\\inset fake\n{}word\n{}",
            "\\begin_inset Foot\nstatus open\n\\begin_layout Plain Layout\nbefore\n".repeat(depth),
            "\\end_layout\n\\end_inset\nafter\n".repeat(depth),
        );
        let source = source(rows, selected).replacen("prefix\n", &nested, 1);
        let plain = parse(&source, false).unwrap();
        let saved = crate::parser::parse_saved(std::sync::Arc::new(source), false)
            .unwrap()
            .document;
        let mut selectors = vec![
            format!("{} {end}{rank}", prefix.join(" ")),
            format!("{}text:last", "layout ".repeat(depth + 2)),
        ];
        for anchor in [
            "layout",
            "body layout",
            "layout inset",
            "inset layout",
            "layout layout",
        ] {
            selectors.push(format!("{anchor} {end}{rank}"));
        }
        let selector = selectors.join(", ");
        let groups = crate::query::parse_selector(&selector).unwrap();
        prop_assert_eq!(
            crate::query::select_groups(&saved, &groups),
            crate::query::select_groups(&plain, &groups),
            "{}",
            selector
        );
    }
}
