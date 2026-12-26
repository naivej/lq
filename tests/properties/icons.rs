//! Info requests in Help use the command with arguments, e.g.
//! "dialog-toggle toc". LyX exports the filename of the image it found.
use super::*;

fn with_icons(arg: &str, files: &[String], count: usize) -> String {
    let work = WorkDir::new();
    let layouts = work.path().join("layouts");
    let images = work.path().join("images");
    fs::create_dir(&layouts).unwrap();
    fs::create_dir(&images).unwrap();
    fs::write(layouts.join("article.layout"), "Style Standard\nEnd\n").unwrap();
    fs::write(
        images.join("icon.aliases"),
        "# alias\ndialog-toggle dialog-show\n",
    )
    .unwrap();
    for file in files {
        let path = images.join(format!("{file}.png"));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            path,
            include_bytes!("../fixtures/Synthetic/live-figure.png"),
        )
        .unwrap();
    }
    let info = inset("Info", &format!("type \"icon\"\narg \"{arg}\"\n"));
    let source = mini_lyx(
        "\\textclass article\n",
        &layout("Standard", &info.repeat(count)),
    );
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

    #[test]
    fn actual_toolbar_filename_wins_over_alias_and_bare_command(
        suffix in "[a-z]{1,12}",
        present in 1..16u8,
        count in 1..6usize,
    ) {
        let names = [
            format!("dialog-toggle_{suffix}"),
            format!("dialog-show_{suffix}"),
            "dialog-toggle".to_owned(),
            "dialog-show".to_owned(),
        ];
        let files: Vec<_> = names
            .into_iter()
            .enumerate()
            .filter_map(|(i, name)| (present & (1 << i) != 0).then_some(name))
            .collect();
        let expected = &files[0];
        let html = with_icons(&format!("dialog-toggle {suffix}"), &files, count);
        prop_assert_eq!(html.matches("<img class=\"info-icon\"").count(), count);
        prop_assert_eq!(
            html.matches(&format!("data-info-icon=\"dialog-toggle {suffix}\""))
                .count(),
            count
        );
        prop_assert_eq!(
            html.matches(&format!("data-info-file=\"{expected}\""))
                .count(),
            count
        );
    }

    #[test]
    fn command_arguments_resolve_specific_math_and_alternative_icons(
        name in "[a-z]{3,12}",
        kind in 0..5usize,
        count in 1..4usize,
    ) {
        let (arg, file) = match kind {
            0 => (format!(r"math-insert \\{name}"), format!("math/{name}")),
            1 => ("math-delim ( )".to_owned(), "math/lparen_rparen".to_owned()),
            2 => (format!("command-alternatives {name}; buffer-write"), name),
            3 => (format!("math/{name}"), format!("math/{name}")),
            _ => (format!("call {name}"), format!("commands/{name}")),
        };
        let expected = file.rsplit('/').next().unwrap();
        let html = with_icons(&arg, std::slice::from_ref(&file), count);
        prop_assert_eq!(html.matches("data:image/png;base64,").count(), count);
        prop_assert_eq!(
            html.matches(&format!("data-info-file=\"{expected}\""))
                .count(),
            count
        );
    }

    #[test]
    fn exported_icon_identity_ignores_folder_export_hash_and_format(
        name in "[a-z]{2,12}[-_][a-z]{1,7}[字éα🚀]?",
        stamp in "[0-9a-f]{8,16}",
        ext in prop::sample::select(vec!["svgz", "svg", "png", "PNG"]),
        prefix in prop::sample::select(vec!["images/e_", "", "images/math/"]),
    ) {
        let native = format!(r#"<img class="info-icon" src="{prefix}{stamp}_{name}.{ext}"/>"#);
        let live = format!(
            r#"<img class="info-icon" data-info-icon="dialog-toggle toc" data-info-file="{name}"/>"#
        );
        let expected = normalize_reader_html(&native, None);
        prop_assert!(semantic_equal(
            &normalize_reader_html(&live, None),
            &expected
        ));
        let different = native.replace(&name, "different");
        prop_assert!(!semantic_equal(
            &normalize_reader_html(&different, None),
            &expected
        ));
    }
}
