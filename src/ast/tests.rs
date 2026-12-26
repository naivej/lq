use super::*;
use crate::parser::{RecoveredParse, parse, parse_recovering, parse_saved};
use crate::serializer::serialize;
use proptest::prelude::*;
use std::sync::Arc;

#[test]
fn parsed_source_lines_preserve_structural_equality() {
    let mut original = Document::new();
    let node = alloc_text(&mut original, "Example");
    original.push_child(original.root(), node);

    let parsed = parse(&serialize(&original), true).unwrap();
    assert_eq!(original, parsed);
    assert_eq!(original.line(node), None);
    assert_eq!(parsed.line(node), Some(1));
}

fn compare(a: &Document, b: &Document) {
    assert_eq!(a, b);
    assert_eq!(a.source_depth, b.source_depth);
    assert_eq!(a.includes_children, b.includes_children);
    assert_eq!(serialize(a), serialize(b));
    for index in 0..a.node_count() {
        let id = NodeId::from_index(index);
        assert_eq!(a.view(id), b.view(id));
        assert_eq!(a.line(id), b.line(id));
    }
}

fn modify(doc: &mut Document, id: NodeId, op: u8, sequence: usize) {
    match op {
        0 => {
            // Calling the public read API first must not change a subsequent edit.
            assert_eq!(doc.node(id).view(), doc.view(id));
            doc.node_mut(id).children.reverse();
        }
        1 => doc.set_children(id, Vec::new()),
        2 => doc.set_kind(
            id,
            NodeKind::Text {
                text: format!("edit {sequence}"),
            },
        ),
        3 => {
            let mark = alloc_prop(doc, "emph", Some("on"));
            doc.push_child(id, mark);
        }
        _ => {
            let len = doc.node_count();
            let copy = doc.clone_subtree(id);
            assert!(doc.same_subtree(id, copy));
            doc.discard_appended_nodes(len);
        }
    }
}

proptest! {
    #[test]
    fn saved_input_and_editable_parsing_agree_on_syntax_lines_and_recovery(
        fragments in prop::collection::vec(
            prop::sample::select(vec![
                "",
                "    ",
                "字🙂",
                " α \r",
                "\\!",
                "\\empty ",
                "\\empty",
                "\\key\t  value",
                "\\unknown\u{3000}選択",
                "\\begin_layout Standard\n\\end_layout",
                "\\begin_inset CommandInset include\nfilename \"x.lyx\"\n\\end_inset",
                "\\begin_preamble\n\\begin_layout Plain Layout\n\\end_preamble",
                "\\begin_inset ERT\n\\end_layout\n\\end_inset",
                "\\begin_inset Formula\nx\n\\end_inset",
                "\\modules\nabc\n\\end_modules",
                "\\branch X\n\\selected 1\n\\end_branch",
                "\\index  \n\\end_index",
            ]),
            0..45,
        ),
        depth in 0..12usize,
        closes in 0..14usize,
        terminator in prop::sample::select(vec![
            "",
            "\\end_document",
            "\\end_body\n\\end_document",
            "\\end_inset\n\\end_document",
        ]),
        extra in 0..4usize,
        header in any::<bool>(),
        recover in any::<bool>(),
        crlf in any::<bool>(),
    ) {
        let source = format!(
            "{}\\lyxformat 643\n\\begin_document\n\\begin_body\n{}{}\n{}{}{}",
            if header { "#LyX\n" } else { "" },
            "\\begin_deeper\n".repeat(depth),
            fragments.join("\n"),
            "\\end_deeper\n".repeat(closes),
            terminator,
            "\n".repeat(extra)
        );
        let source = Arc::new(if crlf {
            source.replace('\n', "\r\n")
        } else {
            source
        });
        let expected = parse(&source, false)
            .map(|document| RecoveredParse {
                document,
                notes: vec![],
            })
            .or_else(|err| {
                if recover {
                    parse_recovering(&source)
                } else {
                    Err(err)
                }
            });
        let result = parse_saved(Arc::clone(&source), recover);
        match (expected, result) {
            (Ok(a), Ok(b)) => {
                compare(&a.document, &b.document);
                prop_assert_eq!(a.notes, b.notes);
                for i in 0..a.document.node_count() {
                    let id = NodeId::from_index(i);
                    prop_assert_eq!(a.document.node(id), b.document.node(id));
                }
            }
            (Err(a), Err(b)) => prop_assert_eq!(a, b),
            (a, b) => prop_assert!(false, "parser mismatch {a:?} / {b:?}"),
        }
    }

    #[test]
    fn checkpoints_survive_mixed_writes_clones_and_discarded_nodes(
        paragraphs in 1..20usize,
        edits in prop::collection::vec((any::<u8>(), 0..5u8), 1..55),
        initial_read in any::<bool>(),
    ) {
        let body = "\\begin_layout Standard\nhello\n\\emph on\n世界\n\\end_layout\n";
        let text = format!(
            "#LyX\n\\begin_document\n\\begin_body\n{}\\end_body\n\\end_document\n",
            body.repeat(paragraphs)
        );
        let mut owned = parse(&text, false).unwrap();
        let mut saved = parse_saved(Arc::new(text), false).unwrap().document;
        compare(&owned, &saved);
        prop_assert!(
            matches!(&saved.arena, Arena::Saved(source) if source.clean()),
            "reading and serializing copied the original document"
        );
        if initial_read {
            prop_assert_eq!(owned.node(owned.root()), saved.node(saved.root()));
        }
        for batch in edits.chunks(edits.len().div_ceil(2)) {
            let before = owned.clone();
            saved.begin_edit();
            for (n, &(index, op)) in batch.iter().enumerate() {
                let id = NodeId::from_index(usize::from(index) % owned.node_count());
                modify(&mut owned, id, op, n);
                modify(&mut saved, id, op, n);
                compare(&owned, &saved);
            }
            for index in 0..before.node_count() {
                let id = NodeId::from_index(index);
                prop_assert_eq!(saved.before_edit(id), before.view(id));
            }
            saved.finish_edit();
            compare(&owned, &saved.clone());
        }
    }

    #[test]
    fn discarded_batches_release_new_content_before_ids_are_reused(
        payloads in prop::collection::vec(
            ("[a-zA-Z]{1,9}", prop::option::of("[a-z 字é🙂]{0,40}")),
            1..90,
        ),
        keep in any::<u8>(),
        read_back in any::<bool>(),
    ) {
        let text = "#LyX\n\\lyxformat 643\n";
        let mut expected = parse(text, false).unwrap();
        let mut actual = parse_saved(Arc::new(text.to_owned()), false)
            .unwrap()
            .document;
        let initial = actual.node_count();
        let keep = usize::from(keep) % (payloads.len() + 1);
        for (i, (key, arg)) in payloads.iter().enumerate() {
            let kind = match i % 4 {
                0 => NodeKind::Property {
                    key: key.clone(),
                    value: arg.clone(),
                },
                1 => NodeKind::Text {
                    text: arg.clone().unwrap_or_default(),
                },
                2 => NodeKind::Block {
                    tag: key.clone(),
                    args: arg.clone(),
                    is_begin_variant: i % 8 == 2,
                },
                _ => NodeKind::Document,
            };
            let id = actual.alloc(kind.clone());
            prop_assert_eq!(expected.alloc(kind), id);
            if i < keep {
                expected.push_child(expected.root(), id);
                actual.push_child(actual.root(), id);
            } else if read_back {
                actual.node_mut(id).children.push(NodeId::from_index(1));
            }
        }
        actual.discard_appended_nodes(initial + keep);
        expected.discard_appended_nodes(initial + keep);
        for i in keep..payloads.len() {
            let value = format!("replacement {i}");
            prop_assert_eq!(
                alloc_text(&mut actual, &value),
                alloc_text(&mut expected, &value)
            );
        }
        compare(&actual, &expected);
        for index in 0..actual.node_count() {
            let id = NodeId::from_index(index);
            prop_assert_eq!(actual.node(id), expected.node(id));
        }
    }

    #[test]
    fn sparse_edits_across_page_boundaries_do_not_materialize_other_nodes(
        at in 1..2048usize,
        append in 1..560usize,
        keep in 0..270usize,
    ) {
        let source = "#LyX\n".to_owned() + &"saved\n".repeat(2048);
        let mut doc = parse_saved(Arc::new(source), false).unwrap().document;
        let id = NodeId::from_index(at + 1);
        doc.begin_edit();
        doc.set_kind(
            id,
            NodeKind::Text {
                text: "changed".into(),
            },
        );
        prop_assert_eq!(doc.before_edit(id).kind, Syntax::Text("saved"));
        prop_assert_eq!(doc.kind(id), Syntax::Text("changed"));
        let Arena::Saved(tree) = &doc.arena else {
            unreachable!()
        };
        prop_assert_eq!(tree.touched_pages(), 1);
        let start = doc.node_count();
        for _ in 0..append {
            let added = alloc_text(&mut doc, "old");
            doc.node_mut(added).kind = NodeKind::Document;
        }
        let checkpoint = start + keep.min(append);
        doc.discard_appended_nodes(checkpoint);
        for index in checkpoint..start + append {
            let added = alloc_text(&mut doc, "new");
            prop_assert_eq!(added.index(), index);
            prop_assert_eq!(doc.kind(added), Syntax::Text("new"));
        }
        for index in start..checkpoint {
            prop_assert_eq!(doc.kind(NodeId::from_index(index)), Syntax::Document);
        }
    }

    #[test]
    fn rewriting_children_preserves_source_fields_across_inspection_and_rollback(
        count in 1..118usize,
        read_first in any::<bool>(),
        keep_text in any::<bool>(),
    ) {
        let paragraph = "\\begin_layout Standard\nλ\n\\emph on\ntext\n\\end_layout\n";
        let text = format!(
            "#LyX\n\\begin_document\n\\begin_body\n{}\\end_body\n\\end_document\n",
            paragraph.repeat(count)
        );
        let mut doc = parse_saved(Arc::new(text), false).unwrap().document;
        let before = doc.clone();
        let layouts = (0..doc.node_count())
            .map(NodeId::from_index)
            .filter(|id| matches!(doc.kind(*id), Syntax::Block { tag: "layout", .. }))
            .collect::<Vec<_>>();
        prop_assert_eq!(layouts.len(), count);
        doc.begin_edit();
        for &id in &layouts {
            let inserted = alloc_text(&mut doc, "new");
            let mut children = vec![inserted];
            if keep_text {
                children.extend_from_slice(before.children(id));
            }
            if id.index() % 3 == 0 {
                *doc.children_mut(id) = children;
            } else {
                doc.set_children(id, children);
            }
            prop_assert_eq!(doc.before_edit(id), before.view(id));
            prop_assert_eq!(doc.kind(id), before.kind(id));
            prop_assert_eq!(doc.children(id)[0], inserted);
        }
        let Arena::Saved(source) = &doc.arena else {
            unreachable!()
        };
        prop_assert_eq!(source.materialized_nodes(), 0);
        doc.finish_edit();
        let edited = doc.clone();
        doc.begin_edit();
        for &id in &layouts {
            if read_first {
                prop_assert_eq!(doc.node(id).view(), edited.view(id));
            }
            doc.set_children(id, vec![]);
            prop_assert_eq!(doc.before_edit(id), edited.view(id));
            prop_assert!(doc.node(id).children.is_empty());
            doc.set_children(id, before.children(id).to_vec());
            prop_assert_eq!(doc.view(id), before.view(id));
            prop_assert_eq!(doc.node(id).view(), before.view(id));
        }
        doc.finish_edit();
        prop_assert_eq!(serialize(&doc), serialize(&before));
    }
}
