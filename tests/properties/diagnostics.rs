use super::*;

proptest! {
    #![proptest_config(crate::common::property_cases(32))]

    #[test]
    fn warnings_and_navigation_diagnostics_keep_first_occurrence_and_every_fallback(
        choices in prop::collection::vec((0..12usize, any::<bool>()), 2..48),
        missing_class in any::<bool>(),
    ) {
        let work = WorkDir::new();
        fs::write(work.path().join("article.layout"), "Style Standard\nEnd\n").unwrap();
        let mut expected = Vec::new();
        let mut unknown = Vec::new();
        let mut body = String::new();
        let mut seen = HashSet::new();
        let mut count = 0;
        for (i, &(n, is_input)) in choices.iter().enumerate() {
            let name = format!("Custom{n}字");
            let item = if is_input {
                if seen.insert((n, true)) {
                    expected.push(format!("Could not read included file '{name}.lyx'."));
                }
                inset(
                    "CommandInset include",
                    &format!("LatexCommand input\nfilename \"{name}.lyx\"\n"),
                )
            } else {
                if seen.insert((n, false)) {
                    let msg = format!("Unknown inset '{name}' rendered as an escaped fallback.");
                    unknown.push(msg);
                }
                count += 1;
                plain_inset(&name, &format!("Word{i}X <&>"))
            };
            body.push_str(&layout("Standard", &item));
        }
        let class = if missing_class { "missing" } else { "article" };
        let source = mini_lyx(&format!("\\textclass {class}\n"), &body);
        let ast = parse(&source, false).unwrap();
        let result = build_live_response(
            &work.path().join("report.lyx"),
            &ast,
            &source,
            None,
            Some(work.path()),
            Some(&hash_text(&source)),
        )
        .unwrap();
        let reports = &result.response.diagnostics;
        let offset = usize::from(missing_class);
        if missing_class {
            prop_assert_eq!(&reports[0].code, "TEXTCLASS_FALLBACK");
            prop_assert_eq!(&reports[0].message, &result.warnings[0]);
        }
        // Include failures are known as soon as the navigation index
        // is built. The second phase emits the unknown inset fallbacks.
        expected.extend(unknown.iter().cloned());
        prop_assert_eq!(&result.warnings[offset..], &expected);
        prop_assert_eq!(unknown_inset_messages(&result.response), unknown);
        prop_assert_eq!(
            result
                .response
                .html
                .matches("class=\"unknown-inset\"")
                .count(),
            count
        );
        prop_assert_eq!(result.response.html.matches("&lt;&amp;&gt;").count(), count);
    }
}
