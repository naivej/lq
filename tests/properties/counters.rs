//! Shared numbering rules for the outline and Preview.
use super::*;

// Derived from LyX 2.5.1 linguistics.module. Official XHTML gives
// (1), (2), (3), (4) (a), (4) (b), (5) for its manual's first examples.
const EXAMPLES: &str = r#"\textclass article
\begin_local_layout
Format 111
Counter examplei
 LabelString "(\theequation)"
 StepOtherCounter equation
End
Counter subexamplei
 Within examplei
 LabelString "(\theequation) (\alph{subexamplei})"
End
Style Multi
 LatexType Environment
 LatexName covexample
 LabelType Static
 LabelCounter examplei
End
Style Consecutive
 CopyStyle Multi
 LatexType Item_Environment
 LabelType Enumerate
 LabelCounter example
 ResumeCounter true
End
Style Subexample
 CopyStyle Consecutive
 LabelCounter subexample
 StepParentCounter true
End
\end_local_layout
"#;

proptest! {
    #![proptest_config(crate::common::property_cases(12))]

    #[test]
    fn linked_counters_share_equation_numbers_across_examples_and_subexamples(
        sequence in prop::collection::vec(0..5usize, 2..22),
        disabled in any::<bool>(),
        forward in any::<bool>(),
    ) {
        let session = MutationSession::new();
        let mut header = EXAMPLES.to_string();
        if disabled {
            header = header.replace(
                "\\end_local_layout",
                "Counter examplei\n StepOtherCounter none\nEnd\n\\end_local_layout",
            );
        }
        let mut body = String::new();
        let mut refs = String::new();
        let mut expected = Vec::new();
        let mut visible = Vec::new();
        let mut equations = Vec::new();
        let mut count = 0;
        let mut previous = None;
        let mut sub = b'a';
        for (i, kind) in sequence.into_iter().chain([3, 0, 0, 1, 2, 2]).enumerate() {
            let first = previous != Some(kind);
            previous = Some(kind);
            if kind == 3 {
                count += 1;
                equations.push(count.to_string());
                body.push_str(&layout(
                    "Standard",
                    &inset("Formula", "\\begin{equation}\nx=y\n\\end{equation}\n"),
                ));
                continue;
            }
            if kind == 4 {
                body.push_str(&layout("Standard", "Break\n"));
                continue;
            }
            let style = ["Multi", "Consecutive", "Subexample"][kind];
            if first || kind == 1 {
                if !disabled {
                    count += 1;
                }
                sub = b'a';
            }
            let number = if kind == 2 {
                let shown = format!("({count}) ({})", sub as char);
                sub += 1;
                shown
            } else {
                format!("({count})")
            };
            let key = format!("lex:e{i}");
            body.push_str(&layout(style, &format!("Entry{i}\n{}", label(&key))));
            refs.push_str(&reference(&key));
            if first || kind != 0 {
                visible.push(number.clone());
            }
            expected.push(number);
        }
        let refs = layout("Standard", &refs);
        let source = if forward { refs + &body } else { body + &refs };
        let file = session.write_lyx("examples.lyx", &source, &header);
        let report = outline(&session, &file, &["label"]);
        let actual: Vec<_> = report["labels"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v["number"].as_str().unwrap())
            .collect();
        prop_assert_eq!(actual, expected.as_slice(), "{}", source);
        let preview = session.run(&["preview", file.to_str().unwrap()]);
        let html = preview["html"].as_str().unwrap();
        let nav = preview["navigate"]["equations"].as_array().unwrap();
        let numbers: Vec<_> = nav.iter().map(|v| v["number"].as_str().unwrap()).collect();
        prop_assert_eq!(numbers, equations);
        let links: Vec<_> = html
            .split("href=\"#lex_")
            .skip(1)
            .map(|v| v.split_once('>').unwrap().1.split_once("</a>").unwrap().0)
            .collect();
        prop_assert_eq!(links, expected, "{}", html);
        let painted: Vec<_> = html
            .split("class=\"layout-label\">")
            .skip(1)
            .map(|v| v.split_once("</span>").unwrap().0)
            .collect();
        prop_assert_eq!(painted, visible, "{}", html);
    }

    // A slow model walks each counter back to its root on every step.
    #[test]
    fn a_step_resets_descendants_and_preserves_unrelated_series(
        parents in prop::collection::vec(0..16usize, 1..17),
        steps in prop::collection::vec(0..20usize, 4..80),
    ) {
        let session = MutationSession::new();
        let mut header = String::from("\\textclass article\n\\begin_local_layout\nFormat 111\n");
        let mut paths = Vec::<Vec<usize>>::new();
        for (id, p) in parents.iter().enumerate() {
            header.push_str(&format!("Counter seq{id}\n"));
            let mut path = Vec::new();
            let parent = p % (id + 1);
            if parent != id {
                path.clone_from(&paths[parent]);
                header.push_str(&format!(" Within seq{parent}\n"));
            }
            path.push(id);
            paths.push(path);
            header.push_str(&format!("End\nStyle Entry{id}\n LatexType Command\n LabelType Static\n LabelCounter seq{id}\nEnd\n"));
        }
        header.push_str("\\end_local_layout\n");
        let mut values = vec![0; paths.len()];
        let mut expected = Vec::new();
        let mut body = String::new();
        for (i, step) in steps.into_iter().enumerate() {
            let id = step % paths.len();
            values[id] += 1;
            for (child, path) in paths.iter().enumerate() {
                if child != id && path.contains(&id) {
                    values[child] = 0;
                }
            }
            let numbers: Vec<_> = paths[id].iter().map(|&n| values[n].to_string()).collect();
            expected.push(numbers.join("."));
            body.push_str(&layout(&format!("Entry{id}"), &label(&format!("step:{i}"))));
        }
        let file = session.write_lyx("series.lyx", &body, &header);
        let report = outline(&session, &file, &["label"]);
        let actual: Vec<_> = report["labels"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v["number"].as_str().unwrap())
            .collect();
        prop_assert_eq!(actual, expected, "{}", header);
    }

    #[test]
    fn malformed_local_counters_leave_a_usable_outline(
        count in 15..65usize,
        kind in 0..4usize,
    ) {
        let session = MutationSession::new();
        let mut header = String::from("\\textclass article\n\\begin_local_layout\nFormat 111\n");
        for i in 0..count {
            let n = (i + 1) % count;
            let setting = match kind {
                0 => format!("Within seq{n}"),
                1 => format!("StepOtherCounter seq{n}"),
                2 => format!("LabelString \"\\the{{seq{n}}}\""),
                _ if n != 0 => format!("LabelString \"\\the{{seq{n}}}\\the{{seq{n}}}\""),
                _ => format!("LabelString \"\\arabic{{seq{i}}}\""),
            };
            header.push_str(&format!("Counter seq{i}\n {setting}\nEnd\n"));
        }
        header.push_str(
            "Style Entry\n LatexType Command\n LabelCounter seq0\nEnd\n\\end_local_layout\n",
        );
        let body = layout("Entry", &label("cyclic"))
            + &layout("Section", &("Good\n".to_string() + &label("next")));
        let file = session.write_lyx("cycle.lyx", &body, &header);
        let report = outline(&session, &file, &["label"]);
        prop_assert_eq!(
            &report["labels"][0]["number_reason"],
            "unsupported_counter",
            "{}",
            report
        );
        prop_assert_eq!(&report["labels"][1]["number"], "1");
    }

    // Synthetic/outline_audit/counters.lyx in official LyX 2.5.1
    // binds 2.1 inside the first footnote and 2 immediately outside it.
    // The table counter stays current after a longtable with no caption.
    #[test]
    fn local_notes_restore_the_parent_and_longtables_leave_their_counter_current(
        chapters in prop::collection::vec(prop::collection::vec(any::<bool>(), 1..8), 1..5),
        forward in any::<bool>(),
        named in any::<bool>(),
    ) {
        let session = MutationSession::new();
        let mut body = String::new();
        let mut keys = Vec::new();
        let mut numbers = Vec::new();
        let mut names = Vec::new();
        let mut mark = |number: String, name: String| {
            let key = format!("key:k{}", keys.len());
            let out = label(&key);
            keys.push(key);
            numbers.push(number);
            names.push(name);
            out
        };
        for (i, groups) in chapters.into_iter().enumerate() {
            let chapter = i + 1;
            let mut current = chapter.to_string();
            let mut title = format!("ChapterTitle{chapter}");
            body.push_str(&layout("Chapter", &format!("{title}\n")));
            let mut feet = 0;
            let mut tables = 0;
            for foot in groups.into_iter().chain([true, false, true]) {
                let mut text = String::from("Body\n");
                if foot {
                    feet += 1;
                    let inside = mark(format!("{chapter}.{feet}"), format!("Footnote {feet}"));
                    text.push_str(&inset(
                        "Foot",
                        &layout("Plain Layout", &format!("Aside\n{inside}")),
                    ));
                } else {
                    tables += 1;
                    current = format!("{chapter}.{tables}");
                    title = format!("Table {current}");
                    let inside = mark(current.clone(), title.clone());
                    let cell = inset("Text", &layout("Plain Layout", &format!("Data\n{inside}")));
                    let xml = format!(
                        "<lyxtabular version=\"3\" rows=\"1\" columns=\"1\">\n<features islongtable=\"true\">\n<column alignment=\"left\">\n<row>\n<cell>\n{cell}</cell>\n</row>\n</lyxtabular>\n"
                    );
                    text.push_str(&inset("Tabular", &xml));
                }
                text.push_str(&mark(current.clone(), title.clone()));
                body.push_str(&layout("Standard", &text));
            }
        }
        let mut refs = reference(&keys.join(","));
        if named {
            refs = refs.replace("LatexCommand ref", "LatexCommand nameref");
        }
        let refs = layout("Standard", &refs);
        let source = if forward { refs + &body } else { body + &refs };
        let file = session.write_lyx("targets.lyx", &source, "\\textclass book\n");
        let audit = outline(&session, &file, &["label"]);
        let actual: Vec<_> = audit["labels"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v["number"].as_str().unwrap())
            .collect();
        prop_assert_eq!(actual, numbers.as_slice());
        let preview = session.run(&["preview", file.to_str().unwrap()]);
        let html = preview["html"].as_str().unwrap();
        let shown: Vec<_> = html
            .split("href=\"#key_")
            .skip(1)
            .map(|s| s.split_once('>').unwrap().1.split_once("</a>").unwrap().0)
            .collect();
        prop_assert_eq!(shown, if named { names } else { numbers });
    }
}
