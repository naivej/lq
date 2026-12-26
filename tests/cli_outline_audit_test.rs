//! Outline lists and manuscript audit through the CLI.

mod common;

use common::MutationSession;
use serde_json::{Value, json};
use std::fs;
use std::path::Path;

fn outline(session: &MutationSession, file: &Path, args: &[&str]) -> Value {
    let mut command = vec!["outline", file.to_str().unwrap()];
    command.extend_from_slice(args);
    session.run(&command)
}

fn layout(name: &str, text: &str) -> String {
    format!("\\begin_layout {name}\n{text}\\end_layout\n")
}

fn inset(name: &str, contents: &str) -> String {
    format!("\\begin_inset {name}\n{contents}\\end_inset\n")
}

fn label(key: &str) -> String {
    inset(
        "CommandInset label",
        &format!("LatexCommand label\nname \"{key}\"\n"),
    )
}

#[test]
fn native_bindings_match_the_lyx_counter_fixture() {
    let session = MutationSession::new();
    let file = session.copy_fixture("Synthetic/outline_audit/counters.lyx", "counters.lyx");
    let report = outline(&session, &file, &["label"]);
    let labels: std::collections::HashMap<_, _> = report["labels"]
        .as_array()
        .unwrap()
        .iter()
        .map(|label| (label["key"].as_str().unwrap(), &label["number"]))
        .collect();
    for (key, number) in [
        ("item:first", "1."),
        ("item:nested", "(a)"),
        ("item:second", "2."),
        ("cha:after-list", "2"),
        ("fn:checked", "2.1"),
        ("cha:after-foot", "2"),
        ("thm:first", "1"),
        ("thm:continued", "1"),
        ("sec:after-branch", "2.1"),
        ("tab:longtable", "2.1"),
        ("tab:after-longtable", "2.1"),
    ] {
        assert_eq!(
            labels.get(key).and_then(|v| v.as_str()),
            Some(number),
            "{key}"
        );
    }
}

#[test]
fn ordered_list_counters_allow_a_following_directive_on_the_same_line() {
    let session = MutationSession::new();
    let source =
        fs::read_to_string(common::fixtures_root().join("Synthetic/outline_audit/counters.lyx"))
            .unwrap();
    for (name, declaration) in [
        ("unquoted.lyx", "LabelCounter enum LabelType Enumerate"),
        ("quoted.lyx", "LabelCounter \"enum\" LabelType Enumerate"),
    ] {
        let file = session.write_file(
            name,
            &source.replace("LabelType Enumerate\n  LabelCounter \"enum\"", declaration),
        );
        let report = outline(&session, &file, &["label"]);
        let labels = report["labels"].as_array().unwrap();
        for (key, number) in [
            ("item:first", "1."),
            ("item:nested", "(a)"),
            ("item:second", "2."),
        ] {
            let label = labels.iter().find(|label| label["key"] == key).unwrap();
            assert_eq!(label["number"], number, "{name}: {key}");
        }
    }
}

fn reference(keys: &str) -> String {
    inset(
        "CommandInset ref",
        &format!("LatexCommand ref\nreference \"{keys}\"\n"),
    )
}

fn caption(text: &str) -> String {
    inset(
        "Caption Standard",
        &layout("Plain Layout", &format!("{text}\n")),
    )
}

fn float(kind: &str, body: &str) -> String {
    inset(
        &format!("Float {kind}"),
        &format!(
            "placement document\nwide false\nsideways false\nstatus open\n{}",
            layout("Plain Layout", body)
        ),
    )
}

fn graphics(filename: &str) -> String {
    inset("Graphics", &format!("filename {filename}\n"))
}

#[test]
fn figure_tree_selects_by_filename_number_and_saved_position() {
    let session = MutationSession::new();
    let panel = float("figure", &(caption("Panel A") + &graphics("panel.png")));
    let main = float(
        "figure",
        &(caption("Responses") + &graphics("a.png") + &graphics("b.png") + &panel),
    );
    let drawn = float(
        "figure",
        &(caption("Drawn in ERT")
            + &inset(
                "ERT",
                "status collapsed\n\\begin_layout Plain Layout\nTikZ\n\\end_layout\n",
            )),
    );
    let file = session.write_lyx(
        "figures.lyx",
        &layout("Standard", &(main + &drawn + &graphics("standalone.png"))),
        "\\textclass article\n",
    );

    let all = outline(&session, &file, &["figure"]);
    let items = all["items"].as_array().unwrap();
    assert_eq!(items.len(), 3);
    assert_eq!(items[0]["number"], "1");
    let children = items[0]["children"].as_array().unwrap();
    assert_eq!(children.len(), 3);
    assert_eq!(children[2]["kind"], "subfigure");
    assert_eq!(children[2]["number"], "1a");
    assert_eq!(children[2]["children"][0]["nth"], 5);
    assert_eq!(items[1]["children"], json!([]));
    assert_eq!(items[2]["kind"], "graphics");
    assert_eq!(
        outline(&session, &file, &["figure", "--number", "1"])["items"],
        json!([items[0]])
    );

    let by_name = outline(&session, &file, &["figure", "--filter", "PANEL.PNG"]);
    let by_position = outline(&session, &file, &["figure", "--nth", "5"]);
    assert_eq!(by_name, by_position);
    let graphic = &by_name["items"][0]["children"][0]["children"][0];
    assert_eq!(graphic["filename"], "panel.png");
    let at = graphic["graphics_at"].as_str().unwrap();
    assert!(
        session
            .run(&["read", file.to_str().unwrap(), at])
            .to_string()
            .contains("panel.png")
    );
}

#[test]
fn each_caption_owns_its_counter_and_its_target_text() {
    let session = MutationSession::new();
    let first = caption(&("First caption\n".to_owned() + &label("fig:first")));
    let second = caption(&("Second caption\n".to_owned() + &label("fig:second")));
    let third = caption(&("Third caption\n".to_owned() + &label("fig:third")));
    let body = layout(
        "Standard",
        &(float("figure", &(first + &second)) + &float("figure", &third)),
    );
    let file = session.write_lyx("captions.lyx", &body, "\\textclass article\n");
    let audit = outline(&session, &file, &["label"]);
    let labels = audit["labels"].as_array().unwrap();
    assert_eq!(
        labels
            .iter()
            .map(|label| label["number"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["1", "2", "3"]
    );
    assert_eq!(
        labels
            .iter()
            .map(|label| label["caption"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["First caption", "Second caption", "Third caption"]
    );
    let figures = outline(&session, &file, &["figure"]);
    assert_eq!(figures["items"][0]["number"], "1");
    assert_eq!(figures["items"][1]["number"], "3");
}

#[test]
fn equation_rows_share_numbers_with_formula_labels_and_ignore_inline_math() {
    let session = MutationSession::new();
    let body = r"\begin_inset Formula $\eqref{eq:effect}$
\end_inset
\begin_inset Formula $$p=q$$
\end_inset
\begin_inset Formula \begin{align}
a&=b \label{eq:effect}\\
c&=d \nonumber\\
e&=f \tag*{A}\label{eq:tag}
\end{align}
\end_inset
";
    let file = session.write_lyx(
        "equations.lyx",
        &layout("Standard", body),
        "\\textclass article\n",
    );
    let equations = outline(&session, &file, &["equation"]);
    let items = equations["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["nth"], 1);
    assert_eq!(items[0]["number"], "");
    assert_eq!(items[1]["nth"], 2);
    let rows = items[1]["children"].as_array().unwrap();
    assert_eq!(
        rows.iter()
            .map(|row| row["row"].as_u64().unwrap())
            .collect::<Vec<_>>(),
        [1, 2, 3]
    );
    assert_eq!(
        rows.iter()
            .map(|row| row["number"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["1", "", "A"]
    );
    assert_eq!(rows[0]["labels"], json!(["eq:effect"]));

    let audit = outline(&session, &file, &["label"]);
    let labels = audit["labels"].as_array().unwrap();
    assert_eq!(labels[0]["number"], rows[0]["number"]);
    assert_eq!(labels[0]["references"][0]["cmd"], "eqref");
    assert_eq!(labels[1]["display"], "A");
    assert_eq!(audit["missing"], json!([]));
}

#[test]
fn xalignat_and_xxalignat_advance_numbered_rows() {
    let session = MutationSession::new();
    let body = r"\begin_inset Formula \begin{xalignat}{2}
a&=b & c&=d \label{eq:first}\\
e&=f & g&=h
\end{xalignat}
\end_inset
\begin_inset Formula \begin{xxalignat}{2}
a&=b & c&=d \label{eq:third}\\
e&=f & g&=h
\end{xxalignat}
\end_inset
\begin_inset Formula \begin{equation}
{q \label{eq:fifth}}=p
\end{equation}
\end_inset
";
    let file = session.write_lyx(
        "alignment.lyx",
        &layout("Standard", body),
        "\\textclass article\n",
    );
    let result = outline(&session, &file, &["equation"]);
    assert_eq!(result["items"][0]["children"][1]["number"], "2");
    assert_eq!(result["items"][1]["children"][1]["number"], "4");
    assert_eq!(result["items"][2]["number"], "5");
    let audit = outline(&session, &file, &["label"]);
    assert_eq!(audit["labels"][1]["number"], "3");
    assert_eq!(audit["labels"][2]["key"], "eq:fifth");
    assert_eq!(audit["labels"][2]["number"], "5");
}

#[test]
fn included_targets_resolve_without_taking_report_positions() {
    let session = MutationSession::new();
    let paper = session.copy_fixture("Synthetic/outline_audit/paper.lyx", "paper.lyx");
    let appendix = session.copy_fixture("Synthetic/outline_audit/appendix.lyx", "appendix.lyx");
    let audit = outline(&session, &paper, &["label"]);
    let labels = audit["labels"].as_array().unwrap();
    assert_eq!(
        labels
            .iter()
            .map(|label| label["display"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["Chapter 2", "Chapter 2", "Table 2.1", "Chapter 2"]
    );
    assert_eq!(audit["references"].as_array().unwrap().len(), 1);
    let external = &audit["references"][0];
    assert_eq!(external["key"], "tab:extra");
    assert_eq!(external["target"]["number"], "A.1");
    assert_eq!(external["target"]["file"], "appendix.lyx");
    assert_eq!(external["target"]["caption"], "Additional estimates");
    assert!(external["target"].get("nth").is_none());
    assert_eq!(
        audit["coverage"]["scanned_files"],
        json!(["paper.lyx", "appendix.lyx"])
    );
    let scope = external["host_at"].as_str().unwrap();
    let scoped = outline(&session, &paper, &["brokenrefs", "--scope", scope]);
    assert_eq!(scoped["items"].as_array().unwrap().len(), 1);
    assert_eq!(scoped["items"][0]["key"], "tab:exrta");
    assert_eq!(scoped["items"][0]["status"], "missing");
    assert_eq!(scoped["items"][0]["host_at"], scope);
    let standalone = outline(&session, &appendix, &["brokenrefs"]);
    assert_eq!(standalone["items"][0]["key"], "cha:methods");
    assert_eq!(standalone["items"][0]["status"], "unverified");
    assert_eq!(
        standalone["coverage"]["unscanned"][0]["reason"],
        "standalone_child"
    );
    fs::write(&appendix, [0xff]).unwrap();
    let incomplete = outline(&session, &paper, &["brokenrefs", "--scope", scope]);
    assert_eq!(incomplete["items"].as_array().unwrap().len(), 2);
    assert_eq!(incomplete["items"][0]["key"], "tab:extra");
    assert_eq!(incomplete["items"][1]["key"], "tab:exrta");
    assert!(
        incomplete["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|item| item["status"] == "unverified" && item["at"].is_string())
    );
    assert_eq!(
        incomplete["coverage"]["unscanned"],
        json!([{"file": "appendix.lyx", "kind": "child", "reason": "unreadable"}])
    );
    fs::write(&appendix, "# Interrupted LyX save\n").unwrap();
    let truncated = outline(&session, &paper, &["brokenrefs", "--scope", scope]);
    assert_eq!(truncated["items"][0]["status"], "unverified");
    assert_eq!(
        truncated["coverage"]["unscanned"][0]["reason"],
        "parse_error"
    );
}

#[test]
fn audit_paths_and_unused_keys_are_relative_to_the_named_file() {
    let session = MutationSession::new();
    let main = layout(
        "Section",
        &("Local definition\n".to_owned() + &label("sec:shared")),
    );
    let included = inset(
        "CommandInset include",
        "LatexCommand input\nfilename \"../appendix.lyx\"\n",
    );
    let show_reference = layout(
        "Standard",
        &("See Appendix\n".to_owned() + &reference("sec:extra")),
    );
    let paper = session.write_file("report/paper.lyx", &format!(
        "#LyX 2.5 created this file.\n\\begin_document\n\\begin_header\n\\textclass article\n\\master \"../master.lyx\"\n\\end_header\n\\begin_body\n{}\\end_body\n\\end_document\n",
        layout("Standard", &included) + &main + &show_reference
    ));
    session.write_lyx(
        "appendix.lyx",
        &layout(
            "Section",
            &("Included definition\n".to_owned() + &label("sec:shared") + &label("sec:extra")),
        ),
        "\\textclass article\n",
    );
    let report = outline(
        &session,
        &paper,
        &["label", "--scope", "layout[Standard]:contains(Appendix)"],
    );
    assert_eq!(report["unused"], json!(["sec:shared"]));
    assert_eq!(
        report["coverage"]["scanned_files"],
        json!(["paper.lyx", "../appendix.lyx"])
    );
    let target = &report["references"][0]["target"];
    assert_eq!(target["file"], "../appendix.lyx");
    assert!(target["number"].is_null());
    assert_eq!(target["number_reason"], "master_document_required");
}

#[test]
fn included_caption_uses_the_masters_branch_selection() {
    let session = MutationSession::new();
    let include = inset(
        "CommandInset include",
        "LatexCommand input\nfilename \"appendix.lyx\"\n",
    );
    let paper = session.write_lyx(
        "paper.lyx",
        &layout("Standard", &(reference("tab:extra") + &include)),
        "\\textclass article\n\\branch detail\n\\selected 1\n\\end_branch\n",
    );
    let details = inset(
        "Branch detail",
        &format!(
            "inverted 0\nstatus open\n{}",
            layout("Plain Layout", "Master-visible detail\n")
        ),
    );
    let caption = caption(&("Lead text\n".to_owned() + &details + &label("tab:extra")));
    session.write_lyx(
        "appendix.lyx",
        &layout("Standard", &float("table", &caption)),
        "\\textclass article\n\\branch detail\n\\selected 0\n\\end_branch\n",
    );
    let report = outline(&session, &paper, &["label"]);
    assert!(
        report["references"][0]["target"]["caption"]
            .as_str()
            .unwrap()
            .contains("Master-visible detail")
    );
    assert_eq!(report["references"][0]["target"]["file"], "appendix.lyx");
}

#[test]
fn audit_keeps_duplicate_definitions_and_highlights_repeated_references() {
    let session = MutationSession::new();
    let hidden = inset(
        "Branch draft",
        &format!(
            "inverted 0\nstatus open\n{}",
            layout(
                "Plain Layout",
                &(label("sec:summary") + &reference("sec:summary"))
            )
        ),
    );
    let deleted = layout(
        "Standard",
        &("\\change_deleted 1 100\n".to_owned() + &label("sec:inactive") + "\\change_unchanged\n"),
    );
    let first = layout(
        "Section",
        &("Descriptive statistics\n".to_owned() + &label("sec:summary")),
    );
    let second = layout(
        "Section",
        &("Different target\n".to_owned() + &label("sec:summary")),
    );
    let unused = layout(
        "Section",
        &("Unused section\n".to_owned() + &label("sec:unused")),
    );
    let estimates = layout(
        "Standard",
        &("Café 🙂 Estimates in Section\n".to_owned()
            + &reference("sec:summary")
            + "and\n"
            + &reference("sec:summary")
            + ".\n"),
    );
    let elsewhere = layout(
        "Standard",
        &(reference("sec:summary") + &reference("sec:inactive")),
    );
    let body = layout("Standard", &hidden)
        + &deleted
        + &first
        + &second
        + &unused
        + &estimates
        + &elsewhere;
    let file = session.write_lyx(
        "labels.lyx",
        &body,
        "\\textclass article\n\\branch draft\n\\selected 0\n\\end_branch\n",
    );
    let report = outline(&session, &file, &["label"]);
    assert_eq!(report["unused"], json!(["sec:unused"]));
    assert_eq!(
        report["duplicates"][0]["definitions"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(report["missing"][0]["key"], "sec:inactive");
    assert_eq!(
        report["missing"][0]["inactive_definitions"][0]["file"],
        "labels.lyx"
    );
    let winner = &report["labels"][1];
    assert_eq!(winner["caption"], "Descriptive statistics");
    assert_eq!(winner["use_count"], 3);
    let scoped = outline(
        &session,
        &file,
        &["label", "--scope", "layout[Standard]:contains(Estimates)"],
    );
    let refs = scoped["references"].as_array().unwrap();
    assert_eq!(refs.len(), 2);
    assert_eq!(refs[0]["nth"], winner["references"][0]["nth"]);
    assert_eq!(refs[1]["nth"], winner["references"][1]["nth"]);
    assert_ne!(refs[0]["start"], refs[1]["start"]);
    for reference in refs {
        let text = reference["excerpt"].as_str().unwrap();
        let start = reference["start"].as_u64().unwrap() as usize;
        let end = reference["end"].as_u64().unwrap() as usize;
        assert_eq!(
            text.chars()
                .skip(start)
                .take(end - start)
                .collect::<String>(),
            "inset[CommandInset ref] (sec:summary)"
        );
        assert_eq!(reference["target"]["use_count"], 3);
        assert_eq!(reference["target"]["caption"], "Descriptive statistics");
    }
    let inside_branch = outline(
        &session,
        &file,
        &["label", "--scope", "inset[Branch draft]"],
    );
    assert_eq!(inside_branch["labels"][0]["nth"], 1);
    assert_eq!(inside_branch["references"][0]["nth"], 2);
    assert_eq!(inside_branch["references"][0]["active"], false);
}

#[test]
fn literal_ert_evidence_and_formula_comments_are_handled_conservatively() {
    let session = MutationSession::new();
    let body = r"\begin_inset ERT
status collapsed
\begin_layout Plain Layout
\backslash
label{ert:x}
\backslash
ref{ert:x}
\backslash
label{#1}
\backslash
\backslash
label{escaped}
\end_layout
\begin_layout Plain Layout
% \backslash
label{commented}
\end_layout
\begin_layout Plain Layout
\backslash
cref{ert:x,#1}
\end_layout
\begin_layout Plain Layout
\backslash
ref% the argument follows below
\end_layout
\begin_layout Plain Layout
{ert:x}
\end_layout
\begin_layout Plain Layout
\backslash
label{ert:continued% } ignored
\end_layout
\begin_layout Plain Layout
}
\end_layout
\end_inset
\begin_inset Formula \begin{equation}
x=y \label{eq:valid} % \label{eq:comment}
\end{equation}
\end_inset
";
    let text = layout(
        "Standard",
        &(body.to_owned() + &reference("ert:x,eq:valid,ert:continued")),
    );
    let file = session.write_lyx("literal.lyx", &text, "\\textclass article\n");
    let audit = outline(&session, &file, &["label"]);
    let keys = audit["labels"]
        .as_array()
        .unwrap()
        .iter()
        .map(|label| label["key"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(keys, ["ert:x", "ert:continued", "eq:valid"]);
    assert_eq!(audit["missing"], json!([]));
    let pending = audit["unverified"].as_array().unwrap();
    assert_eq!(pending.len(), 5);
    assert_eq!(pending[0]["source"], "ert");
    assert_eq!(pending[1]["cmd"], "cref");
    assert_eq!(pending[2]["cmd"], "ref");
    assert_eq!(pending[3]["source"], "native");
    assert_eq!(pending[3]["ert_definitions"][0]["file"], "literal.lyx");
    assert_eq!(pending[4]["key"], "ert:continued");
}

#[test]
fn citation_coverage_tracks_one_line_entries_active_bibitems_and_read_failures() {
    let session = MutationSession::new();
    session.write_file(
        "one source.bib",
        "@comment removed source @article{removed, title={Removed}}\n@article{one_line, title={One line}, year={2026}}\n",
    );
    let other = session.write_file("other.bib", "@book{other, title={Other}}\n");
    let body = inset(
        "CommandInset citation",
        "LatexCommand cite\nkey \"one_line,manual,other,absent,removed\"\n",
    ) + &inset(
        "CommandInset bibtex",
        "LatexCommand bibtex\nbibfiles \"one source,other\"\n",
    ) + &inset(
        "CommandInset bibitem",
        "LatexCommand bibitem\nkey \"manual\"\n",
    ) + "Manual entry\n";
    let file = session.write_lyx(
        "citations.lyx",
        &layout("Standard", &body),
        "\\textclass article\n",
    );
    let complete = outline(&session, &file, &["brokenrefs"]);
    assert_eq!(complete["items"].as_array().unwrap().len(), 2);
    assert_eq!(complete["items"][0]["kind"], "citation");
    assert_eq!(complete["items"][0]["key"], "absent");
    assert_eq!(complete["items"][0]["status"], "missing");
    assert_eq!(complete["items"][1]["key"], "removed");
    assert_eq!(complete["items"][1]["status"], "missing");
    fs::write(
        &other,
        "@book{other, title={Other}, broken}\n@book{malformed, title=}\n",
    )
    .unwrap();
    let malformed = outline(&session, &file, &["brokenrefs"]);
    assert_eq!(malformed["items"].as_array().unwrap().len(), 2);
    assert_eq!(malformed["items"][0]["key"], "absent");
    assert_eq!(malformed["items"][0]["status"], "unverified");
    assert_eq!(
        malformed["coverage"]["unscanned"][0]["reason"],
        "parse_error"
    );
    fs::remove_file(other).unwrap();
    let incomplete = outline(&session, &file, &["brokenrefs"]);
    assert_eq!(incomplete["items"].as_array().unwrap().len(), 3);
    assert_eq!(incomplete["items"][0]["status"], "unverified");
    assert_eq!(
        incomplete["coverage"]["unscanned"][0]["kind"],
        "bibliography"
    );
}

#[test]
fn changes_identify_only_terminal_paragraph_marks_even_in_a_footnote() {
    let session = MutationSession::new();
    let file = session.copy_fixture("Synthetic/paragraph_breaks.lyx", "breaks.lyx");
    let changes = outline(&session, &file, &["change"]);
    let items = changes["items"].as_array().unwrap();
    assert_eq!(items.len(), 6);
    for (i, item) in items.iter().enumerate() {
        assert_eq!(item["nth"], i + 1);
        assert_eq!(
            item.get("paragraph_break"),
            matches!(i, 0 | 3 | 5).then_some(&Value::Bool(true)),
            "{item}"
        );
    }
    assert_eq!(items[0]["snippet"], "");
    assert_eq!(items[2]["snippet"], "inset[Formula] ($x$)");
    assert_eq!(items[3]["author_name"], "Bob");
    assert!(items[3]["at"].as_str().unwrap().contains("Plain Layout"));
    assert_eq!(items[5]["snippet"], "Removed");
}

#[test]
fn changes_keep_saved_ids_and_positions_when_resolving_reviewers() {
    let session = MutationSession::new();
    let file = session.copy_fixture("Synthetic/review_changes.lyx", "review.lyx");
    let changes = outline(
        &session,
        &file,
        &["change", "--scope", "layout[Standard]:nth-match(2)"],
    );
    let items = changes["items"].as_array().unwrap();
    assert_eq!(items.len(), 3);
    for (index, (id, name)) in [(1, "Alice"), (2, "Bob"), (1, "Alice")].iter().enumerate() {
        assert_eq!(items[index]["author"], *id);
        assert_eq!(items[index]["author_name"], *name);
        assert_eq!(items[index]["nth"], index + 2);
        assert_eq!(items[index]["at"], items[0]["at"]);
    }
    let file = session.write_lyx(
        "authors.lyx",
        &layout("Standard", "\\change_inserted -1 1\nA\n\\change_deleted 2 2\nB\n\\change_inserted 3 3\nC\n\\change_deleted 4 4\nD\n\\change_unchanged\n"),
        "\\author -1 \"Alex\"\n\\author 2 \"Alex\"\n\\author 3 \"Alice\"\n\\author 3 \"Bob\"\n",
    );
    let changes = outline(&session, &file, &["change"]);
    let items = changes["items"].as_array().unwrap();
    assert_eq!(items.len(), 4);
    for (item, (id, name)) in
        items
            .iter()
            .zip([(-1, Some("Alex")), (2, Some("Alex")), (3, None), (4, None)])
    {
        assert_eq!(item["author"], id);
        assert_eq!(item.get("author_name"), Some(&json!(name)));
    }
    assert_eq!(
        outline(&session, &file, &["change", "--filter", "Alex"])["items"],
        json!([])
    );
}

#[test]
fn discovers_document_lists_and_locally_defined_lists() {
    let session = MutationSession::new();
    let header = r#"\textclass article
\author 1 "Alice"
\author 2 "Bob"
\branch draft
\selected 0
\end_branch
\begin_local_layout
Format 111
OutlinerName cases "Case Studies"
Style Case
  AddToToc cases
End
Float
  Type algorithm
  GuiName Algorithm
  ListName Algorithms
End
\end_local_layout
"#;
    let content = inset("Foot", &layout("Plain Layout", "A footnote\n"))
        + &inset("Note Greyedout", &layout("Plain Layout", "A greyed note\n"))
        + &inset(
            "Note Comment",
            &layout("Plain Layout", "An editorial note\n"),
        )
        + &inset("Branch draft", &layout("Plain Layout", "Draft text\n"))
        + &inset(
            "CommandInset include",
            "LatexCommand verbatiminput\nfilename excerpt.txt\n",
        )
        + &inset("listings", &layout("Plain Layout", "let x = 1;\n"))
        + &inset("Marginal", &layout("Plain Layout", "In the margin\n"))
        + &inset(
            "CommandInset nomencl",
            "LatexCommand nomenclature\nsymbol \"ABC\"\ndescription \"An abbreviation\"\n",
        )
        + &inset(
            "Index subject",
            &layout("Plain Layout", "Sample index term\n"),
        )
        + &inset("FormulaMacro \\newcommand{\\x}{1}", "")
        + &inset("External", "filename data.csv\n")
        + &inset(
            "CommandInset citation",
            "LatexCommand cite\nkey \"citation\"\n",
        )
        + &reference("missing")
        + &float("algorithm", &caption("Algorithm caption"))
        + "\\change_inserted 1 100\nTracked text\n\\change_unchanged\n"
        + &inset(
            "Tabular",
            "<lyxtabular version=\"3\" rows=\"1\" columns=\"1\">\n<features>\n<column change=\"inserted 1 100\">\n<row change=\"deleted 2 200\">\n<cell>\n</cell>\n</row>\n</lyxtabular>\n",
        );
    let file = session.write_lyx(
        "lists.lyx",
        &(layout("Standard", &content) + &layout("Case", "A custom entry\n")),
        header,
    );
    let result = outline(&session, &file, &["--lists"]);
    let counts: std::collections::HashMap<_, _> = result["lists"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| (row["key"].as_str().unwrap(), row["count"].as_u64().unwrap()))
        .collect();
    for key in [
        "footnote",
        "note",
        "branch",
        "child",
        "listing",
        "marginalnote",
        "nomencl",
        "index",
        "index:subject",
        "math-macro",
        "external",
        "citation",
        "algorithm",
        "cases",
    ] {
        assert_eq!(counts.get(key), Some(&1), "missing list {key} in {result}");
    }
    assert_eq!(counts.get("change"), Some(&3));
    assert_eq!(counts.get("brokenrefs"), Some(&2));
    let changes = outline(&session, &file, &["change"]);
    assert_eq!(changes["items"][0]["snippet"], "Tracked text");
    assert_eq!(changes["items"][1]["column"], 1);
    assert_eq!(changes["items"][2]["row"], 1);
    assert_eq!(changes["items"][1]["author_name"], "Alice");
    assert_eq!(changes["items"][2]["author_name"], "Bob");
    assert!(changes["items"][1].get("paragraph_break").is_none());
    assert!(changes["items"][2].get("paragraph_break").is_none());
    assert_eq!(
        outline(&session, &file, &["note", "--scope", "inset[Note Comment]"])["items"][0]["text"],
        "An editorial note"
    );
    assert_eq!(
        outline(&session, &file, &["algorithm"])["items"][0]["caption"],
        "Algorithm caption"
    );
    assert_eq!(
        outline(&session, &file, &["cases"])["items"][0]["text"],
        "A custom entry"
    );
}

#[test]
fn table_picker_skips_custom_outline_entries_without_renumbering_grids() {
    let session = MutationSession::new();
    let header = "\\textclass article\n\\begin_local_layout\nStyle TableRemark\n  AddToToc table\nEnd\n\\end_local_layout\n";
    let body = layout("TableRemark", "Custom table heading\n")
        + &layout(
            "Standard",
            &inset(
                "Tabular",
                "<lyxtabular version=\"3\" rows=\"1\" columns=\"1\">\n<features>\n<column>\n<row>\n<cell>\n\\begin_inset Text\n\\begin_layout Plain Layout\nGrid cell\n\\end_layout\n\\end_inset\n</cell>\n</row>\n</lyxtabular>\n",
            ),
        );
    let file = session.write_lyx("table.lyx", &body, header);
    let lists = outline(&session, &file, &["table"]);
    assert_eq!(lists["items"][0]["text"], "Custom table heading");
    assert_eq!(lists["items"][1]["nth"], 2);
    let default = session.run(&["table", file.to_str().unwrap()]);
    let by_position = session.run(&["table", file.to_str().unwrap(), "--nth", "2"]);
    assert_eq!(default, by_position);
    assert_eq!(default["data"], json!([["Grid cell"]]));
}

#[path = "properties/audit.rs"]
mod generated;
