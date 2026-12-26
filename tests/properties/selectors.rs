use lq::{NodeId, NodeKind, parse, query};
use proptest::prelude::*;
use std::collections::HashSet;

fn unique(nodes: impl IntoIterator<Item = NodeId>) -> Vec<NodeId> {
    let mut seen = HashSet::new();
    nodes.into_iter().filter(|n| seen.insert(*n)).collect()
}

proptest! {
    // DL104/105/119 and the repeated-anchor regression. The model enumerates
    // every occurrence before applying positions, then drops duplicate nodes.
    #[test]
    fn sibling_positions_count_overlapping_ranges_before_dedup(
        rows in prop::collection::vec((any::<bool>(), 0..4usize), 1..15),
        k in 0..150usize, step in 1..8usize, offset in -6..12i32,
    ) {
        let mut src = String::new();
        let mut anchors = Vec::new();
        let mut candidates = Vec::new();
        let mut boundary = Vec::new();
        for (i, &(heading, nested)) in rows.iter().enumerate() {
            let style = if heading { "Section" } else { "Standard" };
            src.push_str(&format!("\\begin_layout {style}\nrow {i}\n"));
            if heading { anchors.push(i); }
            candidates.push(i);
            if !heading && !anchors.is_empty() { boundary.push(candidates.len() - 1); }
            for _ in 0..nested {
                src.push_str("\\begin_inset Foot\n\\begin_layout Plain Layout\nnested\n\\end_layout\n\\end_inset\n");
                candidates.push(i);
                if !heading && !anchors.is_empty() { boundary.push(candidates.len() - 1); }
            }
            src.push_str("\\end_layout\n");
        }
        let doc = parse(&src, true).unwrap();
        let all = query(&doc, "layout").unwrap();
        prop_assert_eq!(all.len(), candidates.len());
        let mut expansion = Vec::new();
        for i in anchors {
            expansion.extend(candidates.iter().zip(&all)
                .filter_map(|(&j, &id)| (j > i).then_some(id)));
        }
        let select = |suffix: &str| query(&doc, &format!("layout[Section] ~ layout{suffix}")).unwrap();
        prop_assert_eq!(select(""), unique(expansion.iter().copied()));
        prop_assert_eq!(select(":last"), expansion.last().copied().into_iter().collect::<Vec<_>>());
        prop_assert_eq!(select(":first"), expansion.first().copied().into_iter().collect::<Vec<_>>());
        prop_assert_eq!(select(&format!(":nth-match({k})")),
            expansion.get(k.wrapping_sub(1)).copied().into_iter().collect::<Vec<_>>());
        let expected = (0..=expansion.len() + 10)
            .map(|n| n as i32 * step as i32 + offset)
            .filter_map(|i| expansion.get((i - 1) as usize).copied());
        prop_assert_eq!(select(&format!(":nth-match({step}n{offset:+})")), unique(expected));
        let descending = expansion.iter().enumerate().filter_map(|(i, &id)| {
            let index = i + 1;
            (index <= k && (k - index).is_multiple_of(step)).then_some(id)
        });
        prop_assert_eq!(select(&format!(":nth-match(-{step}n+{k})")), unique(descending));
        prop_assert_eq!(select(&format!(":nth-match({step}n{offset:+}):last")),
            expansion.iter().enumerate().rev().find_map(|(i, &id)| {
                let diff = (i + 1) as i32 - offset;
                (diff >= 0 && diff % step as i32 == 0).then_some(id)
            }).into_iter().collect::<Vec<_>>());
        let in_range = expansion.iter().copied().filter(|node| {
            let row = candidates[all.iter().position(|id| id == node).unwrap()];
            !rows[row].0
        });
        let span = ":until(layout[Section])";
        prop_assert_eq!(select(&format!("{span}:nth-match(odd):last")),
            in_range.clone().step_by(2).last().into_iter().collect::<Vec<_>>());
        prop_assert_eq!(select(&format!("{span}:nth-match(-{step}n+{k}):nth-match(even)")),
            unique(in_range.enumerate().filter_map(|(i, node)| {
                let ordinal = i + 1;
                (ordinal <= k && (k - ordinal).is_multiple_of(step)).then_some(node)
            }).skip(1).step_by(2)));
        let adjacent = expansion.iter().copied().filter(|node| {
            let i = all.iter().position(|id| id == node).unwrap();
            let row = candidates[i];
            row > 0 && candidates[i - 1] != row && rows[row - 1].0
        });
        prop_assert_eq!(select(&format!(":adjacent(layout[Section]):nth-match({step}n+1):last")),
            adjacent.step_by(step).last().into_iter().collect::<Vec<_>>());
        prop_assert_eq!(select(":nth-match(odd):nth-match(even):nth-match(2n+1):last"),
            expansion.iter().copied().step_by(2).skip(1).step_by(4).next_back().into_iter().collect::<Vec<_>>());
        prop_assert_eq!(select(":first:nth-match(2147483647n+1):nth-match(-2147483648n+1)"),
            expansion.first().copied().into_iter().collect::<Vec<_>>());
        prop_assert_eq!(select(":until(layout[Section])"),
            boundary.into_iter().map(|i| all[i]).collect::<Vec<_>>());
    }

    #[test]
    fn composed_filters_keep_the_original_order_even_when_the_stride_exceeds_the_document(
        size in 1..26usize, sibling in any::<bool>(),
        filters in prop::collection::vec((0..6u8, -6..7i32, -5..50i32), 1..8)
    ) {
        let doc = parse(&"\\begin_layout Standard\nx\n\\end_layout\n".repeat(size), true).unwrap();
        let nodes = query(&doc, "layout").unwrap();
        let mut expected = if sibling {
            (1..size).flat_map(|start| nodes[start..].iter().copied()).collect()
        } else { nodes };
        let mut selector = if sibling { "layout ~ layout" } else { "layout" }.to_owned();
        for (kind, a, b) in filters {
            match kind {
                0 => { selector.push_str(":first"); expected.truncate(1); }
                1 => { selector.push_str(":last"); expected = expected.last().copied().into_iter().collect(); }
                _ => {
                    let (a, b) = if kind == 2 { (0, b) } else if kind == 3 { (i32::MAX, 1) } else { (a,b) };
                    selector.push_str(&format!(":nth-match({a}n{b:+})"));
                    expected = expected.into_iter().enumerate().filter_map(|(index, node)| {
                        let diff = index as i64 + 1 - i64::from(b);
                        let keep = if a == 0 { diff == 0 } else {
                            diff % i64::from(a) == 0 && diff / i64::from(a) >= 0
                        };
                        keep.then_some(node)
                    }).collect();
                }
            }
        }
        prop_assert_eq!(query(&doc, &selector).unwrap(), unique(expected), "{}", selector);
    }

    #[test]
    fn paragraph_state_stays_local_and_inner_closers_restore_the_outer_region(
        runs in prop::collection::vec((0..3usize, any::<bool>(), 0..3usize), 1..18)
    ) {
        let markers = ["\\change_unchanged", "\\change_inserted 2 123", "\\change_deleted 1 456"];
        let mut expected = [Vec::new(), Vec::new(), Vec::new()];
        let mut bold = Vec::new();
        let mut src = String::new();
        for (i, &(outer, active, inner)) in runs.iter().enumerate() {
            let series = if active { "bold" } else { "default" };
            src.push_str(&format!("\\begin_layout Standard\npre{i}\n\\series {series}\n{}\nA{i}\n\\begin_inset Foot\nstatus open\n\\begin_layout Plain Layout\nB{i}\n{}\nC{i}\n\\change_unchanged\nD{i}\n\\end_layout\n\\end_inset\nE{i}\n\\end_layout\n", markers[outer], markers[inner]));
            expected[0].push(format!("pre{i}"));
            for label in ["A", "B", "C", "D", "E"] {
                let region = if label == "C" && inner != 0 { inner } else { outer };
                expected[region].push(format!("{label}{i}"));
                if active { bold.push(format!("{label}{i}")); }
            }
        }
        let doc = parse(&src, true).unwrap();
        let texts = |selector: &str| query(&doc, selector).unwrap().into_iter().map(|id| {
            let NodeKind::Text {text} = &doc.node(id).kind else { panic!("expected text") };
            text.clone()
        }).collect::<Vec<_>>();
        for (region, expected) in ["current","inserted","deleted"].iter().zip(expected) {
            prop_assert_eq!(texts(&format!("text:change({region})")), expected);
        }
        prop_assert_eq!(texts("text:property(series=bold)"), bold);
    }

    #[test]
    fn malformed_ordinals_and_bare_filters_never_become_broad_matches(
        n in 1..999, junk in "[!@_λA-Z][0-9]{0,3}",
    ) {
        let doc = parse("\\begin_layout Standard\ntext\n\\end_layout", true).unwrap();
        for selector in [
            format!("layout:nth-match({n}n+{junk})"),
            format!("layout:nth-match({n}{junk})"),
            format!(":contains({n})"), format!("layout:nth-child({n})")
        ] {
            prop_assert!(query(&doc, &selector).is_err(), "accepted {}", selector);
        }
    }
}
