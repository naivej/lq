use super::*;
use crate::ast::{alloc_block, alloc_prop, alloc_text};
use proptest::prelude::*;

// Model the whole string and each byte's source separately. Include an
// empty line, skipped deletion or an inset in the middle of candidate hits.
type Located = (Range<usize>, (usize, usize), (usize, usize), bool);

fn locate(hit: TextMatch<'_>) -> Located {
    let source = |byte| {
        let (run, offset) = hit.locate(byte);
        (run.child_index, offset)
    };
    let first = source(hit.bytes.start);
    let last = source(hit.bytes.end - 1);
    (hit.bytes, first, last, hit.crossed_block)
}

fn hits(
    doc: &Document,
    owner: NodeId,
    deleted: bool,
    needle: &str,
    permitted: &[bool],
) -> Vec<Located> {
    let runs = text_runs(doc, owner, deleted, None, None);
    direct_text_matches(runs, needle, |hit| {
        (hit.crossed_block || hit.runs.iter().all(|run| permitted[run.child_index]))
            .then(|| locate(hit))
    })
    .collect()
}

proptest! {
    #[test]
    fn local_edits_find_every_eligible_span_at_original_utf8_offsets(
        parts in prop::collection::vec(
            (
                0..11u8,
                any::<bool>(),
                prop::sample::select(vec![
                    "", "a", "aa", "ab", "b", "aba", "β", "βa", "字", "🙂", "\\",
                ]),
            ),
            1..70,
        ),
        deleted in any::<bool>(),
        probe in prop::sample::select(vec![
            "a", "aa", "aaa", "aba", "ababa", "β", "aβ", "βa", "字", "🙂", "\\", "\\a",
        ]),
        slice in proptest::option::of((any::<usize>(), 1..10usize)),
    ) {
        let mut doc = Document::new();
        let owner = alloc_block(&mut doc, "layout", Some("Standard"));
        doc.push_child(doc.root(), owner);
        let mut text = String::new();
        let mut bytes = Vec::new();
        let mut allowed = Vec::new();
        let mut section = 0;
        let mut hidden = false;
        for (action, yes, word) in parts {
            let control = match action {
                0 => {
                    section += 1;
                    Some(alloc_block(&mut doc, "inset", Some("Foot")))
                }
                1 => {
                    hidden = true;
                    Some(alloc_prop(&mut doc, "change_deleted", Some("1 42")))
                }
                2 => {
                    hidden = false;
                    Some(alloc_prop(&mut doc, "change_unchanged", None))
                }
                3 => Some(alloc_prop(&mut doc, "emph", Some("on"))),
                _ => None,
            };
            if let Some(id) = control {
                doc.push_child(owner, id);
                allowed.push(true);
            }
            let id = if word == "\\" {
                alloc_prop(&mut doc, "backslash", None)
            } else {
                alloc_text(&mut doc, word)
            };
            doc.push_child(owner, id);
            let index = allowed.len();
            allowed.push(yes || (hidden && !deleted));
            if !hidden || deleted {
                text.push_str(word);
                bytes.extend((0..word.len()).map(|offset| (index, offset, section)));
            }
        }
        let needle = if let Some((at, length)) = slice
            && !text.is_empty()
        {
            let start = text.floor_char_boundary(at % text.len());
            &text[start..text.ceil_char_boundary((start + length).min(text.len()))]
        } else {
            probe
        };
        let mut expected = Vec::new();
        let mut pos = 0;
        while let Some(delta) = text[pos..].find(needle) {
            let start = pos + delta;
            let end = start + needle.len();
            let (a, x, sa) = bytes[start];
            let (b, y, sb) = bytes[end - 1];
            let crossed = sa != sb;
            // Only consider physical text runs. Skipped deletions and
            // directives do not participate in the scope check.
            let accepted = !crossed && (a..=b).all(|index| allowed[index]);
            if crossed || accepted {
                expected.push((start..end, (a, x), (b, y), crossed));
            }
            pos = if accepted {
                end
            } else {
                text.ceil_char_boundary(start + 1)
            };
        }
        prop_assert_eq!(hits(&doc, owner, deleted, needle, &allowed), expected);
    }
}
