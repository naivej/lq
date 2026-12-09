mod common;

use common::{MutationSession, parse_cli_json, path_arg, run_cli_with};
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};

const FIXTURE: &str = include_str!("fixtures/Synthetic/find_accepted_prose.lyx");

fn fixture(env: &MutationSession) -> PathBuf {
    let file = env.work.path().join("find.lyx");
    fs::write(&file, FIXTURE).unwrap();
    file
}

fn search(env: &MutationSession, file: &Path, args: &[&str]) -> (i32, Value) {
    let mut command = vec!["find", path_arg(file)];
    command.extend_from_slice(args);
    let output = run_cli_with(&command, &env.home, env.work.path());
    (output.code, parse_cli_json(&output))
}

fn found(env: &MutationSession, file: &Path, args: &[&str]) -> Vec<Value> {
    let (status, value) = search(env, file, args);
    assert_eq!(status, 0, "{args:?} {value}");
    value["paragraphs"].as_array().unwrap().to_vec()
}

fn texts(paragraphs: &[Value]) -> Vec<&str> {
    paragraphs
        .iter()
        .map(|p| p["text"].as_str().unwrap())
        .collect()
}

#[test]
fn literal_default_and_regex_opt_in() {
    let env = MutationSession::new();
    let file = env.write_lyx(
        "patterns.lyx",
        r#"\begin_layout Standard
Column (3) Column 3 Columns (4). [ -0.0292 -0x0292 --- --help -h --rich
\end_layout
\begin_layout Standard
Column (5) again Column (6).
\end_layout
"#,
        "\\textclass article\n",
    );
    for literal in ["Column (3)", "-0.0292", "["] {
        let results = found(&env, &file, &[literal]);
        assert_eq!(results.len(), 1, "{literal}");
        assert_eq!(results[0]["matches"].as_array().unwrap().len(), 1);
        assert_eq!(results[0]["matches"][0]["match"], literal);
    }
    for literal in ["---", "--help", "-h", "--rich"] {
        assert_eq!(
            found(&env, &file, &["--", literal])[0]["matches"][0]["match"],
            literal
        );
    }
    let regex = r"Columns?\s*\([0-9]+\)";
    let results = found(&env, &file, &["--regex", regex]);
    assert_eq!(results.len(), 2);
    assert_eq!(results[0]["matches"][1]["match"], "Columns (4)");
    assert_eq!(
        search(&env, &file, &["--regex", "--count", regex]),
        (0, json!({"count": 2, "warnings": []}))
    );
    assert_eq!(
        search(&env, &file, &["missing"]),
        (0, json!({"paragraphs": [], "warnings": []}))
    );
    assert_eq!(
        search(&env, &file, &["--count", "missing"]),
        (0, json!({"count": 0, "warnings": []}))
    );
    for args in [&[""][..], &["--regex", ""], &["--regex", "["]] {
        let (exit, error) = search(&env, &file, args);
        assert_eq!(exit, 1);
        assert_eq!(error["code"], "INVALID_PATTERN", "{error}");
        if args.contains(&"[") {
            assert!(
                error["message"]
                    .as_str()
                    .unwrap()
                    .contains("Omit '--regex'")
            );
        }
    }
    assert_eq!(
        search(&env, &file, &["Column", "--scope", "layout:unknown"]).1["code"],
        "INVALID_SELECTOR"
    );
}

#[test]
fn whole_word_retries_overlapping_candidates_and_counts_unicode_scalars() {
    let env = MutationSession::new();
    let file = env.write_lyx(
        "words.lyx",
        r#"\begin_layout Standard
é🙂 xfoo foo foo don't don self-contained self ÄPFEL äpfel. - .
\end_layout
\begin_layout Standard
ébaa 🙂a
\end_layout
"#,
        "\\textclass article\n",
    );
    for regex in [false, true] {
        let mut flags = vec!["--word", "--ignore-case"];
        if regex {
            flags.push("--regex");
        }
        for (pattern, matches) in [
            ("foo foo", vec!["foo foo"]),
            ("don", vec!["don"]),
            ("don't", vec!["don't"]),
            ("self", vec!["self"]),
            ("self-contained", vec!["self-contained"]),
            ("äpfel", vec!["ÄPFEL", "äpfel"]),
            ("-", vec!["-"]),
        ] {
            flags.push(pattern);
            let results = found(&env, &file, &flags);
            let results = results[0]["matches"]
                .as_array()
                .unwrap()
                .iter()
                .map(|m| m["match"].as_str().unwrap())
                .collect::<Vec<_>>();
            assert_eq!(results, matches, "{flags:?}");
            flags.pop();
        }
    }
    let overlap = found(&env, &file, &["--word", "foo foo"]);
    assert_eq!(
        overlap[0]["matches"],
        json!([{ "match": "foo foo", "start": 8, "end": 15 }])
    );
    let empty = found(&env, &file, &["--regex", "^"]);
    assert!(empty.is_empty());
    let greedy = found(&env, &file, &["--regex", "a*"]);
    assert_eq!(
        greedy[1]["matches"],
        json!([
            { "match": "aa", "start": 2, "end": 4 },
            { "match": "a", "start": 6, "end": 7 }
        ])
    );
}

#[test]
fn projection_tracks_offsets_and_keeps_inset_labels_out_of_search() {
    let env = MutationSession::new();
    let file = fixture(&env);
    let projected = found(&env, &file, &["\"Quoted text\""]);
    assert_eq!(
        projected[0]["matches"],
        json!([
            { "match": "\"Quoted text\"", "start": 2, "end": 15 }
        ])
    );
    assert!(texts(&found(&env, &file, &["software"]))[0].contains("With LaTeX and->arrow."));
    for hidden in [
        "tab:ref-only",
        "inset[CommandInset",
        "formulaonly",
        "BeforeAfter",
        "FrontBack",
        "deleted prose",
        "Deleted footnote",
    ] {
        assert!(found(&env, &file, &[hidden]).is_empty(), "{hidden}");
    }
    let ert = found(&env, &file, &[r"\textit{ERT audit phrase}"]);
    assert_eq!(ert[0]["text"], "\\textit{ERT audit phrase}\nstatus open");
    assert_eq!(ert[0]["at"], "inset[ERT]:nth-match(1)");
    let tracked = found(&env, &file, &["Tracked accepted"]);
    assert_eq!(tracked[0]["text"], "Tracked accepted phrase.");
    let paragraphs = found(&env, &file, &["--ignore-case", "audit phrase"]);
    for paragraph in paragraphs {
        let text = paragraph["text"].as_str().unwrap();
        for hit in paragraph["matches"].as_array().unwrap() {
            let start = hit["start"].as_u64().unwrap() as usize;
            let end = hit["end"].as_u64().unwrap() as usize;
            assert_eq!(
                text.chars()
                    .skip(start)
                    .take(end - start)
                    .collect::<String>(),
                hit["match"]
            );
        }
    }
}

#[test]
fn scope_preserves_document_order_and_opts_into_non_output_insets_per_arm() {
    let env = MutationSession::new();
    let file = fixture(&env);
    let doc = lq::parse(FIXTURE, false).unwrap();
    let traversal = lq::build_traversal_state_index(&doc, doc.root());
    let projection = lq::Prose::new(&doc);
    let paragraphs = found(&env, &file, &["audit phrase"]);
    assert_eq!(paragraphs.len(), 7, "{paragraphs:?}");
    let scoped = found(
        &env,
        &file,
        &[
            "--scope",
            "inset[Tabular], layout:note(Comment), layout:contains(Cell)",
            "audit phrase",
        ],
    );
    let scoped_text = texts(&scoped);
    assert_eq!(scoped_text.len(), 2, "{scoped_text:?}");
    assert_eq!(scoped_text[0], "Comment audit phrase");
    assert!(scoped_text[1].starts_with("Cell audit phrase"));
    let drafts = found(
        &env,
        &file,
        &["--scope", "inset[Branch draft]", "audit phrase"],
    );
    assert_eq!(
        texts(&drafts),
        [
            "Draft audit phrase",
            "Inverted audit phrase",
            "Draft cell audit phrase"
        ]
    );
    let all = paragraphs.iter().chain(scoped.iter()).chain(drafts.iter());
    for para in all {
        let at = para["at"].as_str().unwrap();
        let reread = env.run(&["read", path_arg(&file), at, "--count"]);
        let read_count: u64 = reread["count"]
            .as_object()
            .unwrap()
            .values()
            .map(|n| n.as_u64().unwrap())
            .sum();
        assert_eq!(read_count, 1, "{at}: {reread}");
        let nodes = lq::query(&doc, at).unwrap();
        assert_eq!(nodes.len(), 1, "{at}");
        assert_eq!(
            projection.project(nodes[0], &traversal[&nodes[0]]).text,
            para["text"],
            "{at}"
        );
    }
    assert_eq!(
        drafts[1]["at"], paragraphs[1]["at"],
        "same active branch in either scope"
    );
}

#[test]
fn branch_addresses_round_trip_with_parentheses_in_the_name() {
    let env = MutationSession::new();
    let file = fixture(&env);
    let name = path_arg(&file);
    for branch in ["Draft (internal", "Draft )internal"] {
        let source = FIXTURE
            .replace(r"\branch draft", &format!(r"\branch {branch}"))
            .replace(
                r"\begin_inset Branch draft",
                &format!(r"\begin_inset Branch {branch}"),
            );
        fs::write(&file, source).unwrap();
        let results = found(
            &env,
            &file,
            &["--scope", "inset[Branch]", "Draft audit phrase"],
        );
        let at = results[0]["at"].as_str().unwrap();
        let read = env.run(&["read", name, at, "--text-only"]);
        let text = read["text"].as_str().unwrap_or_default();
        assert!(text.contains("Draft audit phrase"), "{at}: {read}");
        let edit = env.run(&["set", name, at, "Revised", "--find", "Draft audit phrase"]);
        assert_eq!(edit["modified_nodes"], 1, "{at}: {edit}");
    }
}

#[test]
fn positional_inner_selectors_can_opt_into_hidden_prose() {
    for branch in ["draft", "Draft (internal", "Draft )internal"] {
        let source = FIXTURE.replace("Branch draft", &format!("Branch {branch}"));
        let doc = lq::parse(&source, false).unwrap();
        let branch = format!("inset[Branch {branch}]:contains('Draft audit phrase')");
        let adjacent = format!("inset[Note Comment]:adjacent({branch})");
        assert_eq!(lq::query(&doc, &adjacent).unwrap().len(), 1);
        let until = format!("layout[Section]:first ~ layout[Standard]:until({branch})");
        assert_eq!(lq::query(&doc, &until).unwrap().len(), 1);
    }
}

#[test]
fn result_selectors_work_for_tracked_edits_and_exclude_hidden_branch_prose_by_default() {
    let env = MutationSession::tracked("Search audit");
    let file = fixture(&env);
    let name = path_arg(&file);
    let read = env.run(&["read", name, "text", "--text-only"]);
    assert!(
        !read["text"]
            .as_str()
            .unwrap()
            .contains("Draft audit phrase")
    );
    assert_eq!(
        env.run(&[
            "read",
            name,
            "layout:contains('Draft audit phrase')",
            "--count"
        ])["count"],
        json!({})
    );
    let hint = env.run(&[
        "set",
        name,
        "layout[Standard]",
        "Revised",
        "--find",
        "Draft audit phrase",
    ]);
    assert_eq!(hint["code"], "NO_MATCH");
    assert!(
        hint["message"]
            .as_str()
            .unwrap()
            .contains("inactive branch"),
        "{hint}"
    );
    let hint = env.run(&[
        "insert",
        name,
        "layout[Standard]",
        "split-after",
        "Draft audit phrase",
        "--text",
        "!",
    ]);
    assert_eq!(hint["code"], "SPLIT_NO_MATCH");
    assert!(
        hint["message"]
            .as_str()
            .unwrap()
            .contains("inactive branch"),
        "{hint}"
    );

    let draft = found(
        &env,
        &file,
        &["--scope", "inset[Branch draft]", "Draft audit phrase"],
    );
    let at = draft[0]["at"].as_str().unwrap();
    let edited = env.run(&[
        "set",
        name,
        at,
        "Revised audit phrase",
        "--find",
        "Draft audit phrase",
    ]);
    assert!(edited.get("code").is_none(), "{edited}");
    assert_eq!(
        found(
            &env,
            &file,
            &["--scope", "inset[Branch draft]", "Revised audit phrase"]
        )
        .len(),
        1
    );

    for operation in ["set", "insert"] {
        fs::write(&file, FIXTURE).unwrap();
        let accepted = found(&env, &file, &["Tracked accepted phrase"]);
        let at = accepted[0]["at"].as_str().unwrap();
        let value = if operation == "set" {
            env.run(&[
                "set",
                name,
                at,
                "Tracked revised phrase",
                "--find",
                "Tracked accepted phrase",
            ])
        } else {
            env.run(&[
                "insert",
                name,
                at,
                "split-after",
                "Tracked accepted phrase",
                "--text",
                "!",
            ])
        };
        assert!(value.get("code").is_none(), "{operation}: {value}");
        let revised = if operation == "set" {
            "Tracked revised phrase"
        } else {
            "Tracked accepted phrase!"
        };
        assert_eq!(found(&env, &file, &[revised]).len(), 1);
    }
}

#[test]
fn prose_edits_filter_after_structural_ordinals_are_resolved() {
    let env = MutationSession::new();
    let file = env.write_lyx(
        "structural_scope.lyx",
        r"\begin_layout Standard
\begin_inset Branch draft
inverted 0
status collapsed

\begin_layout Plain Layout
Draft word. Draft only.
\end_layout

\end_inset

\begin_inset Foot
status collapsed

\begin_layout Plain Layout
First word.
\end_layout

\begin_layout Plain Layout
Second word.
\end_layout

\end_inset

\end_layout
",
        "\\textclass article\n",
    );
    let name = path_arg(&file);
    let hidden = "layout[Plain Layout]:nth-match(1)";
    let first_visible = "layout[Plain Layout]:nth-match(2)";
    let first = env.run(&["read", name, hidden, "--text-only"]);
    assert!(first["text"].as_str().unwrap().contains("Draft word."));
    let second = env.run(&["read", name, first_visible, "--text-only"]);
    assert!(second["text"].as_str().unwrap().contains("First word."));
    assert!(found(&env, &file, &["--scope", hidden, "Draft"]).is_empty());

    let result = env.run(&["set", name, hidden, "term", "--find", "word"]);
    assert_eq!(result["code"], "NO_MATCH");
    assert!(
        result["message"]
            .as_str()
            .unwrap()
            .contains("selector matched only content inside")
    );
    let result = env.run(&["insert", name, hidden, "split-after", "word", "--text", "!"]);
    assert_eq!(result["code"], "NO_MATCH");
    assert!(
        result["message"]
            .as_str()
            .unwrap()
            .contains("selector matched only content inside")
    );
    let result = env.run(&["set", name, first_visible, "term", "--find", "word"]);
    assert_eq!(result["modified_nodes"], 1, "{result}");
    let result = env.run(&[
        "insert",
        name,
        "layout[Plain Layout]",
        "split-after",
        ".",
        "--text",
        "!",
    ]);
    assert!(result.get("code").is_none(), "{result}");
    let prose = env.run(&["read", name, "layout[Plain Layout]", "--text-only"]);
    let text = prose["text"].as_str().unwrap();
    assert!(text.contains("Draft word. Draft only."), "{text}");
    assert!(text.contains("First term.!"), "{text}");
    assert!(text.contains("Second word.!"), "{text}");
}

#[test]
fn hidden_prose_hints_name_the_nested_path_and_respect_inherited_deletion() {
    let env = MutationSession::new();
    let file = env.write_lyx(
        "nested_hidden.lyx",
        r"\begin_layout Standard
Visible.
\begin_inset Branch draft
inverted 0
status open

\begin_layout Plain Layout
\begin_inset Note Note
status open

\begin_layout Plain Layout
Nested secret.
\end_layout

\end_inset

\end_layout

\end_inset

\change_deleted 1 1700000000
\begin_inset Note Note
status open

\begin_layout Plain Layout
Deleted secret.
\end_layout

\end_inset
\change_unchanged
\end_layout
",
        "\\textclass article\n\\author 1 \"Reviewer\"\n",
    );
    let name = path_arg(&file);
    for phrase in ["Nested secret", "Deleted secret"] {
        let set = env.run(&["set", name, "layout[Standard]", "Revised", "--find", phrase]);
        assert_eq!(set["code"], "NO_MATCH", "{set}");
        let split = env.run(&[
            "insert",
            name,
            "layout[Standard]",
            "split-after",
            phrase,
            "--text",
            "!",
        ]);
        assert_eq!(split["code"], "SPLIT_NO_MATCH", "{split}");
        for result in [set, split] {
            let message = result["message"].as_str().unwrap();
            if phrase == "Nested secret" {
                assert!(message.contains("each enclosing hidden inset"), "{message}");
                assert!(message.contains("inset[Branch <name>]"), "{message}");
                assert!(message.contains(":note"), "{message}");
            } else {
                assert!(!message.contains(":note"), "{message}");
            }
        }
    }
    let scoped = found(
        &env,
        &file,
        &[
            "--scope",
            "inset[Branch draft] layout:note",
            "Nested secret",
        ],
    );
    assert_eq!(scoped.len(), 1);
}

#[test]
fn a_bare_selector_arm_cannot_widen_an_opted_in_edits_state_scope() {
    let env = MutationSession::new();
    let file = env.write_lyx(
        "scoped_branch.lyx",
        r"\begin_layout Standard
\begin_inset Branch draft
inverted 0
status collapsed

\begin_layout Plain Layout
Cost stays.
\change_inserted 1 1700000000
Cost changes.
\change_unchanged
\end_layout

\end_inset

\end_layout
",
        "\\textclass article\n\\author 1 \"Reviewer\"\n",
    );
    let result = env.run(&[
        "set",
        path_arg(&file),
        "layout[Plain Layout], inset[Branch draft] layout[Plain Layout]:change(inserted)",
        "Price",
        "--find",
        "Cost",
    ]);
    assert_eq!(result["modified_nodes"], 1, "{result}");
    let text = fs::read_to_string(&file).unwrap();
    assert!(text.contains("Cost stays."));
    assert!(text.contains("Price changes."));
}
