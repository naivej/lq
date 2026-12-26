use super::*;

fn shortcut_document(work: &WorkDir, arg: &str, all: bool) -> String {
    let layouts = work.path().join("layouts");
    fs::create_dir_all(&layouts).unwrap();
    fs::write(layouts.join("article.layout"), "Style Standard\nEnd\n").unwrap();
    let kind = if all { "shortcuts" } else { "shortcut" };
    let info = inset("Info", &format!("type \"{kind}\"\narg \"{arg}\"\n"));
    let source = mini_lyx("\\textclass article\n", &layout("Standard", &info));
    render_live_html(
        &parse(&source, false).unwrap(),
        LiveRenderOptions {
            layouts_dir: Some(layouts),
            ..Default::default()
        },
    )
    .unwrap()
    .html
}

proptest! {
    #![proptest_config(crate::common::property_cases(32))]

    // UserGuide.lyx asks for the straight double quote. In the default
    // CUA bindings, the first self-insert key belongs to a keypad digit.
    #[test]
    fn a_command_with_a_different_argument_is_not_a_shortcut(
        digit in 0..10u8,
        argument in prop::sample::select(vec!["\\\"", "æ", "é", "\\\\", "#", "a b"]),
        all in any::<bool>(),
    ) {
        let work = WorkDir::new();
        let dir = work.path().join("bind");
        fs::create_dir(&dir).unwrap();
        fs::write(
            dir.join("cua.bind"),
            format!("\\bind \"KP_{digit}\" \"self-insert {digit}\"\n"),
        )
        .unwrap();
        let html = shortcut_document(&work, &format!("self-insert {argument}"), all);
        prop_assert!(html.contains(">undefined</kbd>"), "{}", html);
        prop_assert!(!html.contains(&format!(">{digit}</kbd>")), "{}", html);
    }

    #[test]
    fn exact_bindings_survive_comments_escaped_quotes_and_recursive_file_includes(
        first in "[a-p]{1}",
        second in "[q-z]{1}",
        argument in prop::sample::select(vec![
            "\\\"",
            "\\\\a",
            "#",
            "\\\"alpha\\\"",
            "é 字",
            "x#y",
            "λ",
        ]),
        all in any::<bool>(),
        duplicate in any::<bool>(),
    ) {
        let work = WorkDir::new();
        let dir = work.path().join("bind");
        fs::create_dir(&dir).unwrap();
        let arg = format!("self-insert {argument}");
        let first_line = format!("\\bind \"C-{first}\" \"{arg}\" # trailing comment\n");
        fs::write(
            dir.join("cua.bind"),
            format!(
                "\\bind \"KP_0\" \"self-insert 0\"\n{first_line}\\bind_file \"more #1.bind\"\n"
            ),
        )
        .unwrap();
        let duplicate = if duplicate { first_line.as_str() } else { "" };
        fs::write(
            dir.join("more #1.bind"),
            format!("\\bind_file cua.bind\n{duplicate}\\bind \"M-{second}\" \"{arg}\" # end\n"),
        )
        .unwrap();
        let html = shortcut_document(&work, &arg, all);
        let mut text = format!("Ctrl+{}", first.to_uppercase());
        if all {
            text.push_str(&format!(", Alt+{}", second.to_uppercase()));
        }
        prop_assert!(html.contains(&format!(">{text}</kbd>")), "{}", html);
        let decoded = arg.replace("\\\"", "\"").replace("\\\\", "\\");
        prop_assert!(
            html.contains(&format!("title=\"{}\"", escape_live_html(&decoded))),
            "{}",
            html
        );
    }
}
