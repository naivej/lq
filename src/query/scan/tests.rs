use super::*;
use crate::parser::parse;
use crate::query::query;
use proptest::prelude::*;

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
    let mut expected = query(&doc, selector)
        .unwrap()
        .into_iter()
        .map(|id| id.index() - 1)
        .collect::<Vec<_>>();
    let plan = FlatSelector::parse(selector, true).expect("single-part arms");
    let mut actual = Vec::new();
    plan.visit(text, |pos, _| actual.push(pos)).unwrap();
    expected.sort_unstable();
    actual.sort_unstable();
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
}
