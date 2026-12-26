//! Replay layout declarations through independent overlays, includes,
//! modules and local layouts. This suite needs no LyX installation.
use crate::common::{MutationSession, WorkDir, path_arg};
use lq::{LocalLayoutTexts, get_layout_html_for_class, get_schema_for_class};
use proptest::prelude::*;
use serde_json::json;
use std::fs;

#[derive(Default, Clone)]
struct Style {
    heading: Option<i32>,
    tag: Option<String>,
}

proptest! {
    #![proptest_config(crate::common::property_cases(36))]

    #[test]
    fn styles_follow_declaration_order_and_copy_only_the_state_visible_at_that_point(
        operations in prop::collection::vec((0..6usize, 0..5usize, 0..6usize, -1..6i32), 4..36),
        windows in any::<bool>(),
        main_first in any::<bool>(),
    ) {
        let overlay = WorkDir::new();
        let system = WorkDir::new();
        let mut layers = [String::new(), String::new(), String::new(), String::new()];
        let mut model = vec![("Standard".to_owned(), Style::default())];
        let name = |i| format!("Heading {i}");
        for (pos, &(id, action, base, level)) in operations.iter().enumerate() {
            let layer = &mut layers[pos * 4 / operations.len()];
            let key = name(id);
            let native = key.replace(' ', "_");
            if action == 0 {
                layer.push_str(&format!("NoStyle {native}\n"));
                model.retain(|(n, _)| n != &key);
                continue;
            }
            let sample = model
                .iter()
                .find(|(n, _)| *n == name(base))
                .map(|e| e.1.clone());
            if !model.iter().any(|(n, _)| n == &key) {
                model.push((key.clone(), Style::default()));
            }
            let style = &mut model.iter_mut().find(|(n, _)| *n == key).unwrap().1;
            layer.push_str(&format!("Style \"{native}\"\n"));
            match action {
                1 => {
                    layer.push_str(&format!("  TocLevel {level}\n"));
                    style.heading = Some(level);
                }
                2 => {
                    layer.push_str(&format!("  HTMLTag h{base}\n"));
                    style.tag = Some(format!("h{base}"));
                }
                _ => {
                    if action == 4 {
                        layer.push_str(&format!("  TocLevel {level}\n"));
                        style.heading = Some(level);
                    }
                    layer.push_str(&format!("  CopyStyle Heading_{base}\n"));
                    if id != base
                        && let Some(source) = sample
                    {
                        *style = source;
                    }
                }
            }
            layer.push_str("End\n");
        }
        let roots = if main_first {
            [overlay.path().to_owned(), system.path().to_owned()]
        } else {
            [system.path().to_owned(), overlay.path().to_owned()]
        };
        fs::write(
            roots[0].join("custom.layout"),
            "Format 111\nStyle Standard\nEnd\nInput 数学.inc\n",
        )
        .unwrap();
        fs::write(roots[1].join("custom.layout"), "Style Wrong\nEnd\n").unwrap();
        let include = format!("Input custom.layout\n{}NoStyle Standard\n", layers[0]);
        fs::write(
            roots[1].join("数学.inc"),
            if windows {
                include.replace('\n', "\r\n")
            } else {
                include
            },
        )
        .unwrap();
        fs::write(roots[0].join("test.module"), &layers[1]).unwrap();
        let local = LocalLayoutTexts {
            forced: Some(layers[2].clone()),
            normal: Some(layers[3].clone()),
        };
        let schema = get_schema_for_class("custom", &roots, &["test"], Some(&local)).unwrap();
        let html = get_layout_html_for_class("custom", &roots, &["test"], Some(&local));
        let mut names: Vec<_> = model.iter().map(|e| e.0.clone()).collect();
        names.sort();
        prop_assert_eq!(schema.document_layouts, names);
        let mut headings = Vec::new();
        for (name, style) in model {
            let rendered = &html[&name];
            prop_assert_eq!(rendered.toc_level, style.heading);
            prop_assert_eq!(&rendered.html_tag, &style.tag);
            if let Some(level) = style.heading {
                headings.push((name, level));
            }
        }
        headings.sort_by_key(|pair| pair.1);
        let hierarchy: Vec<_> = schema
            .heading_hierarchy
            .into_iter()
            .map(|h| (h.layout, h.toc_level))
            .collect();
        prop_assert_eq!(hierarchy, headings);
    }

    #[test]
    fn repeated_inputs_run_again_after_removal_but_active_cycles_terminate(
        depth in 1..8usize,
        first in 0..4i32,
        last in 4..8i32,
        allow in any::<bool>(),
    ) {
        let work = WorkDir::new();
        let roots = &[work.path().to_path_buf()];
        fs::write(work.path().join("custom.layout"),format!(
            "Style Standard\nEnd\nInput layer0\nNoStyle Seed\nStyle Seed\n  TocLevel {last}\nEnd\nInput layer0\n"
        )).unwrap();
        for i in 0..depth {
            let text = if i + 1 == depth {
                format!(
                    "Input layer0\nStyle Seed\n  TocLevel {first}\nEnd\nNoInsetLayout Formula\n"
                )
            } else {
                format!("Input layer{}\n", i + 1)
            };
            fs::write(work.path().join(format!("layer{i}.inc")), text).unwrap();
        }
        let local = LocalLayoutTexts {
            forced: None,
            normal: allow.then(|| "InsetLayout Formula\nEnd\n".into()),
        };
        let schema = get_schema_for_class("custom", roots, &[], Some(&local)).unwrap();
        prop_assert_eq!(schema.heading_hierarchy.len(), 1);
        prop_assert_eq!(schema.heading_hierarchy[0].toc_level, first);
        prop_assert_eq!(schema.insets.iter().any(|i| i.name == "Formula"), allow);
        prop_assert_eq!(schema.inset_layouts, lq::INSET_LAYOUTS);
    }
}

proptest! {
    #![proptest_config(crate::common::property_cases(10))]

    #[test]
    fn missing_classes_keep_a_usable_catalog_and_never_invent_document_layouts(
        class in "missing-test-[a-z]{4,8}",
        with_class in any::<bool>(),
    ) {
        let env = MutationSession::new();
        fs::write(
            env.home.path().join(".lq/config.json"),
            json!({"layoutsDir":env.work.path()}).to_string(),
        )
        .unwrap();
        let header = if with_class {
            format!("\\textclass {class}\n")
        } else {
            String::new()
        };
        let file = env.write_lyx(
            "class.lyx",
            "\\begin_layout Standard\nexisting\n\\end_layout\n",
            &header,
        );
        let payload = env.run(&["schema", path_arg(&file)]);
        if !with_class {
            prop_assert_eq!(&payload["code"], "NO_TEXTCLASS", "{}", payload);
        } else {
            let schema = &payload["data"];
            prop_assert_eq!(&schema["textclass"], &class);
            prop_assert_eq!(&schema["documentLayouts"], &json!([]));
            prop_assert_eq!(&schema["insetLayouts"], &json!(lq::INSET_LAYOUTS));
            prop_assert_eq!(&schema["inlineProperties"], &json!(lq::INLINE_PROPERTIES));
            prop_assert_eq!(
                schema["insets"].as_array().unwrap().len(),
                lq::INSET_CATALOG.len()
            );
            prop_assert_eq!(&schema["headingHierarchy"][0]["tocLevel"], -1);
            prop_assert_eq!(payload["warnings"].as_array().unwrap().len(), 1);
        }
    }

    #[test]
    fn quoted_counters_short_titles_and_appendix_labels_survive_inheritance(
        topics in 1..8usize,
        extras in 1..7usize,
        arg in 1..9usize,
        quoted in any::<bool>(),
        suffix in "[a-z]{2,6}",
    ) {
        let env = MutationSession::new();
        fs::write(
            env.home.path().join(".lq/config.json"),
            json!({"layoutsDir":env.work.path()}).to_string(),
        )
        .unwrap();
        let name = format!("topic{suffix}");
        let token = if quoted {
            format!("\"{name}\"")
        } else {
            name.clone()
        };
        let layout = format!(
            "Format 111\nOutlinerName tableofcontents \"Topics {suffix}\"\nStyle Standard\nEnd\n\
             Counter {token}\n  LabelString \"\\arabic{{{name}}}\"\n  LabelStringAppendix \"\\Alph{{{name}}}\"\nEnd\n\
             Style Base\n  TocLevel 1\n  LabelCounter {token}\n  Argument {arg}\n    IsTocCaption true\n  EndArgument\nEnd\n\
             Style Topic\n  CopyStyle Base\nEnd\nNoStyle Base\n"
        );
        env.write_file("custom.layout", &layout);
        let mut body = String::new();
        let mut numbers = Vec::new();
        for i in 0..topics + extras {
            let appendix = if i == topics {
                "\\start_of_appendix\n"
            } else {
                ""
            };
            numbers.push(if i < topics {
                (i + 1).to_string()
            } else {
                char::from(b'A' + (i - topics) as u8).to_string()
            });
            body.push_str(&format!("\\begin_layout Topic\n{appendix}Long heading {i}\n\\begin_inset Argument {arg}\nstatus open\n\
                \\begin_layout Plain Layout\nShort {i}\n\\end_layout\n\\end_inset\n\\end_layout\n"));
        }
        let file = env.write_lyx("counter.lyx", &body, "\\textclass custom\n");
        let response = env.run(&["outline", path_arg(&file)]);
        prop_assert_eq!(&response["name"], &format!("Topics {suffix}"));
        let items = response["items"].as_array().unwrap();
        prop_assert_eq!(items.len(), numbers.len());
        for (i, (item, expected)) in items.iter().zip(numbers).enumerate() {
            prop_assert_eq!(&item["number"], &expected, "{}", response);
            prop_assert_eq!(&item["text"], &format!("Short {i}"));
        }
    }

    #[test]
    fn missing_classes_still_apply_forced_and_normal_local_layouts(
        base in 1..7u8,
        replacement in prop::option::of(1..7u8),
        level in 0..6i32,
    ) {
        let empty = WorkDir::new();
        let normal = replacement.map(|n| format!("Style Custom\n HTMLTag h{n}\nEnd\n"));
        let local = LocalLayoutTexts {
            forced: Some(format!("Style Custom\n TocLevel {level}\n HTMLTag h{base}\nEnd\n")),
            normal,
        };
        let paths = [empty.path().to_owned()];
        let html = get_layout_html_for_class("missing", &paths, &[], Some(&local));
        prop_assert_eq!(html.len(), 1);
        let tag = format!("h{}", replacement.unwrap_or(base));
        prop_assert_eq!(html["Custom"].html_tag.as_deref(), Some(tag.as_str()));
        prop_assert_eq!(html["Custom"].toc_level, Some(level));
    }
}
