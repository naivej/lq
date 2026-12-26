use super::*;

fn declaration(name: &str, selected: bool) -> String {
    format!(
        "\\branch {name}\n\\selected {}\n\\end_branch\n",
        u8::from(selected)
    )
}

fn branch(name: &str, inverted: bool, content: &str) -> String {
    inset(
        &format!("Branch {name}"),
        &format!(
            "inverted {}\nstatus open\n\n{}",
            u8::from(inverted),
            layout("Plain Layout", content)
        ),
    )
}

proptest! {
    #![proptest_config(crate::common::property_cases(32))]

    // 8ef4178, a3c6f56 and the later DL131 disclosures. The LyX 2.5
    // master text export uses the child's declaration only for names
    // missing from the master. An inverted unknown branch is visible.
    #[test]
    fn master_declarations_and_inversion_choose_the_same_child_prose_in_phantoms(
        parent_selected in any::<bool>(),
        child_selected in any::<bool>(),
        private_selected in any::<bool>(),
        choices in
            prop::collection::vec((0..3usize, any::<bool>(), 0..4usize, any::<bool>()), 1..16),
    ) {
        let work = WorkDir::new();
        fs::write(
            work.path().join("article.layout"),
            "Style Standard\nAlign Block\nEnd\n",
        )
        .unwrap();
        let mut body = String::new();
        let mut expected = Vec::new();
        for (i, (index, inverted, phantom, wrap)) in choices.into_iter().enumerate() {
            let (name, enabled) = [
                ("Shared", parent_selected),
                ("Child only", private_selected),
                ("Unknown", false),
            ][index];
            let word = format!("ChildToken{i}End");
            let label = inset(
                "CommandInset label",
                &format!("LatexCommand label\nname \"key:{i}\"\n"),
            );
            let mut content = branch(name, inverted, &format!("{word}\n{label}"));
            if phantom > 0 {
                let name = ["", "Phantom", "HPhantom", "VPhantom"][phantom];
                content = plain_inset(&format!("Phantom {name}"), &content);
            }
            if wrap {
                content = branch("Shared", true, &content);
            }
            body.push_str(&layout("Standard", &content));
            expected.push((
                i,
                word,
                (enabled != inverted) && (!wrap || !parent_selected),
            ));
        }
        let child = mini_lyx(
            &format!(
                "\\textclass article\n{}{}",
                declaration("Shared", child_selected),
                declaration("Child only", private_selected)
            ),
            &body,
        );
        let master = mini_lyx(
            &format!(
                "\\textclass article\n{}",
                declaration("Shared", parent_selected)
            ),
            &layout(
                "Standard",
                &inset(
                    "CommandInset include",
                    "LatexCommand input\nfilename \"child.lyx\"\n",
                ),
            ),
        );
        let path = work.path().join("master.lyx");
        fs::write(work.path().join("child.lyx"), &child).unwrap();
        fs::write(&path, &master).unwrap();
        let result = render_live_html(
            &parse(&master, false).unwrap(),
            LiveRenderOptions {
                layouts_dir: Some(work.path().to_path_buf()),
                file_path: Some(path),
                ..Default::default()
            },
        )
        .unwrap();
        let doc = parse(&child, false).unwrap();
        for (i, word, visible) in expected {
            prop_assert_eq!(
                result.html.matches(&word).count(),
                usize::from(visible),
                "{}",
                result.html
            );
            let anchor = format!(r#"id="key_{i}""#);
            prop_assert_eq!(
                result.html.matches(&anchor).count(),
                usize::from(visible),
                "{}",
                result.html
            );
            if visible {
                let id = closest_data_ref(&result.html, &word);
                let token = result.tokens.iter().find(|t| t.id == id).unwrap();
                prop_assert!(token.bundle.file.as_ref().unwrap().ends_with("child.lyx"));
                let ids = query(&doc, &token.bundle.selector).unwrap();
                prop_assert_eq!(ids.len(), 1, "{}", token.bundle.selector);
                let matches = doc.node(ids[0]).children.iter().any(|&node| matches!(&doc.node(node).kind, NodeKind::Text { text } if text == &word));
                prop_assert!(matches, "{}", token.bundle.selector);
            }
        }
    }

    // Official text export includes [phantom:Hidden…<key:0>]. The
    // destination for a page reference must exist inside the disclosure.
    #[test]
    fn local_phantoms_keep_page_links_symbols_and_review_anchors(
        variants in prop::collection::vec((0..3usize, any::<bool>()), 1..9),
        following in any::<bool>(),
    ) {
        let mut markers = String::new();
        let mut links = String::new();
        for (i, (variant, deleted)) in variants.iter().copied().enumerate() {
            let kind = ["Phantom Phantom", "Phantom HPhantom", "Phantom VPhantom"][variant];
            let label = inset(
                "CommandInset label",
                &format!("LatexCommand label\nname \"key:{i}\"\n"),
            );
            let change = if deleted { "deleted" } else { "inserted" };
            markers.push_str(&plain_inset(kind, &format!("Hidden{i}\n\\SpecialChar ldots\n{label}\\change_{change} 1 40\nReviewed{i}\n\\change_unchanged")));
            links.push_str(&inset(
                "CommandInset ref",
                &format!("LatexCommand pageref\nreference \"key:{i}\"\n"),
            ));
        }
        let body = if following {
            markers + &links
        } else {
            links + &markers
        };
        let (doc, response) = render("\\author 1 \"Reviewer\"\n", &layout("Standard", &body));
        let html = &response.html;
        prop_assert_eq!(html.matches(">…</span>").count(), variants.len());
        prop_assert_eq!(response.changes.len(), variants.len());
        for (i, entry) in response.changes.iter().enumerate() {
            let target = format!("key_{i}");
            prop_assert_eq!(html.matches(&format!(r#"id="{target}""#)).count(), 1);
            prop_assert_eq!(html.matches(&format!(r##"href="#{target}""##)).count(), 1);
            let token = response
                .tokens
                .iter()
                .find(|t| t.id == entry.anchor_id)
                .unwrap();
            let at = &token.bundle.selector;
            let owners = query(&doc, at).unwrap();
            prop_assert_eq!(owners.len(), 1);
            let text = format!("Reviewed{i}");
            let correct = doc
                .node(owners[0])
                .children
                .iter()
                .any(|&id| matches!(&doc.node(id).kind, NodeKind::Text {text:s} if s == &text));
            prop_assert!(correct, "{}", at);
        }
    }
}
