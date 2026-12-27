use super::*;
use crate::annotated::Annotated;
use crate::parser::stream::windows;
use crate::query::ScanPlan;
use proptest::prelude::*;

fn excerpts(projection: &Projection) -> Vec<serde_json::Value> {
    let mut trees = Vec::new();
    projection.visit(|item| {
        let mut tree = TreeBuilder::new();
        let (doc, id, region) = match item {
            Item::Node(doc, id, region) => (doc, id, region),
            Item::Flat(root, children) => {
                let id = tree.push(0, root.line, root.kind);
                for child in children {
                    tree.push(1, child.line, child.kind);
                }
                (&tree.doc, id, TextRegion::Current)
            }
        };
        trees.push(serde_json::to_value(Annotated::node(doc, id, region, doc.line(id))).unwrap());
    });
    trees
}

proptest! {
    #[test]
    fn omitted_pages_never_join_subtrees_or_reset_a_change(
        page in 1..340usize,
        rows in prop::collection::vec(
            (
                0..5usize,
                any::<bool>(),
                0..3usize,
                0..3usize,
                any::<bool>(),
            ),
            1..11,
        ),
        selector in prop::sample::select(vec![
            "layout",
            "layout[Section]",
            "layout[Standard] inset[Foot] layout",
            "layout, inset, property",
            "text",
            "text:property(emph)",
            "property",
            "layout:change(inserted), inset[Note Note] layout",
            "inset[Foot]:not(:contains(needle)), layout:contains(needle)",
            "layout:contains(needle):not(inset[Foot]), layout[Plain]:note",
            "body:contains(needle), layout[Section]",
            "layout:nth-match(3n+1), inset:nth-match(-2n+4), property[emph]",
            "layout:property(emph):nth-match(odd):nth-match(2n)",
            "inset:nth-match(5n+2), layout[Section]:first",
            "body layout:nth-match(2n), inset:contains(needle)",
            "layout:nth-match(-2n+5), property:nth-match(3n+2)",
            "layout, text, inset, property, text:property(emph)",
            "text:change(inserted), inset[Foot] text, text, property",
            "layout[Section], text:nth-match(3n), text:property(emph)",
            "text:first, text:nth-match(odd), text:nth-match(-3n+23), text",
            "layout:nth-match(2n), inset[Foot], text:note",
        ]),
        crlf in any::<bool>(),
    ) {
        let mut text = String::from("#LyX\n\\begin_document\n\\begin_body\n");
        let markers = ["unchanged", "deleted 2 88", "inserted 3 91"];
        for (i, (depth, section, outer, inner, hit)) in rows.into_iter().enumerate() {
            let kind = if section { "Section" } else { "Standard" };
            let inset = if i % 3 == 1 { "Note Note" } else { "Foot" };
            text.push_str(&format!(
                "\\begin_layout {kind}\nprefix {i}\n\\change_{}\n\\emph on\n",
                markers[outer],
            ));
            for _ in 0..depth {
                text.push_str(&format!("\\begin_inset {inset}\nstatus open\n\\begin_layout Plain Layout\n\\change_{}\n",markers[inner]));
            }
            text.push_str(if hit { "nee\ndle\n" } else { "ordinary 字\n" });
            text.push_str(&"\\end_layout\n\\end_inset\n".repeat(depth));
            text.push_str("after\n\\change_unchanged\n\\end_layout\n\n");
        }
        text.push_str("\\end_body\n\\end_document\n");
        if crlf {
            text = text.replace('\n', "\r\n");
        }
        let plan = ScanPlan::parse(selector, false).unwrap();
        let mut reader = plan.reader().unwrap();
        let complete = windows(
            text.as_bytes(),
            page,
            |_| false,
            |window| reader.visit(window),
        )
        .unwrap();
        prop_assert!(complete);
        let (pages, members) = reader.finish().unwrap();
        let selected = plan.select(&text).unwrap().unwrap();
        let actual = Projection::new(pages, members);
        let expected = Projection::new(vec![ReadBatch::whole(text)], selected);
        prop_assert_eq!(actual.count(), expected.count());
        let rows = serde_json::to_value(actual.selected(true)).unwrap();
        prop_assert_eq!(
            &rows,
            &serde_json::to_value(expected.selected(true)).unwrap()
        );
        prop_assert_eq!(rows.as_array().unwrap(), &excerpts(&actual));
    }
}
