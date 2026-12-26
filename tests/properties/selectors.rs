use lq::{NodeId, NodeKind, parse, query};
use proptest::prelude::*;
use std::collections::HashSet;

fn unique(nodes: impl IntoIterator<Item = NodeId>) -> Vec<NodeId> {
    let mut seen = HashSet::new();
    nodes.into_iter().filter(|n| seen.insert(*n)).collect()
}

proptest! {
    #![proptest_config(crate::common::property_cases(256))]

    #[test]
    fn nested_conditions_and_bounds_use_exactly_the_same_inherited_styles_as_direct_queries(
        rows in prop::collection::vec(
            (any::<bool>(), any::<bool>(), 0..3usize, any::<bool>()),
            2..24,
        ),
        key in prop::sample::select(vec![
            "family", "series", "color", "lang", "shape", "size", "emph",
        ]),
    ) {
        let mut src = String::from("\\begin_layout Standard\nAnchor\n\\end_layout\n");
        let mut has_match = Vec::new();
        let mut has_edited = Vec::new();
        for (outer, inner, region, formatted) in &rows {
            let setting = |active| if active { "Sans" } else { "default" };
            let marker = [
                "\\change_unchanged",
                "\\change_inserted 1 19",
                "\\change_deleted 2 88",
            ][*region];
            let extra = if *formatted {
                "\\noun on\n\\bar under\n"
            } else {
                ""
            };
            src.push_str(&format!(
                "\\begin_layout Section\n{extra}\\{key} {}\n{marker}\nTitle\n\\begin_inset Foot\nstatus open\n\
                 \\begin_layout Plain Layout\n\\{key} {}\nDetail\n\\end_layout\n\\end_inset\n\\change_unchanged\n\\end_layout\n",
                setting(*outer),setting(*inner)));
            has_match.push(*outer || *inner);
            has_edited.push((*outer || *inner) && *region == 1);
        }
        let doc = parse(&src, true).unwrap();
        let sections = query(&doc, "layout[Section]").unwrap();
        let select = |test: &dyn Fn(usize) -> bool| {
            sections
                .iter()
                .enumerate()
                .filter(|(i, _)| test(*i))
                .map(|(_, node)| *node)
                .collect::<Vec<_>>()
        };
        let inner = format!("text:property({key}=sANS):change(inserted)");
        prop_assert_eq!(
            query(&doc, &format!("layout[Section]:not({inner})")).unwrap(),
            select(&|i| !has_edited[i])
        );
        let heading = format!("layout[Section]:property({key})");
        prop_assert_eq!(query(&doc, &heading).unwrap(), select(&|i| has_match[i]));
        prop_assert_eq!(
            query(&doc, &format!("layout[Section]:adjacent({heading})")).unwrap(),
            select(&|i| i > 0 && has_match[i - 1])
        );
        prop_assert_eq!(
            query(
                &doc,
                &format!("layout[Standard] ~ layout[Section]:until({heading})")
            )
            .unwrap(),
            select(&|i| !has_match[..=i].iter().any(|&active| active))
        );
    }

    // DL104/105/119 and the repeated-anchor regression. The model enumerates
    // every occurrence before applying positions, then drops duplicate nodes.
    #[test]
    fn sibling_positions_count_overlapping_ranges_before_dedup(
        rows in prop::collection::vec((any::<bool>(), 0..4usize), 1..15),
        k in 0..150usize,
        step in 1..8usize,
        offset in -6..12i32,
    ) {
        let mut src = String::new();
        let mut anchors = Vec::new();
        let mut candidates = Vec::new();
        let mut boundary = Vec::new();
        for (i, &(heading, nested)) in rows.iter().enumerate() {
            let style = if heading { "Section" } else { "Standard" };
            src.push_str(&format!("\\begin_layout {style}\nrow {i}\n"));
            if heading {
                anchors.push(i);
            }
            candidates.push(i);
            if !heading && !anchors.is_empty() {
                boundary.push(candidates.len() - 1);
            }
            for _ in 0..nested {
                src.push_str("\\begin_inset Foot\n\\begin_layout Plain Layout\nnested\n\\end_layout\n\\end_inset\n");
                candidates.push(i);
                if !heading && !anchors.is_empty() {
                    boundary.push(candidates.len() - 1);
                }
            }
            src.push_str("\\end_layout\n");
        }
        let doc = parse(&src, true).unwrap();
        let all = query(&doc, "layout").unwrap();
        prop_assert_eq!(all.len(), candidates.len());
        let mut expansion = Vec::new();
        for i in anchors {
            expansion.extend(
                candidates
                    .iter()
                    .zip(&all)
                    .filter_map(|(&j, &id)| (j > i).then_some(id)),
            );
        }
        let select =
            |suffix: &str| query(&doc, &format!("layout[Section] ~ layout{suffix}")).unwrap();
        prop_assert_eq!(select(""), unique(expansion.iter().copied()));
        prop_assert_eq!(
            select(":last"),
            expansion.last().copied().into_iter().collect::<Vec<_>>()
        );
        prop_assert_eq!(
            select(":first"),
            expansion.first().copied().into_iter().collect::<Vec<_>>()
        );
        prop_assert_eq!(
            select(&format!(":nth-match({k})")),
            expansion
                .get(k.wrapping_sub(1))
                .copied()
                .into_iter()
                .collect::<Vec<_>>()
        );
        let expected = (0..=expansion.len() + 10)
            .map(|n| n as i32 * step as i32 + offset)
            .filter_map(|i| expansion.get((i - 1) as usize).copied());
        prop_assert_eq!(
            select(&format!(":nth-match({step}n{offset:+})")),
            unique(expected)
        );
        let descending = expansion.iter().enumerate().filter_map(|(i, &id)| {
            let index = i + 1;
            (index <= k && (k - index).is_multiple_of(step)).then_some(id)
        });
        prop_assert_eq!(
            select(&format!(":nth-match(-{step}n+{k})")),
            unique(descending)
        );
        prop_assert_eq!(
            select(&format!(":nth-match({step}n{offset:+}):last")),
            expansion
                .iter()
                .enumerate()
                .rev()
                .find_map(|(i, &id)| {
                    let diff = (i + 1) as i32 - offset;
                    (diff >= 0 && diff % step as i32 == 0).then_some(id)
                })
                .into_iter()
                .collect::<Vec<_>>()
        );
        let in_range = expansion.iter().copied().filter(|node| {
            let row = candidates[all.iter().position(|id| id == node).unwrap()];
            !rows[row].0
        });
        let span = ":until(layout[Section])";
        prop_assert_eq!(
            select(&format!("{span}:nth-match(odd):last")),
            in_range
                .clone()
                .step_by(2)
                .last()
                .into_iter()
                .collect::<Vec<_>>()
        );
        prop_assert_eq!(
            select(&format!("{span}:nth-match(-{step}n+{k}):nth-match(even)")),
            unique(
                in_range
                    .enumerate()
                    .filter_map(|(i, node)| {
                        let ordinal = i + 1;
                        (ordinal <= k && (k - ordinal).is_multiple_of(step)).then_some(node)
                    })
                    .skip(1)
                    .step_by(2)
            )
        );
        let adjacent = expansion.iter().copied().filter(|node| {
            let i = all.iter().position(|id| id == node).unwrap();
            let row = candidates[i];
            row > 0 && candidates[i - 1] != row && rows[row - 1].0
        });
        prop_assert_eq!(
            select(&format!(
                ":adjacent(layout[Section]):nth-match({step}n+1):last"
            )),
            adjacent
                .step_by(step)
                .last()
                .into_iter()
                .collect::<Vec<_>>()
        );
        prop_assert_eq!(
            select(":nth-match(odd):nth-match(even):nth-match(2n+1):last"),
            expansion
                .iter()
                .copied()
                .step_by(2)
                .skip(1)
                .step_by(4)
                .next_back()
                .into_iter()
                .collect::<Vec<_>>()
        );
        prop_assert_eq!(
            select(":first:nth-match(2147483647n+1):nth-match(-2147483648n+1)"),
            expansion.first().copied().into_iter().collect::<Vec<_>>()
        );
        prop_assert_eq!(
            select(":until(layout[Section])"),
            boundary.into_iter().map(|i| all[i]).collect::<Vec<_>>()
        );
    }

    #[test]
    fn later_positions_see_each_anchor_in_original_expansion_order(
        rows in prop::collection::vec((any::<bool>(), 0..4usize), 3..17),
        stride in 1..6usize,
        stop in 0..100usize,
        nth in 1..30usize,
        tail in any::<bool>(),
        another_range in any::<bool>(),
    ) {
        let mut src = String::new();
        let mut origin = Vec::new();
        let mut anchors = Vec::new();
        for (i, &(heading, nested)) in rows.iter().enumerate() {
            let kind = if heading { "Section" } else { "Standard" };
            src.push_str(&format!("\\begin_layout {kind}\nouter{i}\n"));
            if heading {
                anchors.push(i);
            }
            origin.push((i, None));
            if nested != 0 {
                src.push_str("\\begin_inset Foot\n");
                for j in 0..nested {
                    src.push_str(&format!(
                        "\\begin_layout Plain Layout\ninner{i}.{j}\n\\end_layout\n"
                    ));
                    origin.push((i, Some(j)));
                }
                src.push_str("\\end_inset\n");
            }
            src.push_str("\\end_layout\n");
        }
        let doc = parse(&src, true).unwrap();
        let nodes = query(&doc, "layout").unwrap();
        let mut candidates = Vec::new();
        for i in anchors {
            candidates.extend(
                origin
                    .iter()
                    .enumerate()
                    .filter_map(|(index, &(row, _))| (row > i).then_some(index)),
            );
        }
        let mut selector = "layout[Section] ~ layout".to_string();
        let formula = if tail {
            format!("-{stride}n+{stop}")
        } else {
            format!("{stride}n+1")
        };
        selector.push_str(&format!(":nth-match({formula})"));
        let mut next = Vec::new();
        for (i, index) in candidates.into_iter().enumerate() {
            if tail && (i + 1 > stop || !(stop - i - 1).is_multiple_of(stride))
                || !tail && i % stride != 0
            {
                continue;
            }
            let (row, inner) = origin[index];
            for (j, &(other, nested)) in origin.iter().enumerate() {
                let keep = if another_range {
                    match inner {
                        None => other > row,
                        Some(start) => other == row && nested.is_some_and(|p| p > start),
                    }
                } else {
                    inner.is_none() && other == row && nested.is_some()
                };
                if keep {
                    next.push(nodes[j]);
                }
            }
        }
        selector.push_str(if another_range {
            " ~ layout"
        } else {
            " layout"
        });
        for (suffix, want) in [
            (
                ":last".to_owned(),
                next.last().copied().into_iter().collect(),
            ),
            (
                ":first".to_owned(),
                next.first().copied().into_iter().collect(),
            ),
            (
                format!(":nth-match({nth})"),
                next.get(nth - 1).copied().into_iter().collect(),
            ),
            (
                format!(":nth-match(-{stride}n+{nth})"),
                unique(
                    next.iter()
                        .take(nth)
                        .enumerate()
                        .filter_map(|(i, &n)| (nth - i - 1).is_multiple_of(stride).then_some(n)),
                ),
            ),
            (
                ":nth-match(even):last".to_owned(),
                next.iter()
                    .skip(1)
                    .step_by(2)
                    .next_back()
                    .copied()
                    .into_iter()
                    .collect(),
            ),
            (
                ":first:nth-match(1):last".to_owned(),
                next.first().copied().into_iter().collect(),
            ),
        ] {
            let full = format!("{selector}{suffix}");
            prop_assert_eq!(query(&doc, &full).unwrap(), want, "{}", full);
        }
    }

    // An anchor can occur many times, with a different global position
    // on each visit. Enumerate every path on tiny trees as a reference.
    #[test]
    fn chained_ranges_count_paths_even_across_intermediate_filters(
        rows in prop::collection::vec((any::<bool>(), 0..4usize), 4..12),
        steps in prop::collection::vec((0..6u8, 0..10u8, 1..8usize, 1..16usize), 2..6),
        final_stride in 1..12usize,
        take_last in any::<bool>(),
    ) {
        let mut src = String::new();
        let mut origin = Vec::new();
        for (i, &(heading, count)) in rows.iter().enumerate() {
            let kind = if heading { "Section" } else { "Standard" };
            src.push_str(&format!("\\begin_layout {kind}\nouter{i}\n"));
            origin.push((i, None));
            if count > 0 {
                src.push_str("\\begin_inset Foot\n");
                for j in 0..count {
                    src.push_str(&format!(
                        "\\begin_layout Plain Layout\ninner{i}.{j}\n\\end_layout\n"
                    ));
                    origin.push((i, Some(j)));
                }
                src.push_str("\\end_inset\n");
            }
            src.push_str("\\end_layout\n");
        }
        let doc = parse(&src, true).unwrap();
        let nodes = query(&doc, "layout").unwrap();
        let mut hits = (0..nodes.len()).collect::<Vec<_>>();
        let mut selector = "layout".to_owned();
        for (kind, filter, step, stop) in steps {
            let sibling = kind != 0;
            selector.push_str(if sibling { " ~ layout" } else { " layout" });
            let mut expanded = Vec::new();
            for index in hits {
                let (row, inner) = origin[index];
                for (j, &(other, nested)) in origin.iter().enumerate() {
                    let keep = match (sibling, inner) {
                        (true, None) => other > row,
                        (true, Some(k)) => other == row && nested.is_some_and(|n| n > k),
                        (false, None) => other == row && nested.is_some(),
                        (false, Some(_)) => false,
                    };
                    if keep {
                        expanded.push(j);
                    }
                }
            }
            hits = expanded;
            let adjacent = |hits: &mut Vec<usize>| {
                hits.retain(|&j| {
                    let (row, inner) = origin[j];
                    inner.is_none() && row > 0 && rows[row - 1].0
                });
            };
            if filter == 4 {
                selector.push_str(":adjacent(layout[Section])");
                adjacent(&mut hits);
            }
            match filter {
                0 | 3 | 4 => {
                    selector.push_str(&format!(":nth-match({step}n+{stop})"));
                    hits = hits.into_iter().skip(stop - 1).step_by(step).collect();
                }
                1 => {
                    selector.push_str(&format!(":nth-match(-{step}n+{stop})"));
                    hits = hits
                        .into_iter()
                        .take(stop)
                        .enumerate()
                        .filter_map(|(i, id)| (stop - i - 1).is_multiple_of(step).then_some(id))
                        .collect();
                }
                2 => {
                    selector.push_str(":nth-match(even)");
                    hits = hits.into_iter().skip(1).step_by(2).collect();
                }
                _ => {}
            }
            if filter == 3 {
                selector.push_str(":adjacent(layout[Section])");
                adjacent(&mut hits);
            }
        }
        selector.push_str(&format!(":nth-match({final_stride}n+1)"));
        let mut result = hits.into_iter().step_by(final_stride).map(|i| nodes[i]);
        let want = if take_last {
            selector.push_str(":last");
            result.next_back().into_iter().collect()
        } else {
            unique(result)
        };
        prop_assert_eq!(query(&doc, &selector).unwrap(), want, "{}", selector);
    }

    #[test]
    fn composed_filters_keep_the_original_order_even_when_the_stride_exceeds_the_document(
        size in 1..26usize,
        sibling in any::<bool>(),
        filters in prop::collection::vec((0..6u8, -6..7i32, -5..50i32), 1..8),
    ) {
        let doc = parse(
            &"\\begin_layout Standard\nx\n\\end_layout\n".repeat(size),
            true,
        )
        .unwrap();
        let nodes = query(&doc, "layout").unwrap();
        let mut expected = if sibling {
            (1..size)
                .flat_map(|start| nodes[start..].iter().copied())
                .collect()
        } else {
            nodes
        };
        let mut selector = if sibling { "layout ~ layout" } else { "layout" }.to_owned();
        for (kind, a, b) in filters {
            match kind {
                0 => {
                    selector.push_str(":first");
                    expected.truncate(1);
                }
                1 => {
                    selector.push_str(":last");
                    expected = expected.last().copied().into_iter().collect();
                }
                _ => {
                    let (a, b) = if kind == 2 {
                        (0, b)
                    } else if kind == 3 {
                        (i32::MAX, 1)
                    } else {
                        (a, b)
                    };
                    selector.push_str(&format!(":nth-match({a}n{b:+})"));
                    expected = expected
                        .into_iter()
                        .enumerate()
                        .filter_map(|(index, node)| {
                            let diff = index as i64 + 1 - i64::from(b);
                            let keep = if a == 0 {
                                diff == 0
                            } else {
                                diff % i64::from(a) == 0 && diff / i64::from(a) >= 0
                            };
                            keep.then_some(node)
                        })
                        .collect();
                }
            }
        }
        prop_assert_eq!(
            query(&doc, &selector).unwrap(),
            unique(expected),
            "{}",
            selector
        );
    }

    #[test]
    fn paragraph_state_stays_local_and_inner_closers_restore_the_outer_region(
        runs in prop::collection::vec((0..3usize, any::<bool>(), 0..3usize), 1..18),
    ) {
        let markers = [
            "\\change_unchanged",
            "\\change_inserted 2 123",
            "\\change_deleted 1 456",
        ];
        let mut expected = [Vec::new(), Vec::new(), Vec::new()];
        let mut bold = Vec::new();
        let mut src = String::new();
        for (i, &(outer, active, inner)) in runs.iter().enumerate() {
            let series = if active { "bold" } else { "default" };
            src.push_str(&format!("\\begin_layout Standard\npre{i}\n\\series {series}\n{}\nA{i}\n\\begin_inset Foot\nstatus open\n\\begin_layout Plain Layout\nB{i}\n{}\nC{i}\n\\change_unchanged\nD{i}\n\\end_layout\n\\end_inset\nE{i}\n\\end_layout\n", markers[outer], markers[inner]));
            expected[0].push(format!("pre{i}"));
            for label in ["A", "B", "C", "D", "E"] {
                let region = if label == "C" && inner != 0 {
                    inner
                } else {
                    outer
                };
                expected[region].push(format!("{label}{i}"));
                if active {
                    bold.push(format!("{label}{i}"));
                }
            }
        }
        let doc = parse(&src, true).unwrap();
        let texts = |selector: &str| {
            query(&doc, selector)
                .unwrap()
                .into_iter()
                .map(|id| {
                    let NodeKind::Text { text } = &doc.node(id).kind else {
                        panic!("expected text")
                    };
                    text.clone()
                })
                .collect::<Vec<_>>()
        };
        for (region, expected) in ["current", "inserted", "deleted"].iter().zip(expected) {
            prop_assert_eq!(texts(&format!("text:change({region})")), expected);
        }
        prop_assert_eq!(texts("text:property(series=bold)"), bold);
    }

    #[test]
    fn malformed_ordinals_and_bare_filters_never_become_broad_matches(
        n in 1..999,
        junk in "[!@_λA-Z][0-9]{0,3}",
    ) {
        let doc = parse("\\begin_layout Standard\ntext\n\\end_layout", true).unwrap();
        for selector in [
            format!("layout:nth-match({n}n+{junk})"),
            format!("layout:nth-match({n}{junk})"),
            format!(":contains({n})"),
            format!("layout:nth-child({n})"),
        ] {
            prop_assert!(query(&doc, &selector).is_err(), "accepted {}", selector);
        }
    }

    // A change on an inset hides its whole subtree from one revision.
    // Switching twice can make a phrase visible to an inner layout but
    // absent from both revisions of an outer layout. :not(:contains)
    // checks each descendant independently, including its own revision.
    #[test]
    fn nested_prose_stays_in_one_revision_at_every_enclosing_boundary(
        layers in prop::collection::vec((0..3usize, any::<bool>()), 1..12),
        leaf in 0..3usize,
        word in "[éβ文𝄞a-z]{1,12}",
        absent in any::<bool>(),
    ) {
        let marker = [
            "\\change_unchanged",
            "\\change_inserted 1 42",
            "\\change_deleted 2 41",
        ];
        let mut src = String::from("\\begin_layout Root\n");
        let mut region = 0;
        let mut regions = vec![0];
        let mut visible = true;
        for (kind, hidden) in layers {
            let tag = if hidden { "Note Comment" } else { "Foot" };
            visible &= !hidden;
            if kind != 0 {
                region = kind;
            }
            src.push_str(&format!(
                "{}\n\\begin_inset {tag}\nstatus open\n\\begin_layout Plain Layout\n",
                marker[kind]
            ));
            regions.push(region);
        }
        src.push_str(&format!(
            "{}\nbegin\n\\backslash\n\\emph on\n{word}\n\\emph default\nend\n",
            marker[leaf]
        ));
        let finish = if leaf == 0 { region } else { leaf };
        src.push_str(&"\\end_layout\n\\end_inset\n".repeat(regions.len() - 1));
        src.push_str("\\end_layout\n");
        let doc = parse(&src, true).unwrap();
        let phrase = format!("begin\\{word}{}", if absent { "x" } else { "end" });
        let rows = query(&doc, "layout").unwrap();
        let in_revision = |i: usize| {
            [1usize, 2]
                .iter()
                .any(|&excluded| excluded != finish && !regions[i..].contains(&excluded))
        };
        let targets = |invert: bool| {
            rows.iter()
                .enumerate()
                .filter_map(|(i, &id)| {
                    let hit = |at| !absent && visible && in_revision(at);
                    let wanted = if invert {
                        !(i..rows.len()).any(hit)
                    } else {
                        hit(i)
                    };
                    wanted.then_some(id)
                })
                .collect::<Vec<_>>()
        };
        prop_assert_eq!(
            query(&doc, &format!("layout:contains('{phrase}')")).unwrap(),
            targets(false)
        );
        prop_assert_eq!(
            query(&doc, &format!("layout:not(:contains('{phrase}'))")).unwrap(),
            targets(true)
        );
        let hidden = query(&doc, &format!("inset[Note] layout:contains('{phrase}')")).unwrap();
        if !absent && !visible && in_revision(rows.len() - 1) {
            prop_assert!(hidden.contains(rows.last().unwrap()));
        }
    }

    #[test]
    fn contains_and_its_negation_partition_styled_original_and_current_prose(
        a in "[a-zéπ]{1,6}",
        b in "[A-Z中]{1,6}",
        bracket in prop::sample::select(vec!["(x)", ")(", "a)b)c", "[x,y]", "~ ,(:)"]),
        inserted_first in any::<bool>(),
        hidden in any::<bool>(),
        quote in prop::sample::select(vec!['\'', '"']),
    ) {
        let insert = format!("\\change_inserted 1 123\n+{a}\n");
        let delete = format!("\\change_deleted 2 456\n-{b}\n");
        let pair = if inserted_first {
            insert + &delete
        } else {
            delete + &insert
        };
        let inset = if hidden { "Note Note" } else { "Foot" };
        let raw = format!(
            "\\begin_layout Standard\nleft{bracket}\n\\emph on\n{pair}\\change_unchanged\nright\n\
            \\begin_inset {inset}\nstatus open\n\\begin_layout Plain Layout\nnested\n\\end_layout\n\\end_inset\n\
            end\n\\end_layout\n\\begin_layout Standard\noutside\n\\end_layout\n"
        );
        let doc = parse(&raw, true).unwrap();
        let rows = query(&doc, "layout[Standard]").unwrap();
        for (phrase, hit) in [
            (format!("left{bracket}+{a}right"), true),
            (format!("left{bracket}-{b}right"), true),
            (format!("+{a}-{b}"), false),
            (format!("-{b}+{a}"), false),
            ("rightend".to_owned(), false),
            ("rightnested".to_owned(), false),
            ("nested".to_owned(), !hidden),
        ] {
            let predicate = format!(":contains({quote}{phrase}{quote})");
            let matched = query(&doc, &format!("layout[Standard]{predicate}")).unwrap();
            let excluded = query(&doc, &format!("layout[Standard]:not({predicate})")).unwrap();
            let cut = usize::from(hit);
            prop_assert_eq!(&matched, &rows[..cut], "{}", predicate);
            prop_assert_eq!(&excluded, &rows[cut..], "{}", predicate);
            let adjacent = query(&doc, &format!("layout[Standard]:adjacent({predicate})")).unwrap();
            prop_assert_eq!(&adjacent, &rows[1..1 + cut]);
        }
    }

    #[test]
    fn note_visibility_is_per_arm_while_state_filters_keep_hidden_prose(
        kinds in prop::collection::vec(0..3usize, 1..19),
        ty in 0..2usize,
    ) {
        let mut raw = String::from("\\begin_layout Standard\n");
        let names = ["Note", "Comment", "Greyedout"];
        for (i, &n) in kinds.iter().enumerate() {
            raw.push_str(&format!(
                "\\begin_inset Note {}\nstatus open\n\\begin_layout Plain Layout\n\\series bold\n\\change_inserted 1 9\npiece{i}!\n\\change_unchanged\n\\end_layout\n\\end_inset\n",
                names[n]
            ));
        }
        raw.push_str("\\end_layout\n");
        let doc = parse(&raw, true).unwrap();
        let pieces = |sel: &str| {
            query(&doc, sel)
                .unwrap()
                .into_iter()
                .filter_map(|id| {
                    if let NodeKind::Text { text } = &doc.node(id).kind {
                        text.strip_prefix("piece")
                            .map(|v| v.trim_end_matches('!').parse::<usize>().unwrap())
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>()
        };
        let indices = |n| {
            kinds
                .iter()
                .enumerate()
                .filter_map(|(i, &k)| (k == n).then_some(i))
                .collect::<Vec<_>>()
        };
        let note = format!("text:note({})", names[ty]);
        prop_assert_eq!(pieces("text"), indices(2));
        prop_assert_eq!(pieces(&note), indices(ty));
        prop_assert_eq!(
            pieces(&format!("inset[Note {}] text", names[ty])),
            indices(ty)
        );
        prop_assert_eq!(
            pieces(&format!("text, {note}, text")),
            [indices(2), indices(ty)].concat()
        );
        prop_assert_eq!(
            pieces("text:change(inserted):property(series=bold)"),
            (0..kinds.len()).collect::<Vec<_>>()
        );
        prop_assert!(query(&doc, "layout:note(Greyedout)").is_err());
    }
}

proptest! {
    #![proptest_config(crate::common::property_cases(12))]

    // DL090/091/104. Invalid arguments are errors even in arms with
    // no possible matches. A later matching arm must not validate the edit.
    #[test]
    fn unmatched_subexpressions_cannot_hide_argument_errors(
        op in prop::sample::select(vec!["delete", "set"]),
        tracked in any::<bool>(),
        key in "unknown[a-z]{0,8}",
        n in 1..5usize,
    ) {
        use crate::common::{MutationSession, path_arg};
        let env = if tracked {
            MutationSession::tracked("Alice")
        } else {
            MutationSession::new()
        };
        let raw = "\\begin_layout Standard\nKeep me\n\\end_layout\n".repeat(n);
        let file = env.write_lyx("no-match.lyx", &raw, "\\textclass article\n");
        let before = std::fs::read(&file).unwrap();
        let bad = [
            format!("layout:not(inset[Foot]:property({key}))"),
            format!("layout, inset[Note]:change({key})"),
            format!("inset[Foot]:property(emph):change({key}), layout"),
            format!("layout:adjacent(inset[Note]:property({key})), layout"),
            format!("layout ~ layout:until(layout[Section]:change({key})),layout"),
            "layout:not(inset[Note]:contains(''))".to_owned(),
            "layout:not(text:contains(needle))".to_owned(),
            "layout:not(inset[Foot]:first)".to_owned(),
        ];
        for selector in bad {
            let mut args = vec![op, path_arg(&file), &selector];
            if op == "set" {
                args.push("overwritten");
            }
            let result = env.run(&args);
            prop_assert_eq!(
                &result["code"],
                "INVALID_SELECTOR",
                "{}: {}",
                selector,
                result
            );
            prop_assert_eq!(std::fs::read(&file).unwrap(), before.clone());
        }
    }

    #[test]
    fn incomplete_filters_or_ranges_never_broaden_a_mutation(
        gap in "[ \t]{0,4}",
        stem in prop::sample::select(vec!["layout", "layout[Standard]"]),
        tracked in any::<bool>(),
        op in prop::sample::select(vec!["delete", "set"]),
    ) {
        use crate::common::{MutationSession, path_arg};
        let env = if tracked {
            MutationSession::tracked("Alice")
        } else {
            MutationSession::new()
        };
        let raw = "\\begin_layout Standard\ntext\n\\end_layout\n".repeat(3);
        let file = env.write_lyx("guard.lyx", &raw, "\\textclass article\n");
        let before = std::fs::read(&file).unwrap();
        for selector in [
            format!("{stem}:contains"),
            format!("{stem}:contains({gap})"),
            format!("{stem}:first(unexpected)"),
            format!("{stem}:last(3)"),
            format!("{stem}{gap}~"),
            format!("~{gap}{stem}"),
            format!("{stem},{gap},inset[Foot]"),
            format!("{stem}:not(:contains({gap}))"),
            format!("{stem}, text:contains(x)"),
            format!("{stem}:until(layout[Section])"),
            format!("{stem}, text[args]"),
            format!("[Standard]{gap}"),
            "text[]".to_owned(),
            format!("{stem}:nth-match({gap})"),
        ] {
            let mut args = vec![op, path_arg(&file), &selector];
            if op == "set" {
                args.push("new");
            }
            let result = env.run(&args);
            prop_assert_eq!(
                &result["code"],
                "INVALID_SELECTOR",
                "{}: {}",
                selector,
                result
            );
            prop_assert_eq!(&std::fs::read(&file).unwrap(), &before);
        }
    }
}

fn combinations(n: usize, k: usize) -> u128 {
    (0..k).fold(1, |count, i| count * (n - i) as u128 / (i + 1) as u128)
}

proptest! {
    #![proptest_config(crate::common::property_cases(12))]

    // Counting paths in a flat list is choosing k increasing row indices.
    // Unrank just the requested combination, even above 2^64 occurrences.
    #[test]
    fn long_ranges_count_combinations_without_materializing_them(
        size in 2000..5000usize,
        hops in 5..9usize,
        stride in 2..2_147_483_647u128,
        from_end in any::<bool>(),
    ) {
        let doc = parse(
            &"\\begin_layout Standard\ntext\n\\end_layout\n".repeat(size),
            true,
        )
        .unwrap();
        let rows = query(&doc, "layout").unwrap();
        let mut selector = "layout".to_string() + &" ~ layout".repeat(hops);
        let total = combinations(size, hops + 1);
        let mut rank = if from_end {
            selector.push_str(&format!(":nth-match({stride}n+1):last"));
            (total - 1) / stride * stride
        } else {
            selector.push_str(&format!(":nth-match({stride})"));
            stride - 1
        };
        let mut next = 0;
        for remaining in (0..=hops).rev() {
            loop {
                let block = combinations(size - next - 1, remaining);
                next += 1;
                if rank < block {
                    break;
                }
                rank -= block;
            }
        }
        prop_assert_eq!(
            query(&doc, &selector).unwrap(),
            vec![rows[next - 1]],
            "{}",
            selector
        );

        // Even when the *total* is unrepresentable, the first few paths
        // of a bounded filter do not depend on it.
        let huge = "layout".to_owned() + &" ~ layout".repeat(20);
        prop_assert_eq!(
            query(&doc, &format!("{huge}:nth-match(3)")).unwrap(),
            vec![rows[22]]
        );
        prop_assert_eq!(
            query(&doc, &format!("{huge}:nth-match(-2n+5)")).unwrap(),
            vec![rows[20], rows[22], rows[24]]
        );
        prop_assert_eq!(
            query(&doc, &format!("{huge}:last")).unwrap(),
            vec![rows[size - 1]]
        );
    }
}
