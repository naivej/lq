use super::*;

// Keep the engine fixture self-contained so CI exercises CiteFormat even
// on a machine with no LyX installation. One input inset owns one chip.
fn chips(engine: &str, ty: &str, paragraphs: &str, bib: &str) -> String {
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
        &layout("Standard", &format!("{paragraphs}{refs}")),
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
    render.html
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
}
