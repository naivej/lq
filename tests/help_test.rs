//! Help catalog and renderer (Deno `tests/help_test.ts`).
//!
//! These tests cover catalog structure and rendering, not help wording.

use lq::{
    HELP_PAGES, HelpPage, PageGroup, RichMode, alias_of, find_by_alias, find_by_reach, find_page,
    group_of, grouped_pages, reach_of, render_page_rich, render_page_text, render_page_tty,
};

fn strip_ansi(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(idx) = rest.find('\u{1b}') {
        out.push_str(&rest[..idx]);
        rest = &rest[idx + 1..];
        if rest.starts_with('[')
            && let Some(end) = rest.find('m')
        {
            rest = &rest[end + 1..];
            continue;
        }
        out.push('\u{1b}');
    }
    out.push_str(rest);
    out
}

#[test]
fn page_ids_are_unique() {
    let ids: Vec<&str> = HELP_PAGES.iter().map(|p| p.id).collect();
    let mut uniq = ids.clone();
    uniq.sort_unstable();
    uniq.dedup();
    assert_eq!(uniq.len(), ids.len());
}

#[test]
fn reaches_are_unique() {
    let reaches: Vec<&str> = HELP_PAGES.iter().map(|p| reach_of(p.id)).collect();
    let mut uniq = reaches.clone();
    uniq.sort_unstable();
    uniq.dedup();
    assert_eq!(uniq.len(), reaches.len());
}

#[test]
fn command_aliases_are_unique_and_only_on_command_pages() {
    let aliases: Vec<&str> = HELP_PAGES.iter().filter_map(|p| alias_of(p.id)).collect();
    let mut uniq = aliases.clone();
    uniq.sort_unstable();
    uniq.dedup();
    assert_eq!(uniq.len(), aliases.len());
    for p in HELP_PAGES {
        match group_of(p.id) {
            Some(PageGroup::Commands) => {
                assert_eq!(alias_of(p.id), Some(reach_of(p.id)), "{}", p.id);
            }
            _ => assert!(alias_of(p.id).is_none(), "{}", p.id),
        }
    }
}

#[test]
fn every_page_has_a_non_empty_title() {
    for p in HELP_PAGES {
        assert!(!p.title.is_empty(), "{}", p.id);
    }
}

#[test]
fn group_reach_alias_derived_from_id() {
    assert_eq!(reach_of("commands/read"), "read");
    assert_eq!(reach_of("model/cst"), "cst");
    assert_eq!(reach_of("home"), "home");
    assert_eq!(group_of("commands/read"), Some(PageGroup::Commands));
    assert_eq!(group_of("concepts/insets"), Some(PageGroup::Concepts));
    assert_eq!(group_of("model/guarantees"), Some(PageGroup::Model));
    assert_eq!(group_of("home"), None);
    assert_eq!(alias_of("commands/read"), Some("read"));
    assert_eq!(alias_of("model/cst"), None);
    assert_eq!(alias_of("home"), None);
}

#[test]
fn lookups_resolve() {
    assert_eq!(find_by_reach("read").map(|p| p.id), Some("commands/read"));
    assert_eq!(find_by_reach("cst").map(|p| p.id), Some("model/cst"));
    assert_eq!(find_by_alias("read").map(|p| p.id), Some("commands/read"));
    assert!(find_by_alias("cst").is_none());
    assert_eq!(
        find_page("concepts/selectors").map(|p| p.id),
        Some("concepts/selectors")
    );
    assert_eq!(find_page("home").map(|p| p.id), Some("home"));
    assert!(find_by_reach("nope").is_none());
    assert!(find_by_alias("nope").is_none());
    assert!(find_page("nope/nope").is_none());
}

#[test]
fn grouped_map_covers_non_home() {
    let grouped = grouped_pages();
    let groups: Vec<PageGroup> = grouped.iter().map(|g| g.group).collect();
    assert_eq!(
        groups,
        vec![PageGroup::Model, PageGroup::Concepts, PageGroup::Commands]
    );
    let mut from_groups: Vec<&str> = grouped
        .iter()
        .flat_map(|g| g.pages.iter().map(|p| p.id))
        .collect();
    from_groups.sort_unstable();
    let mut from_catalog: Vec<&str> = HELP_PAGES
        .iter()
        .filter(|p| p.id != "home")
        .map(|p| p.id)
        .collect();
    from_catalog.sort_unstable();
    assert_eq!(from_groups, from_catalog);
}

#[test]
fn further_reading_targets_resolve() {
    for p in HELP_PAGES {
        for link in p.further_reading {
            assert!(
                find_page(link.page).is_some(),
                "{} links to unknown page '{}'",
                p.id,
                link.page
            );
            assert!(!link.hint.is_empty());
        }
    }
}

#[test]
fn every_page_has_a_non_empty_section() {
    for p in HELP_PAGES {
        assert!(!p.sections.is_empty(), "{} has no sections", p.id);
        for s in p.sections {
            assert!(!s.body.is_empty());
            if s.heading.is_empty() {
                assert_eq!(p.id, "home", "{} has an empty section heading", p.id);
            }
        }
    }
}

#[test]
fn further_reading_never_links_to_self() {
    for p in HELP_PAGES {
        for link in p.further_reading {
            assert_ne!(link.page, p.id, "{} links to itself", p.id);
        }
    }
}

fn all_pages() -> impl Iterator<Item = &'static HelpPage> {
    HELP_PAGES.iter()
}

#[test]
fn text_is_deterministic_marker_free_non_empty() {
    for p in all_pages() {
        let text = render_page_text(p);
        assert!(!text.is_empty(), "{} renders empty", p.id);
        assert!(!text.contains("\x1b["), "{} has ANSI", p.id);
        assert!(!text.contains('`'), "{} has stray backticks", p.id);
    }
}

#[test]
fn rich_never_and_auto_non_tty_equal_text() {
    for p in all_pages() {
        assert_eq!(
            render_page_tty(p, RichMode::Never, false),
            render_page_text(p),
            "{} never != text",
            p.id
        );
        assert_eq!(
            render_page_tty(p, RichMode::Auto, false),
            render_page_text(p),
            "{} auto (non-TTY) != text",
            p.id
        );
    }
}

#[test]
fn rich_always_ansi_stripped_equals_text() {
    for p in all_pages() {
        if p.id == "home" {
            assert!(
                render_page_rich(p).contains("\x1b["),
                "home rich has no ANSI"
            );
            continue;
        }
        let rich = render_page_rich(p);
        assert!(rich.contains("\x1b["), "{} has no ANSI", p.id);
        assert_eq!(
            strip_ansi(&rich),
            render_page_text(p),
            "{} rich != text after strip",
            p.id
        );
        let escapes = collect_escapes(&rich);
        for i in 0..escapes.len() {
            if escapes[i] != "\x1b[0m" {
                assert_eq!(
                    escapes.get(i + 1).map(String::as_str),
                    Some("\x1b[0m"),
                    "{}: unbalanced ANSI after {}",
                    p.id,
                    escapes[i]
                );
            }
        }
    }
}

#[test]
fn no_markdown_bold_markers_in_help_bodies() {
    for p in all_pages() {
        for s in p.sections {
            assert!(
                !s.body.contains("**"),
                "{} / '{}' contains markdown '**' bold markers (help renderer is plain prose + backticks)",
                p.id,
                s.heading
            );
        }
    }
}

#[test]
fn every_cli_command_has_help_page_and_documents_every_typed_flag() {
    for &cmd in lq::KNOWN_COMMANDS {
        let page = find_by_alias(cmd)
            .unwrap_or_else(|| panic!("CLI command '{cmd}' has no commands/{cmd} help page"));
        let rendered = render_page_text(page);
        let words: std::collections::HashSet<_> = rendered
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
            .collect();
        for flag in lq::command_flag_names(cmd) {
            let needle = format!("--{flag}");
            assert!(
                words.contains(needle.as_str()),
                "help page '{}' does not mention typed flag '{needle}'",
                page.id
            );
        }
    }
    for p in all_pages() {
        if let Some(alias) = alias_of(p.id) {
            assert!(
                lq::KNOWN_COMMANDS.contains(&alias),
                "help page '{}' declares alias '{alias}' not present in KNOWN_COMMANDS",
                p.id
            );
        }
    }
}

#[test]
fn v09_help_content_and_removed_terms_guard() {
    let home = render_page_text(find_page("home").unwrap());
    assert!(home.contains("--version"));
    assert!(home.contains("lq help find"));
    assert!(home.contains("lq help outline"));
    assert!(home.contains("lq help non-output"));

    let selectors = render_page_text(find_page("concepts/selectors").unwrap());
    for expected in [
        "header",
        "body",
        "preamble",
        "modules",
        "branch",
        "deeper",
        "index",
        "property[cite_engine]",
        "Section scope and nested edits",
        "layout[Section]:first ~ <arm>:until(layout[Section])",
        "layout[Standard]:not(inset[Foot])",
        "outline <file> change --scope <selector>",
    ] {
        assert!(
            selectors.contains(expected),
            "concepts/selectors missing '{expected}'"
        );
    }

    for cmd_id in [
        "commands/find",
        "commands/set",
        "commands/outline",
        "commands/undo",
    ] {
        let page = find_page(cmd_id).unwrap();
        assert!(
            page.further_reading
                .iter()
                .any(|link| link.page == "concepts/selectors"),
            "{cmd_id} must link back to concepts/selectors"
        );
    }

    let non_output = render_page_text(find_page("concepts/non-output").unwrap());
    assert!(non_output.contains("Note Note"));
    assert!(non_output.contains("Note Comment"));
    assert!(non_output.contains("inactive branches"));

    let table = render_page_text(find_page("commands/table").unwrap());
    for expected in [
        "\"formula\"",
        "\"ref\"",
        "\"citation\"",
        "\"label\"",
        "\"graphics\"",
        "\"superscript\"",
        "insets_with_status",
        "row_changes",
        "sourceLines",
    ] {
        assert!(
            table.contains(expected),
            "commands/table missing '{expected}'"
        );
    }

    let insert = render_page_text(find_page("commands/insert").unwrap());
    assert!(insert.contains("--formula"));
    assert!(insert.contains("--table-file"));
    assert!(insert.contains("accepted text"));

    for p in all_pages() {
        let text = render_page_text(p);
        for forbidden in [
            "dump --toc",
            "lq grep",
            "lq outliner",
            "--item",
            "CSV",
            "private-notes",
            "snapshot restore",
            "selective undo",
            "lq outline FILE",
            "lq table FILE",
            "lq read FILE",
            "--table JSON",
            "--table-file PATH",
        ] {
            assert!(
                !text.contains(forbidden),
                "{} contains removed or non-canonical wording '{forbidden}'",
                p.id
            );
        }
    }
}

#[test]
fn help_internal_format_and_style_consistency() {
    for p in all_pages() {
        assert!(
            !p.title.contains('’'),
            "{} title has curly apostrophe",
            p.id
        );
        for link in p.further_reading {
            assert!(
                !link.hint.contains('`'),
                "{} further_reading hint '{}' contains backticks (rendered literally)",
                p.id,
                link.hint
            );
        }
        for s in p.sections {
            assert!(
                !s.body.contains('’'),
                "{} / '{}' contains curly apostrophe",
                p.id,
                s.heading
            );
        }
        if group_of(p.id) == Some(PageGroup::Commands) {
            assert_eq!(
                p.sections.first().map(|s| s.heading),
                Some("Purpose"),
                "{} must begin with a Purpose section",
                p.id
            );
            assert_eq!(
                p.sections.get(1).map(|s| s.heading),
                Some("Usage"),
                "{} must place Usage immediately after Purpose",
                p.id
            );
        }
    }
}

fn collect_escapes(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = s;
    while let Some(idx) = rest.find('\u{1b}') {
        rest = &rest[idx..];
        if rest.starts_with("\x1b[")
            && let Some(end) = rest.find('m')
        {
            out.push(rest[..=end].to_string());
            rest = &rest[end + 1..];
            continue;
        }
        rest = &rest[1..];
    }
    out
}
