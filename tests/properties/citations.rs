use super::*;

// Keep the engine fixture self-contained so CI exercises CiteFormat even
// on a machine with no LyX installation. One input inset owns one chip.
fn chips(engine: &str, ty: &str, paragraphs: &str, bib: &str) -> String {
    rendered(engine, ty, paragraphs, bib, "Standard").0
}

fn rendered(
    engine: &str,
    ty: &str,
    paragraphs: &str,
    bib: &str,
    name: &str,
) -> (String, Vec<String>) {
    let work = WorkDir::new();
    let layouts = work.path().join("layouts");
    let engines = work.path().join("citeengines");
    fs::create_dir(&layouts).unwrap();
    fs::create_dir(&engines).unwrap();
    fs::write(
        layouts.join("article.layout"),
        "Style Standard\n Align Block\nEnd\n",
    )
    .unwrap();
    fs::write(engines.join("test.citeengine"), engine).unwrap();
    fs::write(work.path().join("refs.bib"), bib).unwrap();
    let refs = inset(
        "CommandInset bibtex",
        "LatexCommand bibtex\nbtprint \"btPrintCited\"\nbibfiles \"refs\"\n",
    );
    let source = mini_lyx(
        &format!(
            "\\textclass article\n\\cite_engine test\n\\cite_engine_type {ty}\n\\biblatex_citestyle authoryear\n"
        ),
        &(layout(name, paragraphs) + &layout("Standard", &refs)),
    );
    let render = render_live_html(
        &parse(&source, false).unwrap(),
        LiveRenderOptions {
            file_path: Some(work.path().join("test.lyx")),
            layouts_dir: Some(layouts),
            ..Default::default()
        },
    )
    .unwrap();
    let expected = paragraphs
        .matches("\\begin_inset CommandInset citation")
        .count();
    assert_eq!(
        render
            .tokens
            .iter()
            .filter(|t| t.bundle.selector.contains("CommandInset citation"))
            .count(),
        expected
    );
    assert_eq!(render.html.matches("class=\"citation\"").count(), expected);
    (
        render.html,
        render.outline.into_iter().map(|row| row.text).collect(),
    )
}

fn citation(command: &str, keys: &str, options: &str) -> String {
    inset(
        "CommandInset citation",
        &format!("LatexCommand {command}\nkey \"{keys}\"\n{options}"),
    )
}

fn labels(html: &str) -> Vec<&str> {
    html.split("<a class=\"citation\"")
        .skip(1)
        .map(|s| s.split_once('>').unwrap().1.split_once("</a>").unwrap().0)
        .collect()
}

proptest! {
    #![proptest_config(crate::common::property_cases(24))]

    // DL053. The basic work-area chip keeps the order and duplicates. Each
    // next clause runs for the next occurrence, including a repeated key.
    #[test]
    fn one_chip_per_inset_keeps_repeated_keys_notes_and_rich_text_separate(
        rows in prop::collection::vec(
            (
                prop::collection::vec(0usize..8, 1..16),
                any::<bool>(),
                any::<bool>(),
            ),
            1..6,
        ),
    ) {
        let style = "CiteFormat default\n\
            !part {!<i data-id='%key%'>!}#%key%{!</i>!}{%next%[[, %!part%]]}\n\
            cite [%!part%{%textafter%[[, %textafter%]]}]\n\
            nocite %key%{%textafter%[[ %textafter%]]} (not cited)\n\
            end\n";
        let mut body = String::new();
        let mut expected = Vec::new();
        for (i, (nums, after, nocite)) in rows.iter().enumerate() {
            let cmd = if *nocite { "nocite" } else { "cite" };
            let keys: Vec<_> = nums.iter().map(|n| format!("k{n}")).collect();
            let note = if *after {
                format!("after \"Chäpter {i}\"\n")
            } else {
                String::new()
            };
            body.push_str(&citation(cmd, &keys.join(", "), &note));
            let note = if *after {
                format!(" Chäpter {i}")
            } else {
                String::new()
            };
            expected.push(if *nocite {
                format!("{}{note} (not cited)", keys[0])
            } else {
                format!(
                    "[#{}{}{note}]",
                    keys.join(", #"),
                    if *after { "," } else { "" }
                )
            });
        }
        let html = chips(style, "default", &body, "");
        prop_assert_eq!(labels(&html), expected);
        prop_assert!(!html.contains("data-id="));
    }

    #[test]
    fn qualified_text_follows_each_duplicate_and_kind_specific_alias(
        ids in prop::collection::vec(0usize..5, 1..18),
        ty in prop::sample::select(vec!["authoryear", "notes", "numerical", "default"]),
        star in any::<bool>(),
    ) {
        let style = "CiteEngine default\ncite$|alias\nend\n\
            CiteFormat default\n\
            !row {%ifqualified%[[%curpretext%]]}%key%%curposttext%{%next%[[ / %!row%]]}\n\
            cite {%ifstar%[[*]]}%!tag%%!row%!\n!tag Default\nend\n\
            CiteFormat authoryear\n!tag Names\nend\n\
            CiteFormat numerical\n!tag Numbers\nend\n\
            CiteFormat notes\n!tag Notes\nend\n";
        let tag = match ty {
            "notes" => "Notes",
            "numerical" => "Numbers",
            "authoryear" => "Names",
            _ => "Default",
        };
        let entries = |prefix: &str| {
            ids.iter()
                .enumerate()
                .map(|(i, k)| format!("k{k} {prefix}{i}"))
                .collect::<Vec<_>>()
                .join("\t")
        };
        let keys = ids
            .iter()
            .map(|i| format!("k{i}"))
            .collect::<Vec<_>>()
            .join(",");
        let notes = format!(
            "pretextlist \"{}\"\nposttextlist \"{}\"\n",
            entries("π"),
            entries("α")
        );
        let body = citation(if star { "alias*" } else { "alias" }, &keys, &notes);
        let html = chips(style, ty, &body, "");
        let rows = ids
            .iter()
            .enumerate()
            .map(|(i, k)| format!("π{i}k{k}α{i}"))
            .collect::<Vec<_>>()
            .join(" / ");
        let expected = format!("{}{tag}{rows}!", if star { "*" } else { "" });
        prop_assert_eq!(labels(&html), vec![expected], "{}", html);
    }

    #[test]
    fn author_limits_dates_styles_and_separators_follow_the_active_engine(
        max in 1usize..5,
        books in prop::collection::vec((1usize..6, 1920..2099), 1..7),
        short in any::<bool>(),
        uppercase in any::<bool>(),
    ) {
        let style = format!("MaxCiteNames {max}\n")
            + "CiteFormat default\n\
            B_etal  et al.[[use in references]]\nB_namesep , \nB_lastnamesep  and \nB_pairnamesep  and \n\
            !row {%ifstar%[[%fullciteauthor%]][[%abbrvciteauthor%]]} {%year%[[%year%]][[n.d.]]}{%next%[[; %!row%]]}\n\
            cite {%ifstyle:authoryear,alpha%[[%textbefore%: %!row%]]} %textafter%\nend\n";
        let mut bib = String::new();
        let mut expected = Vec::new();
        for (i, &(count, year)) in books.iter().enumerate() {
            let names: Vec<_> = (0..count).map(|n| format!("family{i}x{n}, Anne")).collect();
            bib.push_str(&format!(
                "@book{{k{i}, author={{{}}},title={{Title}},year={year}}}\n",
                names.join(" and ")
            ));
            let mut names: Vec<_> = (0..count).map(|n| format!("family{i}x{n}")).collect();
            if uppercase {
                names[0].replace_range(..1, "F");
            }
            let authors = if short && count > max {
                format!("{} et al.", names[0])
            } else if count == 1 {
                names.remove(0)
            } else {
                format!("{} and {}", names[..count - 1].join(", "), names[count - 1])
            };
            expected.push(format!("{authors} {year}"));
        }
        let keys = (0..books.len())
            .map(|i| format!("k{i}"))
            .collect::<Vec<_>>()
            .join(",");
        let cmd = format!(
            "{}{}",
            if uppercase { "Cite" } else { "cite" },
            if short { "" } else { "*" }
        );
        let body = citation(&cmd, &keys, "before \"See\"\nafter \"today\"\n");
        let html = chips(&style, "authoryear", &body, &bib);
        let label = format!("See: {} today", expected.join("; "));
        prop_assert_eq!(labels(&html), vec![label]);
    }

    // The previous pass can leave several independent continuations in the
    // string, followed by a suffix belonging to the very first key.
    #[test]
    fn deferred_clauses_can_branch_and_reenter_macros_without_losing_suffixes(
        ids in prop::collection::vec(0..20usize, 1..14),
        symbol in prop::sample::select(vec!["文", "é", "☼"]),
    ) {
        let keys: Vec<_> = ids.iter().map(|k| format!("x{k}")).collect();
        let first = &keys[0];
        let style = "CiteFormat default\n\
            !left %key%{%next%[[ %!left%]]}\n\
            !right {%second%[[②]]}#%key%{%next%[[・%!right%]]}\n\
            cite {%key%[[%textbefore%%!left%]]} x %!right% {%next%[[second %key%]][[only]]} end %key%\nend\n";
        let body = citation("cite", &keys.join(","), &format!("before \"{symbol}\"\n"));
        let html = chips(style, "default", &body, "");
        let right = keys
            .iter()
            .enumerate()
            .map(|(i, k)| format!("{}#{k}", if i == 1 { "②" } else { "" }))
            .collect::<Vec<_>>()
            .join("・");
        let second = keys
            .get(1)
            .map_or_else(|| "only".to_owned(), |k| format!("second {k}"));
        let label = format!("{symbol}{} x {right} {second} end {first}", keys.join(" "));
        prop_assert_eq!(labels(&html), vec![label]);
    }

    #[test]
    fn invalid_templates_are_local_to_their_chip(
        bad in prop::sample::select(vec![
            "%broken",
            "{%key%[[missing]]",
            "{!unfinished",
            "%{bad}%",
            "%!loop%",
        ]),
        key in "[a-z]{1,12}",
    ) {
        let style = format!("CiteFormat default\n!loop %!loop%\nbad {bad}\ncite #%key%\nend\n");
        let body = citation("bad", &key, "") + &citation("cite", &key, "");
        let html = chips(&style, "default", &body, "");
        prop_assert_eq!(labels(&html), vec!["ERROR!".to_owned(), format!("#{key}")]);
    }

    #[test]
    fn cycles_inside_options_and_excessive_nesting_leave_the_next_chip_usable(
        depth in 70usize..120,
        key in "[a-z]{1,9}",
        repeated in 1..5usize,
    ) {
        let nested = "{%key%[[".repeat(depth) + "x" + &"]]}".repeat(depth);
        let style = format!(
            "CiteFormat default\n!loop {{%key%[[%!loop%]]}}\ncycle %!loop%\ndeep {nested}\ncite #%key%\nend\n"
        );
        let body = citation("cycle", &key, "")
            + &citation("deep", &key, "")
            + &citation("cite", &key, "").repeat(repeated);
        let html = chips(&style, "default", &body, "");
        let mut expected = vec![String::from("ERROR!"); 2];
        expected.extend(vec![format!("#{key}"); repeated]);
        prop_assert_eq!(labels(&html), expected);
    }

    #[test]
    fn large_citations_preserve_every_key_and_the_last_suffix(
        size in 350..720usize,
        period in 3..50usize,
    ) {
        let style = "CiteFormat default\n\
            !entry {!<span data-key='%clean:key%'>!}#%key%{!</span>!}{%next%[[, %!entry%]]}\n\
            cite [%!entry% %textafter%]\nend\n";
        let keys: Vec<_> = (0..size).map(|i| format!("k{}", i % period)).collect();
        let html = chips(
            style,
            "default",
            &citation("cite", &keys.join(","), "after \"Appendix\"\n"),
            "",
        );
        prop_assert_eq!(
            labels(&html),
            vec![format!("[#{} Appendix]", keys.join(", #"))]
        );
    }

    #[test]
    fn first_use_in_an_input_keeps_the_masters_engine_and_math_preamble(
        before in any::<bool>(),
        name in "[a-z]{2,9}",
        digit in 1..10u8,
        times in 1..6usize,
    ) {
        let work = WorkDir::new();
        let layouts = work.path().join("layouts");
        let engines = work.path().join("citeengines");
        fs::create_dir(&layouts).unwrap();
        fs::create_dir(&engines).unwrap();
        fs::write(
            layouts.join("article.layout"),
            "Style Standard\n Align Block\nEnd\n",
        )
        .unwrap();
        fs::write(
            engines.join("local.citeengine"),
            "CiteFormat default\n cite Cited:%key%\nend\n",
        )
        .unwrap();
        let math = inset("Formula $\\samplemacro$", "");
        let text = math + &citation("cite", &name, "");
        let item = layout("Standard", &text);
        let child = mini_lyx("\\textclass article\n", &item);
        fs::write(work.path().join("child.lyx"), child).unwrap();
        let input = inset(
            "CommandInset include",
            "LatexCommand input\nfilename \"child.lyx\"\n",
        );
        let input = layout("Standard", &input).repeat(times);
        let body = if before { item + &input } else { input + &item };
        let source = mini_lyx(
            &format!(
                "\\textclass article\n\\cite_engine local\n\\begin_preamble\n\\newcommand{{\\samplemacro}}{{{digit}}}\n\\end_preamble\n"
            ),
            &body,
        );
        let html = render_live_html(
            &parse(&source, false).unwrap(),
            LiveRenderOptions {
                file_path: Some(work.path().join("root.lyx")),
                layouts_dir: Some(layouts),
                ..Default::default()
            },
        )
        .unwrap()
        .html;
        prop_assert_eq!(
            labels(&html),
            vec![format!("Cited:{name}"); times + 1],
            "{}",
            html
        );
        prop_assert_eq!(
            html.matches(&format!("<mn>{digit}</mn>")).count(),
            times + 1,
            "{}",
            html
        );
    }

    // LyX 2.5 InsetCitation::forOutliner uses the work-area label,
    // clipping long labels in the middle, including non-ASCII characters.
    #[test]
    fn citation_titles_share_bibliography_data_and_shorten_the_middle(
        keys in prop::collection::vec(0..6usize, 1..13),
        year in 1970..2090usize,
        surname in "[A-Za-zé字]{1,13}",
    ) {
        let engine = "CiteFormat default\n!part %abbrvciteauthor% %year%{%next%[[, %!part%]]}\ncite [%!part%]\nend\n";
        let bib = (0..6)
            .map(|i| {
                format!(
                    "@book{{k{i}, author={{{surname}{i}, A}},year={}}}\n",
                    year + i
                )
            })
            .collect::<String>();
        let raw = keys
            .iter()
            .map(|i| format!("k{i}"))
            .collect::<Vec<_>>()
            .join(",");
        let cite = citation("cite", &raw, "");
        let (html, outline) = rendered(engine, "authoryear", &cite, &bib, "Section");
        let expected = format!(
            "[{}]",
            keys.iter()
                .map(|i| format!("{surname}{i} {}", year + i))
                .collect::<Vec<_>>()
                .join(", ")
        );
        prop_assert_eq!(labels(&html), vec![&expected]);
        let chars = expected.chars().collect::<Vec<_>>();
        let title = if chars.len() > 45 {
            chars[..21].iter().collect::<String>()
                + "…"
                + &chars[chars.len() - 22..].iter().collect::<String>()
        } else {
            expected
        };
        prop_assert_eq!(outline, vec![title]);
    }

    // -E xhtml with deleted and private citations lists only the
    // active keys, even though both hidden chips still need their names.
    #[test]
    fn removed_or_private_citations_do_not_extend_the_cited_list(
        states in prop::collection::vec(0..3u8, 1..11),
        year in 1970..2090usize,
    ) {
        let engine = "CiteFormat default\ncite %year%\nend\n";
        let mut text = String::new();
        let mut bib = String::new();
        let mut visible = Vec::new();
        let mut all = Vec::new();
        for (i, state) in states.into_iter().chain([0, 1, 2]).enumerate() {
            let key = format!("article{i}");
            let n = year + i;
            bib.push_str(&format!("@book{{{key},author={{Author, A}},year={n}}}\n"));
            let cite = citation("cite", &key, "");
            all.push(n.to_string());
            match state {
                0 => {
                    text.push_str(&cite);
                    visible.push(key);
                }
                1 => text.push_str(&format!(
                    "\\change_deleted 1 9000\n{cite}\\change_unchanged\n"
                )),
                _ => text.push_str(&plain_inset("Note Note", &cite)),
            }
        }
        let html = chips(engine, "default", &text, &bib);
        prop_assert_eq!(labels(&html), all);
        let listed = html
            .split("class=\"bibtexentry\" id=\"LyXCite-")
            .skip(1)
            .map(|entry| entry.split_once('"').unwrap().0)
            .collect::<Vec<_>>();
        prop_assert_eq!(listed, visible);
    }
}
