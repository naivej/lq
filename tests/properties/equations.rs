//! Generated saved equations checked across the two products. The LyX
//! 2.5.1 XHTML reference for a labelled equation, a group with two
//! numbered rows and a separate equation, then an alignment with a tag
//! and a suppressed row gave (1), (2a), (2b), (2c), (3), (4) in eqrefs.
use super::*;

fn formula(env: &str, rows: &[String]) -> String {
    let cols = if env.ends_with("at") { "{1}" } else { "" };
    let lines = rows.join("\\\\\n");
    inset(
        "Formula",
        &format!("\\begin{{{env}}}{cols}\n{lines}\n\\end{{{env}}}\n"),
    )
}

fn eqref(key: &str) -> String {
    inset(
        "CommandInset ref",
        &format!("LatexCommand eqref\nreference \"{key}\"\n"),
    )
}

fn row_numbers<'a>(entries: &'a Value, rows: &mut Vec<&'a str>) {
    for entry in entries.as_array().unwrap() {
        if entry["children"].is_array() {
            row_numbers(&entry["children"], rows);
        } else {
            rows.push(entry["number"].as_str().unwrap());
        }
    }
}

proptest! {
    #![proptest_config(crate::common::property_cases(12))]

    // 1d5d038, 2e669d9, 2e00739 and af6f946. A group steps once.
    // A suppressed row steps neither the counter nor the sub-letter.
    #[test]
    fn subequation_letters_row_numbers_links_and_display_tags_agree(
        rows in prop::collection::vec(0..5usize, 2..12),
        env in prop::sample::select(vec![
            "align",
            "gather",
            "eqnarray",
            "xalignat",
            "xxalignat",
            "alignat",
            "flalign",
            "multline",
        ]),
        before in 0..4usize,
        grouped in any::<bool>(),
        tags in any::<bool>(),
        class in prop::sample::select(vec!["article", "book", "scrbook"]),
        forward in any::<bool>(),
    ) {
        let session = MutationSession::new();
        // LyX 2.5.1 uses the chapter prefix for KOMA-Script Book,
        // while the standard Book layout counts equations globally.
        let prefix = if class == "scrbook" { "1." } else { "" };
        let mut body = if class != "article" {
            layout("Chapter", "Introduction\n")
        } else {
            String::new()
        };
        let mut text = inset("Formula $q=p$", "") + &inset("Formula \\[X\\]", "");
        let mut numbers = vec![String::new()];
        let mut reference_numbers = Vec::new();
        let mut refs = String::new();
        let mut labels = Vec::new();
        let mut eqnos = Vec::new();
        for n in 1..=before {
            text.push_str(&formula("equation", &["a=b".into()]));
            numbers.push(format!("{prefix}{n}"));
            reference_numbers.push(format!("{prefix}{n}"));
            eqnos.push(format!("({prefix}{n})"));
        }
        let mut content = Vec::new();
        let mut total = before + usize::from(grouped);
        let mut letter = 0u8;
        let mut next = || {
            if grouped {
                letter += 1;
                format!("{prefix}{total}{}", (b'a' + letter - 1) as char)
            } else {
                total += 1;
                format!("{prefix}{total}")
            }
        };
        for (i, &form) in rows.iter().enumerate() {
            let op = match env {
                "eqnarray" => "&=&",
                "multline" | "gather" => "=",
                _ => "&=",
            };
            let mut plain = format!("x{op}{i}");
            if env == "multline" && i + 1 < rows.len() {
                numbers.push(String::new());
            } else if matches!(form, 1 | 2) {
                plain.push_str(if form == 1 { "\\notag" } else { "\\nonumber" });
                numbers.push(String::new());
            } else {
                let key = format!("eq:r{i}");
                plain.push_str(&format!("\\label{{{key}}}"));
                let counter = next();
                let mut display = counter.clone();
                if tags && form >= 3 {
                    let star = if form == 4 { "*" } else { "" };
                    display = format!("T{i}");
                    plain.push_str(&format!("\\tag{star}{{{display}}}"));
                }
                numbers.push(display.clone());
                reference_numbers.push(counter.clone());
                refs.push_str(&eqref(&key));
                let shown = if tags && form == 4 {
                    display.clone()
                } else {
                    format!("({display})")
                };
                eqnos.push(shown.clone());
                labels.push((key, display, shown, counter));
            }
            content.push(plain);
        }
        let group = formula(env, &content) + &formula("equation", &["u=v".into()]);
        let extra = next();
        numbers.push(extra.clone());
        reference_numbers.push(extra.clone());
        eqnos.push(format!("({extra})"));
        if grouped {
            text.push_str(&inset("Flex Subequations", &layout("Plain Layout", &group)));
        } else {
            text.push_str(&group);
        }
        text.push_str(&formula("equation*", &["q=r".into()]));
        numbers.push(String::new());
        text.push_str(&formula("equation", &["k=j".into()]));
        let last = format!("{prefix}{}", total + 1);
        numbers.push(last.clone());
        reference_numbers.push(last.clone());
        eqnos.push(format!("({last})"));
        if forward {
            body.push_str(&layout("Standard", &refs));
        }
        body.push_str(&layout("Standard", &text));
        if !forward {
            body.push_str(&layout("Standard", &refs));
        }
        let header = format!("\\textclass {class}\n\\begin_modules\nsubequations\n\\end_modules\n");
        let file = session.write_lyx("equations.lyx", &body, &header);
        let report = outline(&session, &file, &["equation"]);
        let mut actual = Vec::new();
        row_numbers(&report["items"], &mut actual);
        prop_assert_eq!(actual, numbers, "{} in {}", report, body);
        let preview = session.run(&["preview", file.to_str().unwrap()]);
        let html = preview["html"].as_str().unwrap();
        let nav = preview["navigate"]["equations"].as_array().unwrap();
        let linked: Vec<_> = nav.iter().map(|v| v["number"].as_str().unwrap()).collect();
        prop_assert_eq!(
            linked,
            reference_numbers,
            "{} in {}",
            preview["navigate"],
            body
        );
        let rendered: Vec<_> = html
            .split("class=\"eqno\">")
            .skip(1)
            .map(|x| x.split_once("</span>").unwrap().0)
            .collect();
        prop_assert_eq!(rendered, eqnos, "{}", html);
        let audit = outline(&session, &file, &["label"]);
        let definitions = audit["labels"].as_array().unwrap();
        prop_assert_eq!(definitions.len(), labels.len());
        for (row, (key, display, shown, counter)) in definitions.iter().zip(labels) {
            prop_assert_eq!(&row["key"], &key);
            prop_assert_eq!(&row["number"], &display);
            prop_assert_eq!(&row["display"], &shown);
            prop_assert_eq!(&row["references"][0]["cmd"], "eqref");
            let target = nav.iter().find(|v| v["name"] == key).unwrap()["id"]
                .as_str()
                .unwrap();
            let anchor = format!("href=\"#{target}\">({counter})</a>");
            prop_assert!(html.contains(&anchor), "{} in {}", anchor, html);
        }
    }
}
