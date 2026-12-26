use super::*;

// InsetQuotes::plaintext uses the same displayString as the work area.
// LyX 2.5 text export for \quotes_style german, \lang french:
// dynamic „TEXT“‚TEXT‘, explicit French « TEXT »“TEXT”.
const QUOTES: &[(&str, char, &str)] = &[
    ("english", 'e', "“”‘’"),
    ("swedish", 's', "””’’"),
    ("german", 'g', "„“‚‘"),
    ("polish", 'p', "„”‚’"),
    ("swiss", 'c', "«»‹›"),
    ("danish", 'a', "»«›‹"),
    ("plain", 'q', "\"\"''"),
    ("british", 'b', "‘’“”"),
    ("swedishg", 'w', "»»’’"),
    ("french", 'f', "«»“”"),
    ("frenchin", 'i', "«»«»"),
    ("russian", 'r', "«»„“"),
    ("cjk", 'j', "「」『』"),
    ("cjkangle", 'k', "《》〈〉"),
    ("hungarian", 'h', "„”»«"),
    ("hebrew", 'd', "”„’‚"),
];

proptest! {
    #![proptest_config(crate::common::property_cases(32))]

    #[test]
    fn dynamic_and_explicit_quotes_follow_document_style_and_local_language(
        global in 0..QUOTES.len(),
        local in 0..QUOTES.len(),
        language in prop::sample::select(vec!["french", "english", "hebrew", "canadien"]),
        override_lang in prop::option::of(prop::sample::select(vec![
            "french", "english", "hebrew", "default",
        ])),
    ) {
        let header = format!(
            "\\quotes_style {}\n\\language {language}\n",
            QUOTES[global].0
        );
        let effective = override_lang
            .filter(|&l| l != "default")
            .unwrap_or(language);
        let mut source = override_lang.map_or_else(String::new, |l| format!("\\lang {l}\n"));
        let mut want = String::new();
        for (code, index) in [('x', global), (QUOTES[local].1, local)] {
            let (_, kind, glyphs) = QUOTES[index];
            let mut marks = glyphs.chars();
            for level in ['d', 's'] {
                let mut left = marks.next().unwrap();
                let mut right = marks.next().unwrap();
                if effective == "hebrew" {
                    std::mem::swap(&mut left, &mut right);
                }
                let space = if matches!(effective, "french" | "canadien")
                    && level == 'd'
                    && matches!(kind, 'c' | 'i' | 'f')
                {
                    "\u{2009}"
                } else {
                    ""
                };
                source.push_str(&inset(&format!("Quotes {code}l{level}"), ""));
                source.push_str("TEXT\n");
                source.push_str(&inset(&format!("Quotes {code}r{level}"), ""));
                want.push_str(&format!("{left}{space}TEXT{space}{right}"));
            }
        }
        let (_, r) = render(&header, &layout("Standard", &source));
        let text = lq::decode_entities(&r.html);
        prop_assert!(text.contains(&want), "expected {} in {}", want, text);
    }

    #[test]
    fn invalid_quote_codes_recover_like_an_opening_english_quote(
        arg in prop::sample::select(vec!["字", "éa", "éλ", "🚀", "αb", "abcd", "?", ""]),
        word in "[A-Za-z]{3,14}",
    ) {
        let source = inset(&format!("Quotes {arg}"), "") + &word;
        let (_, r) = render("\\quotes_style german\n", &layout("Standard", &source));
        prop_assert!(r.html.contains(&format!("“{word}")), "{}", r.html);
    }

    #[test]
    fn verbatim_uses_straight_quotes_while_lyx_code_uses_the_selected_style(
        global in 0..QUOTES.len(),
        style in prop::sample::select(vec!["Verbatim", "Verbatim*", "LyX-Code"]),
        primary in any::<bool>(),
    ) {
        let header = format!("\\quotes_style {}\n", QUOTES[global].0);
        let level = if primary { 'd' } else { 's' };
        let source = inset(&format!("Quotes xl{level}"), "")
            + "TEXT\n"
            + &inset(&format!("Quotes xr{level}"), "");
        let (_, r) = render(&header, &layout(style, &source));
        let marks = if style == "LyX-Code" {
            QUOTES[global].2
        } else {
            "\"\"''"
        };
        let mut pair = marks.chars().skip(if primary { 0 } else { 2 });
        let expected = format!("{}TEXT{}", pair.next().unwrap(), pair.next().unwrap());
        prop_assert!(
            lq::decode_entities(&r.html).contains(&expected),
            "{}",
            r.html
        );
    }

    #[test]
    fn child_uses_master_quotes_and_copied_pass_thru_layouts_keep_straight_marks(
        global in 0..QUOTES.len(),
        child in 0..QUOTES.len(),
        repeats in 1..5usize,
        inherit in any::<bool>(),
    ) {
        let work = WorkDir::new();
        let override_ = if inherit { "" } else { "PassThru 0\n" };
        fs::write(work.path().join("article.layout"), format!(
            "Style Standard\nEnd\nStyle Literal\nPassThru 1\nEnd\nStyle ChildStyle\nCopyStyle Literal\n{override_}End\n"
        )).unwrap();
        let quote = inset("Quotes xld", "") + "TEXT\n" + &inset("Quotes xrd", "");
        let header = |i: usize| format!("\\textclass article\n\\quotes_style {}\n", QUOTES[i].0);
        let body = layout("Standard", &quote) + &layout("ChildStyle", &quote);
        let leaf = mini_lyx(&header(child), &body);
        fs::write(work.path().join("child.lyx"), leaf).unwrap();
        let input = inset(
            "CommandInset include",
            "LatexCommand input\nfilename \"child.lyx\"\n",
        );
        let master = mini_lyx(
            &header(global),
            &(layout("Standard", &input).repeat(repeats) + &body),
        );
        let path = work.path().join("main.lyx");
        fs::write(&path, &master).unwrap();
        let response = render_live_html(
            &parse(&master, false).unwrap(),
            LiveRenderOptions {
                file_path: Some(path),
                layouts_dir: Some(work.path().into()),
                ..Default::default()
            },
        )
        .unwrap();
        let mut marks = QUOTES[global].2.chars();
        let pair = format!("{}TEXT{}", marks.next().unwrap(), marks.next().unwrap());
        let html = lq::decode_entities(&response.html);
        let wanted = if inherit && pair != "\"TEXT\"" {
            repeats + 1
        } else {
            2 * (repeats + 1)
        };
        prop_assert_eq!(html.matches(&pair).count(), wanted, "{}", html);
        if inherit && pair != "\"TEXT\"" {
            prop_assert_eq!(html.matches("\"TEXT\"").count(), repeats + 1, "{}", html);
        }
    }

    // LyX's text and XHTML exports use the midpoint of the full string,
    // including any spaces. The tie belongs inside the paragraph.
    #[test]
    fn ipa_tie_bisects_visible_unicode_text_across_styles_and_preserves_owners(
        middle in "[aɡɪŋðʃɬʊβɚəλ&<> ]{0,9}",
        short in any::<bool>(),
        styled in any::<bool>(),
        kind in prop::sample::select(vec![
            "IPADeco toptiebar",
            "IPADeco bottomtiebar",
            "IPADeco",
            "IPADeco other",
        ]),
    ) {
        let word = if short {
            "ʃ".to_owned()
        } else {
            format!("t{middle}ʃ")
        };
        let mut text = String::new();
        for (i, ch) in word.chars().enumerate() {
            if styled {
                let state = if i % 2 == 0 { "on" } else { "default" };
                text.push_str(&format!("\\emph {state}\n"));
            }
            text.push(ch);
            if styled {
                text.push('\n');
            }
        }
        let deco = plain_inset(kind, &text);
        let ipa = inset("IPA", &layout("Standard", &format!("Before\n{deco}After")));
        let (ast, r) = render("", &layout("Standard", &ipa));
        let mut expected = word.chars().collect::<Vec<_>>();
        let tie = if kind.ends_with("bottomtiebar") {
            '\u{035c}'
        } else {
            '\u{0361}'
        };
        expected.insert(expected.len() / 2, tie);
        let want = format!("Before{}After", expected.into_iter().collect::<String>());
        let raw = regex::Regex::new(r"<[^>]*>")
            .unwrap()
            .replace_all(&r.html, "");
        prop_assert_eq!(lq::decode_entities(&raw), want, "{}", r.html);
        prop_assert!(r.html.contains(r#"class="ipa""#));
        prop_assert!(r.html.contains(r#"class="ipa-deco""#));
        let id = r
            .html
            .split_once(tie)
            .unwrap()
            .0
            .rsplit_once("data-ref=\"")
            .unwrap()
            .1
            .split('"')
            .next()
            .unwrap();
        prop_assert!(
            r.html
                .split_once(tie)
                .unwrap()
                .0
                .rsplit_once("data-ref=\"")
                .unwrap()
                .1
                .find("</div>")
                .is_none(),
            "{}",
            r.html
        );
        let token = r.tokens.iter().find(|t| t.id == id).unwrap();
        prop_assert_eq!(
            query(&ast, &token.bundle.selector).unwrap(),
            query(&ast, "layout[Plain Layout]").unwrap()
        );
    }
}
