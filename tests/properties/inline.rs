//! Crossed spans must restore the same font LyX uses at each text position.
//! Read the actual tag stack and compare it with a flat style model.
use super::*;

const STYLES: [(&str, &str, &str); 12] = [
    ("emph", "on", "em"),
    ("series", "bold", "strong"),
    ("bar", "under", "u"),
    ("uuline", "on", r#"u class="dline""#),
    ("uwave", "on", r#"u class="wline""#),
    ("strikeout", "on", "s"),
    ("family", "typewriter", r#"span class="typewriter""#),
    ("noun", "on", r#"span class="noun""#),
    ("lang", "german", r#"span lang="de""#),
    ("color", "red", r#"span style="color: red""#),
    (
        "size",
        "small",
        r#"span style="font-size: var(--lyx-size-small, small)""#,
    ),
    (
        "shape",
        "smallcaps",
        r#"span style="font-variant: small-caps""#,
    ),
];

fn inline_stack<'a>(html: &'a str, word: &str) -> Vec<&'a str> {
    let (before, _) = html.split_once(word).unwrap();
    let mut tags: Vec<&str> = vec![];
    for tag in before.split('<').skip(1).filter_map(|s| s.split_once('>')) {
        if let Some(close) = tag.0.strip_prefix('/') {
            assert_eq!(tags.pop().unwrap().split_whitespace().next(), Some(close));
        } else {
            tags.push(tag.0);
        }
    }
    tags
}

proptest! {
    #![proptest_config(crate::common::property_cases(32))]

    // LyX 2.5.0 exports a single inserted run with bold Heavy, bold
    // emphasized Both, emphasized Italic and ordinary Plain. TextMetrics
    // resolves displayFont separately for every character in the work area.
    #[test]
    fn ending_an_outer_font_preserves_every_inner_font_even_within_one_change(
        a in 0..STYLES.len(),
        offset in 1..STYLES.len(),
        tracking in 0..3usize,
        tail in prop::collection::vec((0..STYLES.len(), any::<bool>()), 0..18),
    ) {
        let b = (a + offset) % STYLES.len();
        let marker = [
            "",
            "\\change_inserted 1 1700000000\n",
            "\\change_deleted 1 1700000000\n",
        ][tracking];
        let mut text = marker.to_owned();
        let mut letters = String::new();
        let mut active = [false; STYLES.len()];
        let mut expected = Vec::new();
        let sequence = [(a, true), (b, true), (a, false), (b, false)]
            .into_iter()
            .chain(tail);
        for (i, (slot, on)) in sequence.enumerate() {
            active[slot] = on;
            let (key, value, _) = STYLES[slot];
            let value = if on {
                value
            } else if key == "lang" {
                "english"
            } else {
                "default"
            };
            let word = format!("Z{i}Q");
            text.push_str(&format!("\\{key} {value}\n{word}\n"));
            letters.push_str(&word);
            expected.push((word, active));
        }
        text.push_str("\\change_unchanged\nAfterAll");
        let (_, result) = render("\\author 1 \"Alice\"\n", &layout("Standard", &text));
        let html = &result.html;
        for (word, states) in expected {
            let stack = inline_stack(html, &word);
            for ((key, _, tag), want) in STYLES.iter().zip(states) {
                let got = stack.iter().filter(|&s| s == tag).count();
                prop_assert_eq!(got, usize::from(want), "{} at {} in {}", key, word, html);
            }
        }
        if tracking == 0 {
            prop_assert!(result.changes.is_empty());
        } else {
            prop_assert_eq!(result.changes.len(), 1);
            prop_assert_eq!(&result.changes[0].snippet, &letters);
            prop_assert_eq!(result.changes[0].author.as_str(), "Alice");
            let stack = inline_stack(html, "AfterAll");
            prop_assert!(
                !stack
                    .iter()
                    .any(|tag| tag.starts_with("ins ") || tag.starts_with("del "))
            );
        }
    }

    #[test]
    fn every_review_run_uses_the_first_timestamp_and_the_right_ordered_author(
        actions in prop::collection::vec((0..12usize, any::<bool>(), 1..28usize), 1..25),
        separator in prop::sample::select(vec!["   ", "\t", "\u{2007}", "\u{3000}"]),
        glyph in prop::sample::select(vec!["文", "🎓", "R", "é", "x&<"]),
    ) {
        let header = (1..=12)
            .map(|id| format!("\\author {id} \"Reviewer {id}\"\n"))
            .collect::<String>();
        let mut states: Vec<(usize, bool, usize, String)> = vec![];
        let mut text = String::new();
        for (i, (author, deleted, count)) in actions.iter().copied().enumerate() {
            let kind = if deleted { "deleted" } else { "inserted" };
            let part = format!("{separator}{}Y{i}{separator}", glyph.repeat(count));
            let stamp = 1700000000 + i;
            text.push_str(&format!("\\change_{kind} {} {stamp}\n{part}\n", author + 1));
            if let Some((a, d, _, words)) = states.last_mut()
                && *a == author
                && *d == deleted
            {
                words.push_str(&part);
            } else {
                states.push((author, deleted, stamp, part));
            }
        }
        text.push_str("\\change_unchanged");
        let (doc, result) = render(&header, &layout("Standard", &text));
        prop_assert_eq!(result.changes.len(), states.len(), "{}", result.html);
        let mut order = Vec::new();
        for (i, ((author, deleted, ts, words), change)) in
            states.into_iter().zip(&result.changes).enumerate()
        {
            let id = format!("change-{}", i + 1);
            let snippet = words
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(80)
                .collect::<String>();
            prop_assert_eq!(change.ordinal as usize, i + 1);
            prop_assert_eq!(&change.snippet, &snippet);
            prop_assert_eq!(&change.ts, &ts.to_string());
            prop_assert_eq!(&change.author, &format!("Reviewer {}", author + 1));
            prop_assert_eq!(&change.anchor_id, &id);
            prop_assert!(!change.paragraph_break);
            prop_assert_eq!(change.type_ == lq::LiveChangeType::Deleted, deleted);
            if !order.contains(&author) {
                order.push(author);
            }
            let color = order.iter().position(|a| *a == author).unwrap() % 8;
            let wrapper = format!(r#"change-author-{color}" id="{id}" data-ref="{id}""#);
            prop_assert_eq!(result.html.matches(&wrapper).count(), 1, "{}", result.html);
            let token = result.tokens.iter().find(|t| t.id == id).unwrap();
            prop_assert_eq!(
                query(&doc, &token.bundle.selector).unwrap(),
                query(&doc, "layout[Standard]").unwrap()
            );
        }
    }

    // The tracked mark at the end of a text has an entry in Changes,
    // but only adjacent paragraphs in the same text draw a pilcrow.
    #[test]
    fn break_glyphs_stop_at_text_boundaries_and_changes_stay_in_source_order(
        paragraphs in prop::collection::vec((any::<bool>(), any::<bool>(), 1..5usize), 1..6),
        kind in prop::sample::select(vec!["Foot", "Note Note", "Marginal", "Box Boxed"]),
        list in any::<bool>(),
    ) {
        let mut body = String::new();
        let mut expected = Vec::new();
        for (i, &(deleted, marked, count)) in paragraphs.iter().enumerate() {
            let mut inside = String::new();
            let m = if deleted { "deleted" } else { "inserted" };
            for j in 0..count {
                let word = format!("Inner{i}X{j}End");
                inside.push_str(&layout(
                    "Plain Layout",
                    &format!("\\change_{m} 2 {j}\n{word}"),
                ));
                expected.push((word, true, j + 1 < count, "Bob"));
            }
            let word = format!("Outer{i}End");
            let end = if marked { "" } else { "\n\\change_unchanged" };
            let content = format!(
                "Lead\n{}\\change_inserted 1 {i}\n{word}{end}",
                inset(kind, &format!("status open\n{inside}"))
            );
            body.push_str(&layout(if list { "Itemize" } else { "Standard" }, &content));
            expected.push((word, marked, marked && i + 1 < paragraphs.len(), "Alice"));
        }
        let (_, result) = render("\\author 1 \"Alice\"\n\\author 2 \"Bob\"\n", &body);
        prop_assert_eq!(result.changes.len(), expected.len(), "{}", result.html);
        for (i, ((word, marked, drawn, author), change)) in
            expected.iter().zip(&result.changes).enumerate()
        {
            prop_assert_eq!(change.ordinal as usize, i + 1);
            prop_assert_eq!(&change.snippet, word);
            prop_assert_eq!(change.paragraph_break, *marked);
            prop_assert_eq!(change.author.as_str(), *author);
            let right = result.html.split_once(word.as_str()).unwrap().1;
            prop_assert_eq!(
                right.starts_with("<span class=\"change-paragraph-break\""),
                *drawn,
                "{}",
                result.html
            );
        }
    }

    #[test]
    fn special_char_source_spellings_and_unicode_labels_survive_inline_runs(
        names in prop::collection::vec(0..8usize, 1..24),
        mode in any::<bool>(),
    ) {
        let keys = [
            ("endash", "–"),
            ("dots", "…"),
            ("noboundary", ""),
            ("allowbreak", "\u{200b}"),
            ("LaTeX2e", "LaTeX2ε"),
            ("hyphenation", "\u{00ad}"),
            ("menuseparator", "⇒"),
            ("other", "other"),
        ];
        let mut text = String::from("\\change_inserted 2 9\n");
        let mut label = String::new();
        let mut expected = String::new();
        for (i, index) in names.iter().enumerate() {
            let (key, glyph) = keys[*index];
            if i.is_multiple_of(2) == mode {
                text.push_str("Word&<>\"'");
                expected.push_str("Word&amp;&lt;&gt;&quot;&#39;");
                label.push_str("Word&<>\"'");
            }
            let source = format!("\\SpecialChar {key}");
            text.push_str(&format!("{source}\n\\backslash\n"));
            expected.push_str(&format!(
                r#"<span class="specialchar" data-lq-text="{source}">{glyph}</span>\"#
            ));
            label.push_str(glyph);
            label.push('\\');
        }
        text.push_str("\\change_unchanged");
        let (_, result) = render("\\author 2 \"Bob\"\n", &layout("Standard", &text));
        prop_assert!(result.html.contains(&expected), "{}", result.html);
        prop_assert_eq!(result.changes.len(), 1);
        prop_assert_eq!(
            &result.changes[0].snippet,
            &label.chars().take(80).collect::<String>()
        );
    }

    // Paragraph::setBeginOfBody skips deleted separators. A protected
    // space is an inset and a Newline ends the term before the line break.
    #[test]
    fn description_terms_keep_special_characters_styles_and_protected_spaces(
        style in 0..STYLES.len(),
        separator in 0..4u8,
        deleted in any::<bool>(),
    ) {
        let (key, value, tag) = STYLES[style];
        let protected = inset("space ~", "");
        let gone = if deleted {
            "\\change_deleted 1 10\n erased\n\\change_unchanged\n"
        } else {
            ""
        };
        let between = match separator {
            0 => " Body more".into(),
            1 => "\n".to_string() + &inset("Newline newline", "") + "Body more",
            2 => "\n".to_string() + &inset("Newline linebreak", "") + "Body more",
            _ => String::new(),
        };
        let text = format!(
            "\\{key} {value}\nLeft\n\\SpecialChar ldots\n\\backslash\nMiddle\n{protected}{gone}Right{between}"
        );
        let (doc, r) = render("\\author 1 \"Author\"\n", &layout("Description", &text));
        let (term, definition) = r.html.split_once("</dt>").unwrap();
        prop_assert!(
            term.contains("Left") && term.contains("Right"),
            "{}",
            r.html
        );
        prop_assert!(term.contains(">…</span>\\Middle"), "{}", term);
        prop_assert!(term.contains("space-mark protected"), "{}", term);
        prop_assert_eq!(term.contains("erased"), deleted);
        prop_assert!(inline_stack(term, "Right").contains(&tag), "{}", term);
        prop_assert!(!term.contains("Body"));
        prop_assert_eq!(definition.contains("Body more"), separator != 3);
        prop_assert_eq!(definition.contains("<br"), matches!(separator, 1 | 2));
        if separator != 3 {
            let stack = inline_stack(&r.html, "Body more");
            prop_assert!(stack.contains(&tag), "{}", definition);
        }
        prop_assert_eq!(r.changes.len(), usize::from(deleted));
        for token in &r.tokens {
            if token.id.starts_with("tok-") && token.bundle.selector.starts_with("layout") {
                prop_assert_eq!(
                    query(&doc, &token.bundle.selector).unwrap(),
                    query(&doc, "layout[Description]").unwrap()
                );
            }
        }
    }

    #[test]
    fn an_insertion_across_a_definition_uses_one_change_and_two_visible_parts(
        prefix in "[A-Z]{0,7}",
        suffix in "[a-z]{0,6}",
        author in 1..8i32,
        label in "[é中a-z]{1,9}",
        body in "[λ字a-z]{1,9}",
    ) {
        let line = format!(
            "{prefix}\n\\change_inserted {author} 101\n\\emph on\n{label} {body}\n\\emph default\n\\change_unchanged\n{suffix}"
        );
        let (doc, r) = render(
            &format!("\\author {author} \"Alice\"\n"),
            &layout("Description", &line),
        );
        let (term, definition) = r.html.split_once("</dt>").unwrap();
        prop_assert!(term.contains(&format!("<em>{label}</em>")), "{}", r.html);
        prop_assert!(
            definition.contains(&format!("<em>{body}</em>")),
            "{}",
            r.html
        );
        prop_assert_eq!(r.changes.len(), 1);
        prop_assert_eq!(&r.changes[0].snippet, &format!("{label} {body}"));
        let anchor = &r.changes[0].anchor_id;
        prop_assert_eq!(r.html.matches(&format!(r#"id="{anchor}""#)).count(), 1);
        prop_assert_eq!(
            r.html.matches(&format!(r#"data-ref="{anchor}""#)).count(),
            2
        );
        prop_assert_eq!(r.html.matches("change-author-0").count(), 2);
        let token = r.tokens.iter().find(|t| &t.id == anchor).unwrap();
        prop_assert_eq!(
            query(&doc, &token.bundle.selector).unwrap(),
            query(&doc, "layout[Description]").unwrap()
        );
    }

    // With changes hidden LyX still displays the formula, link, quote,
    // or footnote after deleting all of the adjacent ordinary text.
    #[test]
    fn active_insets_keep_a_partially_deleted_paragraph_in_clean_view(
        order in any::<bool>(),
        name in "[a-zA-Zé字]{1,16}",
        deleted in any::<bool>(),
        inserted in any::<bool>(),
    ) {
        let hidden = "\\change_deleted 1 1000\nRemoved\n\\change_unchanged\n";
        let mut body = String::new();
        let insets = [
            inset("Formula $x+y$", ""),
            inset("Quotes eld", ""),
            inset(
                "CommandInset href",
                &format!("LatexCommand href\nname \"{name}\"\ntarget \"example.org\"\n"),
            ),
            plain_inset("Foot", hidden),
            plain_inset("Note Note", &name),
            inset(
                "CommandInset ref",
                "LatexCommand ref\nreference \"sec:any\"\n",
            ),
            inset("Graphics", "filename \"graphic.png\"\n"),
            inset("CommandInset citation", "LatexCommand cite\nkey \"ref\"\n"),
        ];
        for item in &insets {
            let item = if deleted {
                format!("\\change_deleted 1 1001\n{item}\\change_unchanged\n")
            } else if inserted {
                format!("\\change_inserted 1 1001\n{item}\\change_unchanged\n")
            } else {
                item.clone()
            };
            let parts = if order {
                format!("{item}{hidden}")
            } else {
                format!("{hidden}{item}")
            };
            body.push_str(&layout("Standard", &parts));
        }
        body.push_str(&layout(
            "Standard",
            &format!(
                "{hidden}{}",
                inset(
                    "CommandInset label",
                    "LatexCommand label\nname \"sec:any\"\n"
                )
            ),
        ));
        let (_, r) = render("\\author 1 \"Editor\"\n", &body);
        let paragraphs = r
            .html
            .split("<div class=\"standard")
            .skip(1)
            .map(|piece| piece.starts_with(" change-deleted\""))
            .collect::<Vec<_>>();
        let mut expected = vec![deleted; insets.len()];
        expected.push(true);
        prop_assert_eq!(paragraphs, expected, "{}", r.html);
    }

    #[test]
    fn note_bodies_reset_size_and_keep_other_styles_independent_of_parent_changes(
        slots in prop::collection::btree_set(1usize..11, 0..10),
        kind in prop::sample::select(vec!["Foot", "Note Note", "Marginal", "Note Comment", "Note Greyedout"]),
        deleted in any::<bool>(),
        reversed in any::<bool>(),
    ) {
        let mut outer = String::from("\\emph on\n\\shape italic\n\\strikeout on\n\\xout on\n");
        for &index in slots.iter().rev() {
            let (name, value, _) = STYLES[index];
            outer.push_str(&format!("\\{name} {value}\n"));
        }
        let marker = if deleted { "deleted" } else { "inserted" };
        outer.push_str(&format!("\\change_{marker} 1 123\nBefore\n"));
        let (first, second) = if reversed {
            (
                "\\shape default\n\\xout default",
                "\\emph default\n\\strikeout default",
            )
        } else {
            (
                "\\emph default\n\\strikeout default",
                "\\shape default\n\\xout default",
            )
        };
        let inside = format!(
            "\\change_inserted 2 44\nInside\n{first}\nPartial\n\\change_unchanged\n{second}\nCleared"
        );
        let nested = layout("Plain Layout", &inside) + &layout("Plain Layout", "Sibling");
        outer.push_str(&inset(kind, &format!("status open\n\n{nested}")));
        outer.push_str("After\n\\change_unchanged");
        let (_, response) = render(
            "\\author 1 \"Alice\"\n\\author 2 \"Bob\"\n",
            &layout("Standard", &outer),
        );
        let expected: Vec<_> = STYLES
            .iter()
            .enumerate()
            .filter(|(i, _)| matches!(i, 0 | 5) || slots.contains(i))
            .filter(|(_, style)| style.0 != "size")
            .map(|(_, style)| style.2)
            .collect();
        let html = &response.html;
        for word in ["Inside", "Partial", "Sibling"] {
            let stack = inline_stack(html, word);
            prop_assert!(stack.ends_with(&expected), "{word} {stack:?} {expected:?}");
        }
        let cleared = inline_stack(html, "Cleared");
        let remaining: Vec<_> = expected
            .iter()
            .copied()
            .filter(|&s| s != "em" && s != "s")
            .collect();
        prop_assert!(cleared.ends_with(&remaining), "{cleared:?}");
        for tag in ["em", "s"] {
            prop_assert_eq!(cleared.iter().filter(|&&s| s == tag).count(), 1, "{}", html);
        }
        prop_assert_eq!(inline_stack(html, "Before"), inline_stack(html, "After"));
        prop_assert_eq!(response.changes.len(), 2);
        prop_assert_eq!(response.changes[0].author.as_str(), "Alice");
        prop_assert_eq!(response.changes[1].author.as_str(), "Bob");
        prop_assert_eq!(response.changes[1].snippet.as_str(), "InsidePartial");
    }

    // An outer change opens before all the changes it contains, but its
    // snippet and paragraph-break flag are only complete once they close.
    #[test]
    fn nested_changes_keep_their_own_timestamps_and_snippets(
        parts in prop::collection::vec(
            (any::<u64>(), 1usize..100, any::<bool>(), any::<bool>()),
            1..15,
        ),
        copies in 1usize..4,
    ) {
        let mut content = String::new();
        let mut rows = Vec::new();
        for (i, &(stamp, n, marked, deleted)) in parts.iter().enumerate().rev() {
            let time = format!("00{stamp}");
            let who = if deleted { "deleted" } else { "inserted" };
            let before = format!("{i}字  {}", "🚀".repeat(n));
            let end = if marked { "" } else { "\n\\change_unchanged" };
            let (inner, label) = if content.is_empty() {
                (String::new(), "")
            } else {
                (inset("Note Note", &content), "[Note Note]")
            };
            let text = format!("\\change_{who} 2 {time}\n{before}\n{inner}After {i}{end}");
            content = layout(if i == 0 { "Standard" } else { "Plain Layout" }, &text);
            let plain = format!("{before}{label}After {i}");
            let snippet = plain
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(80)
                .collect::<String>();
            rows.push((time, snippet, marked, deleted));
        }
        let (_, result) = render("\\author 2 \"Mina\"\n", &content.repeat(copies));
        prop_assert_eq!(result.changes.len(), rows.len() * copies);
        for (i, change) in result.changes.iter().enumerate() {
            let (ts, excerpt, marked, deleted) = &rows[rows.len() - 1 - i % rows.len()];
            prop_assert_eq!(change.ordinal as usize, i + 1);
            prop_assert_eq!(&change.ts, ts);
            prop_assert_eq!(&change.snippet, excerpt);
            prop_assert_eq!(change.paragraph_break, *marked);
            prop_assert_eq!(change.type_ == lq::LiveChangeType::Deleted, *deleted);
        }
    }

    #[test]
    fn inherited_attributes_keep_resolved_names_escaped_once_through_nested_changes(
        tint in prop::sample::select(vec![
            ("blue", "blue"),
            ("Dvips:Grey", "gray"),
            ("svg:DarkGreen", "#008000"),
            ("DarkBlue", "#00008b"),
            ("#0AaBcD", "#0aabcd"),
            ("Teal&\"'<>字", "teal&amp;&quot;&#39;&lt;&gt;字"),
        ]),
        language_pair in prop::sample::select(vec![
            ("english", "en"),
            ("British", "en-GB"),
            ("naustrian", "de-AT"),
            ("norsk", "no"),
            ("ZH-Hant", "zh-hant"),
            ("Test&A\"<字", "test&amp;a&quot;&lt;字"),
        ]),
        font_size in prop::sample::select(vec![
            ("small", "var(--lyx-size-small, small)"),
            ("tiny", "var(--lyx-size-tiny, x-small)"),
            ("Larger", "var(--lyx-size-larger, x-large)"),
            ("increase", "larger"),
            ("decrease", "smaller"),
        ]),
        reset in prop::sample::select(vec!["default", "Inherit", "NONE", "ignore"]),
        reverse in any::<bool>(),
    ) {
        let (color, css) = tint;
        let (language, code) = language_pair;
        let (size, unit) = font_size;
        let first = format!("\\color {color}\n\\lang {language}\n\\size {size}\n");
        let kind = if reverse { "deleted" } else { "inserted" };
        let inside = format!(
            "\\change_{kind} 1 198\nChildWord\n\\change_unchanged\n\\color {reset}\n\\lang german\n\\size default\nPlainWord"
        );
        let note = plain_inset("Note Note", &inside);
        let body = format!("{first}OuterWord\n{note}FinalWord");
        let (_, result) = render("\\author 1 \"Alice\"\n", &layout("Standard", &body));
        let outer = inline_stack(&result.html, "OuterWord");
        prop_assert_eq!(&outer, &inline_stack(&result.html, "FinalWord"));
        let attr = [
            format!("span lang=\"{code}\""),
            format!("span style=\"color: {css}\""),
            format!("span style=\"font-size: {unit}\""),
        ];
        let expected = attr.each_ref().map(String::as_str);
        prop_assert!(
            outer.ends_with(&[expected[1], expected[0], expected[2]]),
            "{}",
            result.html
        );
        let nested = inline_stack(&result.html, "ChildWord");
        // The surrounding size still wraps the entire note. Only language
        // and colour are reopened inside its own text.
        prop_assert!(nested.ends_with(&expected[..2]), "{}", result.html);
        prop_assert_eq!(nested.iter().filter(|&&s| s == expected[2]).count(), 1);
        let plain = inline_stack(&result.html, "PlainWord");
        prop_assert_eq!(plain.last(), Some(&"span lang=\"de\""));
        prop_assert_eq!(
            plain
                .iter()
                .filter(|s| s.starts_with("span style=\"color:"))
                .count(),
            1
        );
    }
}
