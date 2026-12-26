use super::*;
use proptest::prelude::*;

// DL78, DL85, DL120–122. Group by reviewer before adding markers.
// Neighboring insertions and deletions may share one final closer.
fn stream(doc: &Document, ids: &[NodeId]) -> Vec<String> {
    ids.iter()
        .map(|&id| match &doc.node(id).kind {
            NodeKind::Text { text } => text.clone(),
            NodeKind::Property { key, value } => {
                format!("\\{key} {}", value.as_deref().unwrap_or_default())
            }
            _ => unreachable!(),
        })
        .collect()
}

proptest! {
    #![proptest_config(crate::common::property_cases(256))]

    #[test]
    fn flattening_merges_every_repeated_insertion_and_preserves_shared_closers(
        groups in prop::collection::vec(
            (
                any::<bool>(),
                any::<bool>(),
                prop::collection::vec((1i64..4_000_000_000, "[a-zλ字]{1,6}"), 1..7),
            ),
            1..12,
        ),
    ) {
        let mut doc = Document::new();
        let mut ids = Vec::new();
        let mut expected = Vec::new();
        let last = groups.len() - 1;
        for (i, (deleted, separate, runs)) in groups.into_iter().enumerate() {
            let key = if deleted {
                "change_deleted"
            } else {
                "change_inserted"
            };
            let author = i % 3 + 1;
            if !deleted {
                let ts = runs.iter().map(|r| r.0).max().unwrap();
                expected.push(format!("\\{key} {author} {ts}"));
            }
            for (ts, word) in runs {
                let marker = format!("{author} {ts}");
                ids.push(mk_prop(&mut doc, key, Some(&marker)));
                ids.push(mk_prop(&mut doc, "emph", Some("on")));
                ids.push(mk_text(&mut doc, &word));
                if deleted {
                    expected.push(format!("\\{key} {marker}"));
                }
                expected.extend(["\\emph on".to_owned(), word]);
            }
            if separate || i == last {
                ids.push(mk_prop(&mut doc, "change_unchanged", None));
                expected.push("\\change_unchanged ".into());
            }
        }
        let original = stream(&doc, &ids);
        let output = flatten_nested_changes(&mut doc, &ids);
        prop_assert_eq!(stream(&doc, &ids), original);
        prop_assert_eq!(stream(&doc, &output), expected.clone());
        let twice = flatten_nested_changes(&mut doc, &output);
        prop_assert_eq!(stream(&doc, &twice), expected);
    }
}
