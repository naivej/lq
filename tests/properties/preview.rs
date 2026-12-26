use crate::common::WorkDir;
use lq::{LivePreviewResponse, build_live_response, parse, query, validate_live_response};
use proptest::prelude::*;
use std::collections::HashSet;
use std::fs;

fn preview(header: &str, body: &str) -> (lq::Document, LivePreviewResponse) {
    let work = WorkDir::new();
    fs::write(
        work.path().join("article.layout"),
        "Style Standard\n  Align Block\nEnd\n",
    )
    .unwrap();
    let input = format!(
        "#LyX\n\\lyxformat 643\n\\begin_document\n\\begin_header\n\\textclass article\n{header}\\end_header\n\\begin_body\n{body}\\end_body\n\\end_document\n"
    );
    let doc = parse(&input, false).unwrap();
    let result = build_live_response(
        &work.path().join("paper.lyx"),
        &doc,
        &input,
        None,
        Some(work.path()),
        Some(&lq::hash_text(&input)),
    )
    .unwrap();
    (doc, result.response)
}

proptest! {
    #![proptest_config(crate::common::property_cases(32))]

    #[test]
    fn list_lookahead_never_consumes_tokens_or_changes(
        runs in prop::collection::vec((0..3usize, any::<bool>(), any::<bool>()), 1..14),
    ) {
        let mut body = String::new();
        for (i, &(layout, delete, gap)) in runs.iter().enumerate() {
            let style = ["Itemize", "Enumerate", "Description"][layout];
            let kind = if delete { "deleted" } else { "inserted" };
            body.push_str(&format!(
                "\\begin_layout {style}\nTerm{i} definition\n\\end_layout\n"
            ));
            if gap {
                body.push_str("\\begin_layout Standard\n\\end_layout\n");
            }
            body.push_str(&format!("\\begin_layout Standard\n\\change_{kind} 17 {i}\nword{i}\n\\change_unchanged\n\\begin_inset Formula $x_{i}$\n\\end_inset\n\\end_layout\n"));
        }
        let (doc, render) = preview("\\author 17 \"Test Reader\"\n", &body);
        prop_assert_eq!(render.changes.len(), runs.len());
        let mut ids = HashSet::new();
        for token in &render.tokens {
            prop_assert!(ids.insert(&token.id));
            prop_assert!(
                render.html.contains(&format!("data-ref=\"{}\"", token.id)),
                "missing {}",
                token.id
            );
            let selected = query(&doc, &token.bundle.selector).unwrap();
            prop_assert_eq!(selected.len(), 1, "{}", token.bundle.selector);
        }
        for (index, change) in render.changes.iter().enumerate() {
            prop_assert_eq!(change.ordinal as usize, index + 1);
            prop_assert_eq!(&change.snippet, &format!("word{index}"));
            prop_assert!(ids.contains(&change.anchor_id));
        }
        validate_live_response(&serde_json::to_value(&render).unwrap()).unwrap();
    }

    #[test]
    fn navigation_uses_master_lines_even_for_repeated_or_formatted_titles(
        gaps in prop::collection::vec(0usize..8, 1..12),
    ) {
        let mut body = String::new();
        for (i, gap) in gaps.iter().enumerate() {
            body.push_str(&"\\begin_layout Standard\nSame heading\n\\end_layout\n".repeat(*gap));
            body.push_str("\\begin_layout Section\nSame \n\\series bold\nheading\n\\end_layout\n");
            body.push_str(&format!("\\begin_layout Standard\n\\begin_inset CommandInset label\nLatexCommand label\nname \"label-{i}\"\n\\end_inset\n\\end_layout\n"));
        }
        let (_, response) = preview("", &body);
        let saved = format!(
            "#LyX\n\\lyxformat 643\n\\begin_document\n\\begin_header\n\\textclass article\n\\end_header\n\\begin_body\n{body}"
        );
        let rows: Vec<_> = saved.lines().collect();
        let value = serde_json::to_value(response).unwrap();
        let headings = value["outline"].as_array().unwrap();
        let labels = value["navigate"]["labels"].as_array().unwrap();
        prop_assert_eq!(headings.len(), gaps.len());
        prop_assert_eq!(labels.len(), gaps.len());
        for (heading, (index, _)) in headings.iter().zip(
            rows.iter()
                .enumerate()
                .filter(|(_, text)| **text == "\\begin_layout Section"),
        ) {
            prop_assert_eq!(&heading["line"], &serde_json::json!(index));
        }
        for label in labels {
            let line = label["line"].as_u64().unwrap() as usize;
            prop_assert_eq!(rows[line], "\\begin_inset CommandInset label");
            prop_assert!(rows[line + 2].contains(label["name"].as_str().unwrap()));
        }
    }

    // LyX 2.5.0 batch LaTeX export preserved the escaped single brace in
    // \markleftedge, the commented redefinition and the next \marker.
    #[test]
    fn preamble_comments_and_escaped_braces_keep_later_macros_visible(
        left in any::<bool>(),
        text in "[a-z]{1,8}",
        repeat in 1..7usize,
    ) {
        let edge = if left { "\\{" } else { "\\}" };
        let header = format!(
            "\\begin_preamble\n% leading\n\\newcommand{{\\markleftedge}}[1]{{{edge}#1}}\n{}\
            \\newcommand{{\\marker}}[1]{{\\underline{{#1}}}}\n\\end_preamble\n",
            "% \\newcommand{\\markleftedge}[1]{wrong}\n".repeat(repeat)
        );
        let body = format!(
            "\\begin_layout Standard\n\\begin_inset Formula $\\markleftedge{{w}}+\\marker{{{text}}}$\n\
             \\end_inset\n\\end_layout\n"
        );
        let (_, render) = preview(&header, &body);
        let expected = if left { "<mo>{</mo>" } else { "<mo>}</mo>" };
        prop_assert!(render.html.contains(expected), "{}", render.html);
        prop_assert!(
            render.html.contains("notation=\"bottom\""),
            "{}",
            render.html
        );
        prop_assert_eq!(render.html.matches("<mi>").count(), text.len() + 1);
    }

    // Identical formulas can have different labels, row numbers and source
    // locations. Every inline, display and aligned occurrence is selectable.
    #[test]
    fn repeated_math_keeps_occurrence_specific_labels_links_and_row_numbers(
        occurrences in prop::collection::vec((any::<bool>(), any::<bool>()), 1..16),
        symbol in "[a-z]{1,7}",
    ) {
        let mut body = String::new();
        let mut expected = Vec::new();
        let mut math_count = 0;
        for (i, &(aligned, skip)) in occurrences.iter().enumerate() {
            let inner = format!("\\mathbf{{{symbol}}}");
            body.push_str(&format!(
                "\\begin_layout Standard\n\\begin_inset Formula ${inner}$\n\\end_inset\n\
                 \\begin_inset Formula \\[{inner}\\]\n\\end_inset\n\\begin_inset Formula\n"
            ));
            let env = if aligned { "align" } else { "equation" };
            body.push_str(&format!("\\begin{{{env}}}\n"));
            if aligned {
                body.push_str(&format!(
                    "{inner}&=x\\label{{a{i}}}\\label{{alias{i}}}\\\\\n"
                ));
                expected.push(format!("a{i}"));
                math_count += 1;
            }
            body.push_str(&format!(
                "{inner}\\label{{b{i}}}{}\n\\end{{{env}}}\n\\end_inset\n\\end_layout\n",
                if skip { "\\nonumber" } else { "" }
            ));
            if !skip {
                expected.push(format!("b{i}"));
            }
            math_count += 3;
        }
        let (doc, render) = preview("", &body);
        let html = &render.html;
        prop_assert_eq!(html.matches("<math ").count(), math_count);
        prop_assert_eq!(
            html.matches("<math xmlns=\"http://www.w3.org/1998/Math/MathML\" display=\"block\"")
                .count(),
            math_count - occurrences.len()
        );
        prop_assert_eq!(render.navigate.equations.len(), expected.len(), "{}", html);
        for (i, (row, key)) in render.navigate.equations.iter().zip(expected).enumerate() {
            prop_assert_eq!(row.name.as_ref(), Some(&key));
            prop_assert_eq!(&row.number, &(i + 1).to_string());
            prop_assert_eq!(html.matches(&format!(" id=\"{}\"", row.id)).count(), 1);
            prop_assert_eq!(
                html.matches(&format!("class=\"eqno\">({})", row.number))
                    .count(),
                1
            );
        }
        let mut selected = HashSet::new();
        for token in &render.tokens {
            if token.bundle.selector.contains("inset[Formula") {
                let targets = query(&doc, &token.bundle.selector).unwrap();
                prop_assert_eq!(targets.len(), 1, "{}", token.bundle.selector);
                prop_assert!(selected.insert(targets[0]));
            }
        }
        prop_assert_eq!(selected.len(), occurrences.len() * 3);
    }
}
