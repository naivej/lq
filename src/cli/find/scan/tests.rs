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
        let mut blocks = scope.map(|raw| BlockScope::parse(raw).unwrap());
        let mut counter = Counter::new(&pattern, word, blocks.as_mut());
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
}
