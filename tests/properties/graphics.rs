use super::*;

proptest! {
    #![proptest_config(crate::common::property_cases(32))]

    // DL041/043. Print width and screen scale are independent. A wrap's
    // saved width belongs on its outer disclosure, with the image inside it.
    #[test]
    fn screen_scale_and_wrap_width_do_not_come_from_print_geometry(
        width in 1..1201u32,
        scale in 1..351u32,
        print in 1..=100u32,
        percent in 1..=100u32,
        side in prop::sample::select(vec!["l", "i", "o", "r", "L", "R"]),
        name in "[a-zü字0-9]{1,7}",
        unit in prop::sample::select(vec!["col%", "text%"]),
    ) {
        let work = WorkDir::new();
        fs::write(work.path().join("article.layout"), "Style Standard\nEnd\n").unwrap();
        let filename = format!("pic %23 # {name} & 'λ'.png");
        let path = work.path().join(&filename);
        let file = fs::File::create(&path).unwrap();
        let encoder = png::Encoder::new(file, width, 1);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&vec![0; width as usize]).unwrap();
        writer.finish().unwrap();

        let params = format!("\tfilename {filename}\n\tlyxscale {scale}\n\twidth {print}col%\n");
        let graphic = inset("Graphics", &params);
        let hidden = inset("Graphics", &format!("{params}\tdisplay false\n"));
        let wrap = inset(
            "Wrap figure",
            &format!(
                "lines 0\nplacement {side}\noverhang 0col%\nwidth \"{percent}{unit}\"\nstatus open\n\n{}",
                layout("Plain Layout", &graphic)
            ),
        );
        let body = layout("Standard", &format!("{graphic}{wrap}{hidden}"));
        let source = mini_lyx("\\textclass article\n", &body);
        let doc = parse(&source, false).unwrap();
        let response = render_live_html(
            &doc,
            LiveRenderOptions {
                file_path: Some(work.path().join("graphics.lyx")),
                layouts_dir: Some(work.path().to_path_buf()),
                ..Default::default()
            },
        )
        .unwrap();
        let html = response.html;
        assert_graphic_path(&html, &path);
        let images: Vec<_> = html
            .split("<img ")
            .skip(1)
            .map(|s| s.split_once('>').unwrap().0)
            .collect();
        prop_assert_eq!(images.len(), 2, "{}", html);
        // LyX 2.5.1 GuiImage::scale passes a floating-point scale to
        // QImage::transformed. With LyX's Qt 6.10.2, 370px at 115%
        // produces 425px. Exact decimal rounding would give 426px.
        let factor = f64::from(scale) / 100.0;
        let screen = ((factor * f64::from(width) + 0.5).floor() as u32).max(1);
        prop_assert!(
            images[0].contains(&format!("style=\"width: {screen}px\"")),
            "{}",
            images[0]
        );
        prop_assert!(images[1].contains("style=\"width: 100%\""));
        let expected = if matches!(side, "l" | "i" | "L") {
            "left"
        } else {
            "right"
        };
        prop_assert!(
            html.contains(&format!("disclose wrap wrap-{expected} wrap-figure")),
            "{}",
            html
        );
        prop_assert!(
            html.contains(&format!("--wrap-width: {percent}%")),
            "{}",
            html
        );
        prop_assert_eq!(html.matches("class=\"graphic-hidden\"").count(), 1);
        prop_assert_eq!(html.matches("data-filepath=").count(), 2);
    }

    // DL044. Only a PDF selects the crop box, including mixed-case
    // extensions, and the path to the first page stays one argument.
    #[test]
    fn vector_conversion_keeps_cropbox_page_and_file_name_together(
        extension in prop::sample::select(vec![
            "pdf", "PDF", "pDf", "eps", "EPS", "ps", "svg", "pdf.bak",
        ]),
        stem in "[a-z字0-9 %()#-]{1,16}",
    ) {
        let path = PathBuf::from(format!("figures.pdf/panel {stem}.{extension}"));
        let args = raster_magick_args(&path);
        prop_assert_eq!(&args[..2], ["-density", "120"]);
        let page = format!("{}[0]", path.display());
        let index = args.iter().position(|s| s == &page).unwrap();
        let crop = args.iter().position(|s| s == "pdf:use-cropbox=true");
        prop_assert_eq!(crop.is_some(), extension.eq_ignore_ascii_case("pdf"));
        if let Some(crop) = crop {
            prop_assert!(crop < index);
            prop_assert_eq!(&args[crop - 1], "-define");
        }
        prop_assert_eq!(args.last().unwrap(), "png:-");
        prop_assert!(!args.iter().any(|arg| arg.contains("trim") && arg != &page));
    }

    #[test]
    fn listing_lines_never_supply_missing_inset_parameters(
        fake in prop::sample::select(vec!["Python", "Matlab", "C++", "Ruby"]),
        real in prop::option::of(prop::sample::select(vec!["SQL", "Rust"])),
        prefix in "[a-zé]{0,12}",
        collapsed in any::<bool>(),
    ) {
        let status = if collapsed { "collapsed" } else { "open" };
        let setting = real.map_or(String::new(), |language| {
            format!("lstparams \"language={language}\"\n")
        });
        let code = layout("Plain Layout", &format!("lstparams \"language={fake}\""));
        let second = layout("Plain Layout", &format!("{prefix}END"));
        let listing = inset(
            "listings",
            &format!("{setting}inline false\nstatus {status}\n\n{code}{second}"),
        );
        let (_, response) = render("", &layout("Standard", &listing));
        let html = &response.html;
        let class = real.map_or("listings".to_owned(), |language| {
            format!("listings {language}")
        });
        prop_assert!(
            html.contains(&format!("<code class=\"{class}\">")),
            "{}",
            html
        );
        prop_assert!(
            html.contains(&format!("lstparams &quot;language={fake}&quot;")),
            "{}",
            html
        );
        prop_assert!(html.contains(&format!("{prefix}END")), "{}", html);
        let attrs = html
            .split_once("<details ")
            .unwrap()
            .1
            .split_once('>')
            .unwrap()
            .0;
        prop_assert_eq!(attrs.contains(" open"), !collapsed);
    }

    // EmbeddedObjects.lyx and Intro.lyx. In the LyX 2.5 XHTML export
    // an empty-width Box leaves the width on its graphic, and spaces
    // inside a quoted hyperlink are retained in both target and label.
    #[test]
    fn nested_graphics_do_not_supply_box_width_and_quoted_links_keep_spaces(
        width in 1..=100usize,
        trailing in 0..5usize,
        label in "[a-zé0-9]{1,9}",
        full in any::<bool>(),
    ) {
        let print = if full { 100 } else { width };
        let graphic = inset(
            "Graphics",
            &format!("\tfilename inner.png\n\twidth {print}col%\n"),
        );
        let inner = layout("Plain Layout", &graphic);
        let box_ = inset(
            "Box Boxed",
            &format!("has_inner_box 0\nwidth \"\"\nstatus open\n\n{inner}"),
        );
        let link = format!("https://example.org/{label}{}", " ".repeat(trailing));
        let href = inset(
            "CommandInset href",
            &format!("LatexCommand href\ntarget \"{link}\"\n"),
        );
        let (_, response) = render("", &layout("Standard", &format!("{box_}{href}")));
        let html = &response.html;
        prop_assert!(html.contains("<div class=\"Boxed\">"), "{}", html);
        prop_assert!(!html.contains("box-full"));
        prop_assert!(
            html.contains(&format!("href=\"{link}\">{link}</a>")),
            "{}",
            html
        );
    }
}
