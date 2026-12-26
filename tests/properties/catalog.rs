//! DL038–039 and DL133. The nested controls and the generated lists
//! share saved text, but have separate owners and destinations.
use super::*;

fn index_term(text: &str) -> String {
    inset(
        "Index idx",
        &format!(
            "range none\npageformat default\nstatus collapsed\n\n{}",
            layout("Plain Layout", text)
        ),
    )
}

fn print_index() -> String {
    layout(
        "Standard",
        &inset(
            "CommandInset index_print",
            "LatexCommand printindex\ntype \"idx\"\n",
        ),
    )
}

fn print_symbols() -> String {
    layout(
        "Standard",
        &inset(
            "CommandInset nomencl_print",
            "LatexCommand printnomenclature\nset_width \"auto\"\n",
        ),
    )
}

fn symbol(text: &str, sort: Option<&str>, description: &str) -> String {
    let sort = sort
        .map(|s| plain_inset("Argument 1", s))
        .unwrap_or_default();
    plain_inset(
        "Nomenclature",
        &format!(
            "{text}\n{sort}{}",
            plain_inset("Argument post:1", description)
        ),
    )
}

fn parameter() -> impl Strategy<Value = &'static str> {
    prop::sample::select(vec![
        "range",
        "status",
        "LatexCommand",
        "name",
        "LatexName",
        "type",
        "literal",
        "pageformat",
        "labelwidthstring",
    ])
}

proptest! {
    #![proptest_config(crate::common::property_cases(28))]

    // LyX 2.5 XHTML retains "status report", "range of values" and
    // "name for Z". Only text outside the paragraph is inset metadata.
    #[test]
    fn parameter_words_are_prose_in_layouts_and_omitted_outside(
        prefix in parameter(),
        noun in "[a-zé字]{1,14}",
        use_short in any::<bool>(),
    ) {
        let term = format!("{prefix} {noun}");
        let short = if use_short {
            plain_inset("Argument 1", &term)
        } else {
            String::new()
        };
        let title = if use_short { "expanded heading" } else { &term };
        let lump = format!(
            "{short}{title}\n{}\n{}",
            index_term(&term),
            symbol("Z", None, &term)
        );
        let body = layout("Section", &lump) + &print_index() + &print_symbols();
        let (_, response) = render("", &body);
        prop_assert_eq!(&response.outline[0].text, &term);
        let lists = response
            .html
            .split_once("<details class=\"generated-list")
            .unwrap()
            .1;
        prop_assert!(lists.contains(&format!("<li>{term} — ")), "{}", lists);
        prop_assert!(lists.contains(&format!("<dd>{term}</dd>")), "{}", lists);
        for meta in ["range none", "pageformat default", "status collapsed"] {
            prop_assert!(!lists.contains(meta) || term == meta);
        }
    }

    #[test]
    fn nested_sort_argument_never_overwrites_the_short_title(
        name in "[A-Z][a-z]{0,8}",
        sort in "[a-z]{1,9}",
        short in prop::option::of("[A-Z]{3,8}"),
        before in any::<bool>(),
    ) {
        let nested = symbol("Z", Some(&sort), "Length");
        let title = short
            .as_ref()
            .map(|s| plain_inset("Argument 1", s))
            .unwrap_or_default();
        let contents = if before {
            format!("{nested}{name}\n{title}")
        } else {
            format!("{title}{name}\n{nested}")
        };
        let (_, response) = render("", &layout("Section", &contents));
        prop_assert_eq!(&response.outline[0].text, short.as_ref().unwrap_or(&name));
        prop_assert!(response.html.contains(">Nom</summary>"));
        prop_assert!(response.html.contains(">Sort as</summary>"));
        prop_assert!(response.html.contains(">Description</summary>"));
        prop_assert_eq!(
            response.html.matches(">Short Title</summary>").count(),
            usize::from(short.is_some())
        );
    }

    // LyX uses the symbol itself when Sort as is empty. Retain distinct
    // occurrence anchors when two copies have the same sort key.
    #[test]
    fn nomenclature_sorts_by_prefix_or_symbol_and_keeps_repeated_links(
        symbols in prop::collection::vec(("[A-F]", prop::option::of("[A-F]")), 2..20),
        first in any::<bool>(),
    ) {
        let mut occurrences = String::new();
        let mut order = Vec::new();
        for (i, (text, sort)) in symbols.iter().enumerate() {
            occurrences.push_str(&layout(
                "Standard",
                &symbol(text, sort.as_deref(), &format!("Units{i}")),
            ));
            order.push((sort.as_ref().unwrap_or(text), i, text));
        }
        let mut body = print_symbols();
        if first {
            body.push_str(&occurrences);
        } else {
            body.insert_str(0, &occurrences);
        }
        let (_, response) = render("", &body);
        order.sort();
        let html = &response.html;
        let mut links = HashSet::new();
        let mut items = html.split("<dt><a class=\"nomencl\" href=\"#").skip(1);
        for (_, i, text) in order {
            let (id, row) = items.next().unwrap().split_once("\">").unwrap();
            prop_assert!(
                row.starts_with(&format!("{text}</a></dt><dd>Units{i}</dd>")),
                "{}",
                row
            );
            prop_assert!(links.insert(id));
            prop_assert_eq!(html.matches(&format!("id=\"{id}\"")).count(), 1);
        }
        prop_assert!(items.next().is_none());
    }

    #[test]
    fn repeated_index_terms_link_in_document_order_after_alphabetic_grouping(
        names in prop::collection::vec(("[abc]", prop::option::of("[XY]")), 2..25),
        first in any::<bool>(),
        copies in 1..4usize,
    ) {
        let mut terms = String::new();
        let mut groups = std::collections::BTreeMap::<String, Vec<usize>>::new();
        for (i, (name, part)) in names.iter().enumerate() {
            let mut entry = name.clone();
            let mut title = name.clone();
            if let Some(p) = part {
                entry.push('\n');
                entry.push_str(&plain_inset("IndexMacro subentry", p));
                title.push_str(&format!(", {p}"));
            }
            terms.push_str(&layout("Standard", &index_term(&entry)));
            groups.entry(title).or_default().push(i);
        }
        let mut body = print_index().repeat(copies);
        if first {
            body.push_str(&terms);
        } else {
            body.insert_str(0, &terms);
        }
        let (_, response) = render("", &body);
        let html = &response.html;
        prop_assert_eq!(html.matches(">Idx</summary>").count(), names.len());
        prop_assert_eq!(
            html.matches(">Subentry</summary>").count(),
            names.iter().filter(|x| x.1.is_some()).count()
        );
        let anchors: Vec<_> = html
            .split("<a id=\"idx-")
            .skip(1)
            .map(|s| s.split_once('"').unwrap().0)
            .collect();
        prop_assert_eq!(anchors.len(), names.len());
        let mut expected = String::new();
        for (title, indices) in groups {
            let links: Vec<_> = indices
                .iter()
                .enumerate()
                .map(|(i, &source)| format!("<a href=\"#idx-{}\">{}</a>", anchors[source], i + 1))
                .collect();
            expected.push_str(&format!("<li>{title} — {}</li>", links.join(", ")));
        }
        prop_assert_eq!(html.matches(&expected).count(), copies);
    }

    #[test]
    fn index_cross_references_are_distinct_from_literally_named_terms(
        term in "[a-z]{2,10}",
        other in "[A-Z]{1,6}",
        before in any::<bool>(),
        also in any::<bool>(),
    ) {
        let (kind, summary) = if also {
            ("seealso", "See also")
        } else {
            ("see", "See")
        };
        let reference = index_term(&format!(
            "{term}\n{}",
            plain_inset(&format!("IndexMacro {kind}"), &other)
        ));
        let literal = format!("{term}::see::{other}");
        let text = index_term(&literal);
        let entries = if before {
            reference + &text
        } else {
            text + &reference
        };
        let (_, response) = render("", &(layout("Standard", &entries) + &print_index()));
        let html = &response.html;
        prop_assert!(html.contains(&format!(">{summary}</summary>")), "{}", html);
        prop_assert!(
            html.contains(&format!(
                "<li>{term}, {} {other}</li>",
                summary.to_ascii_lowercase()
            )),
            "{}",
            html
        );
        prop_assert!(html.contains(&format!("<li>{literal} — ")), "{}", html);
    }

    // InsetRef::forOutliner uses LyX plaintext [key]. Its command settings
    // never appear in the heading, including for unresolvable references.
    #[test]
    fn heading_references_contain_only_the_complete_plaintext_key(
        command in prop::sample::select(vec!["ref", "pageref", "eqref", "nameref", "formatted"]),
        target in "[a-z]{1,6}:[A-Zé字]{1,16}",
        nolink in any::<bool>(),
        nbsp in any::<bool>(),
    ) {
        let reference = inset(
            "CommandInset ref",
            &format!("LatexCommand {command}\nreference \"{target}\"\nnolink \"{nolink}\"\n"),
        );
        let space = if nbsp {
            format!("\n{}", inset("space ~", ""))
        } else {
            " ".to_string()
        };
        let (_, response) = render(
            "",
            &layout("Section", &format!("Equation{space}(\n{reference})")),
        );
        prop_assert_eq!(&response.outline[0].text, &format!("Equation ([{target}])"));
    }

    #[test]
    fn explicit_sort_order_separates_sorting_labels_and_occurrences(
        keys in prop::collection::vec("[a-fA-F]", 2..16),
        copies in 1..4usize,
    ) {
        let mut body = print_index().repeat(copies);
        let mut expected = Vec::new();
        for (i, key) in keys.iter().enumerate() {
            let title = format!("Term{i}");
            let sort = plain_inset("IndexMacro sortkey", key);
            body.push_str(&layout(
                "Standard",
                &index_term(&format!("{title}\n{sort}")),
            ));
            expected.push((key.to_lowercase(), i, title));
        }
        expected.sort();
        let (_, r) = render("", &body);
        prop_assert_eq!(r.html.matches(">Sort as</summary>").count(), keys.len());
        let mut headings = r.html.split("<li>").skip(1);
        for _ in 0..copies {
            for (_, _, title) in &expected {
                let heading = headings.next().unwrap();
                prop_assert!(heading.starts_with(&format!("{title} — ")), "{}", heading);
            }
        }
        prop_assert!(headings.next().is_none());
    }

    #[test]
    fn nested_nomenclature_fields_keep_description_and_unit_distinct(
        symbol in "[a-zA-Z]{1,5}",
        desc in "[a-z]{2,8}",
        unit in any::<bool>(),
        note in any::<bool>(),
    ) {
        let mut contents = format!("{symbol}\n{}", plain_inset("Argument post:1", &desc));
        if unit {
            contents.push_str(&plain_inset("Argument post:2", "mm"));
        }
        if note {
            contents.push_str(&plain_inset("Argument post:3", "Remark"));
        }
        let entry = plain_inset("Nomenclature", &contents);
        let (_, r) = render("", &(layout("Standard", &entry) + &print_symbols()));
        prop_assert_eq!(r.html.contains(">Unit</summary>"), unit);
        prop_assert_eq!(r.html.contains(">Note</summary>"), note);
        prop_assert!(
            r.html
                .contains(&format!(">{symbol}</a></dt><dd>{desc}</dd>")),
            "{}",
            r.html
        );
    }

    // LyX's LaTeX export removes a deleted Index or Nomenclature
    // inset entirely, and removes internal deletions from surviving fields.
    #[test]
    fn generated_lists_exclude_removed_terms_and_keep_edited_fields(
        states in prop::collection::vec(0..3u8, 1..10),
        suffix in "[a-zé字]{1,9}",
        early in any::<bool>(),
    ) {
        let mut entries = String::new();
        let mut visible = Vec::new();
        for (n, state) in states.into_iter().chain([0, 1, 2]).enumerate() {
            let field = |name: &str| {
                format!(
                    "{name}{n}\n\\change_deleted 1 10000\nObsolete\n\\change_inserted 1 10001\n{suffix}\n\\change_unchanged"
                )
            };
            let index = index_term(
                &(field("Term") + "\n" + &plain_inset("IndexMacro subentry", &field("Child"))),
            );
            let symbol = symbol(&field("Unit"), None, &field("Meaning"));
            let both = index + &symbol;
            let part = match state {
                0 => {
                    visible.push(n);
                    both
                }
                1 => format!("\\change_deleted 1 9876\n{both}\\change_unchanged\n"),
                _ => plain_inset("Note Note", &both),
            };
            entries.push_str(&layout("Standard", &part));
        }
        let print = print_index() + &print_symbols();
        let body = if early {
            print + &entries
        } else {
            entries + &print
        };
        let (_, r) = render("\\author 1 \"Editor\"\n", &body);
        let index = r
            .html
            .split_once("<ul class=\"index\">")
            .unwrap()
            .1
            .split_once("</ul>")
            .unwrap()
            .0;
        let list = r
            .html
            .split_once("<summary>Nomenclature</summary><dl>")
            .unwrap()
            .1
            .split_once("</dl>")
            .unwrap()
            .0;
        prop_assert_eq!(index.matches("<li>").count(), visible.len(), "{}", index);
        prop_assert_eq!(list.matches("<dt>").count(), visible.len(), "{}", list);
        for n in visible {
            prop_assert!(
                index.contains(&format!(">Term{n}{suffix}, Child{n}{suffix} — ")),
                "{}",
                index
            );
            prop_assert!(
                list.contains(&format!(
                    ">Unit{n}{suffix}</a></dt><dd>Meaning{n}{suffix}</dd>"
                )),
                "{}",
                list
            );
        }
        prop_assert!(r.html.contains("Obsolete"));
    }
}
