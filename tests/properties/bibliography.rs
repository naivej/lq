use super::*;
use lq::{format_bibliography_entry, parse_bibtex};
use proptest::prelude::*;

proptest! {
    #![proptest_config(crate::common::property_cases(256))]

    #[test]
    fn names_dates_and_html_survive_unicode_and_punctuation(
        first in "É[Α-Ωéñ中🤓A-Z]{1,7}",
        family in "[a-zé中]{1,8}",
        year in 1000..3000u32,
        explicit_year in any::<bool>(),
        braces in any::<bool>(),
        authors in 1..5usize,
        dashes in 1..=2usize,
    ) {
        let (l, r) = if braces { ('{', '}') } else { ('(', ')') };
        let names = vec![format!("{first} {family}"); authors].join(" aNd ");
        let expected_year = year.to_string();
        let date = if explicit_year {
            format!("year={year}, date=\"1998-01-05\"")
        } else {
            format!("year={{forthcoming}}, date=\"{year}-01-05\"")
        };
        let entry = format!(
            "@ArTiClE{l}paper, AUTHOR = {{{names}}}, title = {{A {{nested}} <tag> & {{x}}}}, \
            {date}, pages={{20{}23}}, journaltitle={{Fallback}}, journal={{Real}}, {r}",
            "-".repeat(dashes)
        );
        let entries = parse_bibtex(&entry);
        prop_assert_eq!(entries.len(), 1);
        let item = &entries[0];
        prop_assert_eq!(item.year.as_deref(), Some(expected_year.as_str()));
        prop_assert_eq!(item.type_.as_deref(), Some("article"));
        prop_assert_eq!(item.journal.as_deref(), Some("Real"));
        let html = format_bibliography_entry(item);
        prop_assert!(html.starts_with(&format!("{family}, {first}")), "{}", html);
        prop_assert_eq!(html.contains("et al."), authors > 2);
        prop_assert!(html.contains("A nested &lt;tag&gt; &amp; x"));
        prop_assert!(html.contains("20–23"));
    }

    #[test]
    fn a_malformed_field_does_not_hide_later_siblings(
        ignored in prop::sample::select(vec![
            "bad",
            "invalid field = {a,year={1000}}",
            "bad=",
            "bad = #",
        ]),
        year in 1950..2100usize,
        name in "[A-Za-zé]{1,9}",
    ) {
        let entry =
            format!("@book{{k,title={{Earlier}}, {ignored},author={{{name}}},year={year}}}");
        let records = parse_bibtex(&entry);
        prop_assert_eq!(records.len(), 1);
        prop_assert_eq!(records[0].title.as_deref(), Some("Earlier"));
        prop_assert_eq!(&records[0].year, &Some(year.to_string()));
        prop_assert_eq!(&records[0].author, &Some(name));
    }

    // Official LyX 2.5.0 exported a book by Cheng, Greg with title True title
    // and year 2008 even though its note began with author = {Wrong},
    // title = {False title}, year=1900. The note is a single field.
    #[test]
    fn field_names_inside_values_never_shadow_or_create_other_fields(
        year in 2001..2099usize,
        title in "[a-zA-Z é]{1,15}",
        quoted in any::<bool>(),
        note_first in any::<bool>(),
        has_author in any::<bool>(),
    ) {
        let title = format!(
            "True{}!",
            title.split_whitespace().collect::<Vec<_>>().join(" ")
        );
        let note = "author = {Wrong}, title = {False title}, year=1900, journal={Ghost}";
        let meta = if quoted {
            format!("note = \"{note}\"")
        } else {
            format!("note = {{{note}}}")
        };
        let author = if has_author {
            "author={Cheng, Greg},"
        } else {
            ""
        };
        let actual = format!("{author}title={{{title}}},year={year}");
        let fields = if note_first {
            format!("{meta},{actual}")
        } else {
            format!("{actual},{meta}")
        };
        let data = parse_bibtex(&format!("@book{{item,{fields}}}"));
        prop_assert_eq!(data.len(), 1);
        prop_assert_eq!(&data[0].title, &Some(title));
        prop_assert_eq!(&data[0].year, &Some(year.to_string()));
        prop_assert_eq!(
            data[0].author.as_deref(),
            has_author.then_some("Cheng, Greg")
        );
        prop_assert!(data[0].journal.is_none());
    }
}

proptest! {
    #![proptest_config(crate::common::property_cases(12))]

    #[test]
    fn duplicate_keys_keep_first_position_and_search_the_last_record(
        keys in prop::collection::vec(0..10usize, 2..22),
        rank in any::<usize>(),
        year in 1700..2100u32,
        ext in prop::sample::select(vec!["bib", "BIB", "Bib"]),
    ) {
        let work = WorkDir::new();
        let mut expected = Vec::new();
        let mut raw = String::from("% @article{ignore}\n@comment @book{ignore}\n");
        for (i, key) in keys.iter().enumerate() {
            if !expected.contains(key) {
                expected.push(*key);
            }
            raw.push_str(&format!(
                "@book{{k{key}, author={{François Hébert}},title={{Étude [v{i}]}},year={year}}}\n"
            ));
        }
        let file = write_temp_file(&work, &format!("ma base.{ext}"), &raw);
        let entries = bib_data(&file, &[]);
        prop_assert_eq!(entries.len(), expected.len());
        for (item, k) in entries.iter().zip(expected) {
            let last = keys.iter().rposition(|&x| x == k).unwrap();
            prop_assert_eq!(&item["key"], &format!("k{k}"));
            prop_assert_eq!(&item["title"], &format!("Étude [v{last}]"));
        }
        let slot = rank % keys.len();
        let needle = format!("FRANÇOIS étude [v{slot}] {year}");
        let matches = bib_data(&file, &["--search", &needle]);
        prop_assert_eq!(
            matches.len(),
            usize::from(!keys[slot + 1..].contains(&keys[slot]))
        );
        if let Some(found) = matches.first() {
            prop_assert_eq!(&found["key"], &format!("k{}", keys[slot]));
        }
    }

    #[test]
    fn relative_companions_agree_across_bib_preview_and_audit(
        suffix in prop::sample::select(vec![".v2", ".bst", ".part.1", ".draft"]),
        stem in "[A-Za-z0-9]{1,7}",
        explicit in any::<bool>(),
        fault in 0..3usize,
    ) {
        let work = WorkDir::new();
        fs::create_dir(work.path().join("dir.with.dots")).unwrap();
        fs::create_dir(work.path().join("paper")).unwrap();
        let name = format!("dir.with.dots/étude %26 {stem}{suffix}");
        let database = write_temp_file(
            &work,
            &format!("{name}.bib"),
            "@book{alpha, title={Companion source}, author={Moreau, François}, year={2026}}\n",
        );
        // An absent .bst is a style. When testing a missing database use
        // the explicit .bib suffix to distinguish that case.
        let ext = if explicit || (suffix == ".bst" && fault == 0) {
            ".bib"
        } else {
            ""
        };
        let doc = lyx_with_bibfiles(&format!(" ignored.bst, ../{name}{ext} ")).replace(
            "A citation.",
            "\\begin_inset CommandInset citation\nLatexCommand cite\nkey \"alpha,absent,alpha\"\n\\end_inset");
        let paper = write_temp_file(&work, "paper/manuscript.lyx", &doc);
        let path = common::path_arg(&paper);
        prop_assert_eq!(bib_data(&database, &[]), bib_data(&paper, &[]));
        let preview = json_stdout(&run_cli(&["preview", path]));
        let html = preview["html"].as_str().unwrap();
        prop_assert_eq!(html.matches("class=\"citation\"").count(), 1);
        prop_assert_eq!(html.matches("Companion source").count(), 1);
        let audit = json_stdout(&run_cli(&["outline", path, "brokenrefs"]));
        prop_assert_eq!(&audit["coverage"]["unscanned"], &json!([]));
        prop_assert_eq!(&audit["items"][0]["status"], "missing");
        prop_assert_eq!(&audit["items"][0]["key"], "absent");
        let reason = match fault {
            0 => {
                fs::remove_file(&database).unwrap();
                "missing"
            }
            1 => {
                fs::write(&database, [0xff, 0x80]).unwrap();
                "unreadable"
            }
            _ => {
                fs::write(&database, "@book{alpha,title={Kept},broken}\n").unwrap();
                "parse_error"
            }
        };
        if fault < 2 {
            let out = run_bib(&paper, &[]);
            prop_assert_eq!(&json_stdout(&out)["code"], "BIB_READ_ERROR");
            let preview = json_stdout(&run_cli(&["preview", path]));
            let warnings = common::json_warnings(&preview);
            prop_assert!(
                warnings
                    .iter()
                    .any(|w| w.contains(&stem) && w.contains(".bib"))
            );
            prop_assert!(!warnings.iter().any(|w| w.contains("ignored.bst")));
        }
        let audit = json_stdout(&run_cli(&["outline", path, "brokenrefs"]));
        let gap = &audit["coverage"]["unscanned"][0];
        prop_assert_eq!(&gap["reason"], reason, "{}", audit);
        prop_assert!(
            audit["items"]
                .as_array()
                .unwrap()
                .iter()
                .all(|item| item["status"] == "unverified")
        );
    }

    // In the official LyX 2.5.0 work area [#beta, #alpha, #gamma, #alpha]
    // is one citation and the bibliography is a single inset. For Preview's
    // expanded list use the XHTML order observed on that document. Cited
    // books were Cheng 2005, Cheng 2008, Zebra 2000. All entries used keys.
    #[test]
    fn cited_lists_are_stable_unique_and_independent_of_chip_and_database_order(
        keys in prop::collection::vec(0..8usize, 2..17),
        rotation in 0..8usize,
        all in any::<bool>(),
    ) {
        let work = WorkDir::new();
        let mut records: Vec<_> = (0..8)
            .map(|i| {
                format!(
                    "@book{{k{i},author={{Family{}, First}},year={},title={{Book {i}}}}}\n",
                    i % 2,
                    2010 - i / 2
                )
            })
            .collect();
        records.rotate_left(rotation);
        let database = write_temp_file(&work, "refs.bib", &records.concat());
        let chip = keys
            .iter()
            .map(|i| format!("k{i}"))
            .collect::<Vec<_>>()
            .join(",");
        let paper = lyx_with_bibfiles("refs").replace("A citation.",&format!(
            "\\begin_inset CommandInset citation\nLatexCommand cite\nkey \"{chip}\"\n\\end_inset"
        )).replace("btPrintAll",if all {"btPrintAll"} else {"btPrintCited"});
        let path = write_temp_file(&work, "paper.lyx", &paper);
        let render = || {
            json_stdout(&run_cli(&["preview", common::path_arg(&path)]))["html"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        let page = render();
        let mut expected: Vec<_> = (0..8).filter(|i| all || keys.contains(i)).collect();
        if !all {
            expected.sort_by_key(|i| (*i % 2, 2010 - *i / 2));
        }
        let ids: Vec<_> = page
            .split("id=\"LyXCite-k")
            .skip(1)
            .map(|s| s.split('"').next().unwrap().parse::<usize>().unwrap())
            .collect();
        prop_assert_eq!(ids, expected);
        prop_assert_eq!(page.matches("class=\"citation\"").count(), 1);
        records.reverse();
        fs::write(&database, records.concat()).unwrap();
        prop_assert_eq!(render(), page);
    }

    #[test]
    fn cited_only_still_resolves_chips_inside_notes_and_children(
        year in 1950..2050u32,
        suffix in "[a-z]{1,8}",
        include in any::<bool>(),
    ) {
        let work = WorkDir::new();
        write_temp_file(
            &work,
            "refs.bib",
            &format!(
                "@book{{k{suffix},author={{Surname, Ava}},year={year},title={{Unused source}}}}\n"
            ),
        );
        let citation = format!(
            "\\begin_inset CommandInset citation\nLatexCommand cite\nkey \"k{suffix}\"\n\\end_inset"
        );
        let inset = if include {
            write_temp_file(
                &work,
                "child.lyx",
                &format!(
                    "#LyX\n\\begin_document\n\\begin_header\n\\end_header\n\\begin_body\n\\begin_layout Standard\n{citation}\n\\end_layout\n\\end_body\n\\end_document\n"
                ),
            );
            "\\begin_inset CommandInset include\nLatexCommand input\nfilename \"child.lyx\"\n\\end_inset".to_owned()
        } else {
            format!(
                "\\begin_inset Note Note\nstatus open\n\\begin_layout Plain Layout\n{citation}\n\\end_layout\n\\end_inset"
            )
        };
        let paper = lyx_with_bibfiles("refs")
            .replace("A citation.", &inset)
            .replace("btPrintAll", "btPrintCited");
        let path = write_temp_file(&work, "paper.lyx", &paper);
        // No installed cite engine is needed for the author-year fallback.
        let doc = lq::parse(&paper, false).unwrap();
        let result = lq::build_live_response(&path, &doc, &paper, None, Some(work.path()), None)
            .unwrap()
            .response;
        prop_assert!(
            result.html.contains(&format!("Surname {year}")),
            "{}",
            result.html
        );
        if !include {
            prop_assert!(!result.html.contains("Unused source"));
        }
    }

    #[test]
    fn overlapping_databases_apply_all_search_terms_to_the_final_cleaned_fields(
        batches in prop::collection::vec(prop::collection::vec(0..6usize, 1..8), 1..5),
        slot in any::<usize>(),
        before in any::<bool>(),
    ) {
        let work = WorkDir::new();
        let mut names = Vec::new();
        let mut keys = Vec::new();
        let mut last = [0; 6];
        let mut written = Vec::new();
        for (batch, ids) in batches.iter().enumerate() {
            let mut raw = String::new();
            for &id in ids {
                let n = written.len();
                if !keys.contains(&id) {
                    keys.push(id);
                }
                last[id] = n;
                written.push(id);
                raw.push_str(&format!(
                    "@Article{{k{id},title={{V{{{n}}} [Σ] and \\LaTeX{{}}}}, AUTHOR={{Hébert}}, date={{2025-04}}, \
                     abstract={{ignore}}, journal={{Journal {n}}},pages={{1--8}},doi={{onlydoi{n}}}}}\n"
                ));
            }
            let name = format!("library {batch}");
            write_temp_file(&work, &format!("{name}.bib"), &raw);
            names.push(name);
        }
        let source = lyx_with_bibfiles(&names.join(","));
        let file = write_temp_file(&work, "study.lyx", &source);
        let all = bib_data(&file, &[]);
        prop_assert_eq!(all.len(), keys.len());
        for (&id, entry) in keys.iter().zip(&all) {
            prop_assert_eq!(&entry["key"], &format!("k{id}"));
            prop_assert_eq!(&entry["doi"], &format!("onlydoi{}", last[id]));
            prop_assert_eq!(&entry["journal"], &format!("Journal {}", last[id]));
            prop_assert_eq!(&entry["pages"], "1–8");
            prop_assert_eq!(&entry["year"], "2025");
        }
        let id = written[slot % written.len()];
        let n = if before {
            slot % written.len()
        } else {
            last[id]
        };
        let search = format!("HÉBERT 2025 [ς] latex k{id} v{n} [ς]");
        let matches = bib_data(&file, &["--search", &search]);
        let expected: Vec<_> = all
            .into_iter()
            .filter(|row| {
                row["key"] == format!("k{id}")
                    && row["title"].as_str().unwrap().starts_with(&format!("V{n}"))
            })
            .collect();
        prop_assert_eq!(matches, expected);
        let metadata = bib_data(&file, &["--search", "onlydoi"]);
        prop_assert!(metadata.is_empty());
    }

    #[test]
    fn a_late_unreadable_database_never_prints_a_partial_list(
        copies in 1..8usize,
        byte in 0xf5u8..=255,
        missing in any::<bool>(),
    ) {
        let work = WorkDir::new();
        write_temp_file(&work, "ok.bib", &"@book{a,title={A}}\n".repeat(copies));
        if !missing {
            fs::write(work.path().join("late.bib"), [byte]).unwrap();
        }
        let doc = lyx_with_bibfiles("ok,late");
        let file = write_temp_file(&work, "late.lyx", &doc);
        let out = run_bib(&file, &["--search", "a"]);
        prop_assert_eq!(out.code, 1);
        let response = json_stdout(&out);
        prop_assert_eq!(&response["code"], "BIB_READ_ERROR");
        prop_assert!(response["message"].as_str().unwrap().contains("late.bib"));
        prop_assert!(response.get("data").is_none());
    }

    #[test]
    fn document_lookup_finds_only_bibliography_parameters_before_nested_blocks(
        padding in prop::sample::select(vec![0usize, 262_100, 524_160, 320_000]),
        paragraphs in 0..30usize,
        depth in 0..5usize,
        property in any::<bool>(),
        damaged in any::<bool>(),
        crlf in any::<bool>(),
    ) {
        let work = WorkDir::new();
        write_temp_file(&work, "good.bib", "@Book{alpha, title={Real database}}\n");
        let mut source = lyx_with_bibfiles("good")
            .replace("A citation.", &format!(
                "{}{}bibfiles \"missing\"\n{}",
                "bibfiles \"other\"\n".repeat(paragraphs),
                "\\begin_inset Foot\nstatus open\n\\begin_layout Plain Layout\n".repeat(depth),
                "\\end_layout\n\\end_inset\n".repeat(depth)
            ))
            .replace("\\end_inset\n\\end_layout\n\\end_body",
                "\\begin_layout Plain Layout\nbibfiles \"later\"\n\\end_layout\n\\end_inset\n\\end_layout\n\\end_body");
        source = source.replace(
            "LatexCommand bibtex",
            &format!(
                "LatexCommand bibtex\n{}\n{}",
                " ".repeat(padding / 2),
                "x".repeat(padding - padding / 2)
            ),
        );
        if property {
            source = source.replace("bibfiles \"good\"", "\\bibfiles good");
        }
        if damaged {
            source = source.replace("\\end_body", "\\end_inset\n\\end_body");
        }
        if crlf {
            source = source.replace('\n', "\r\n");
        }
        let file = write_temp_file(&work, "doc.lyx", &source);
        let result = run_bib(&file, &[]);
        let response = json_stdout(&result);
        if damaged {
            prop_assert_eq!(&response["code"], "PARSE_ERROR", "{}", response);
            prop_assert!(response.get("data").is_none());
        } else {
            prop_assert_eq!(&response["data"][0]["key"], "alpha", "{}", response);
        }
    }
}
