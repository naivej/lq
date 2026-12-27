use lq::{latex_to_mathml, parse_newcommands, render_formula_html, unwrap_latex_source};
use proptest::prelude::*;

proptest! {
    #![proptest_config(crate::common::property_cases(128))]

    // DL153. MathML Core uses actual mathematical letters. An inner font
    // declaration must not change either neighboring identifier.
    #[test]
    fn font_groups_map_every_letter_and_restore_the_outer_font(
        letters in "[a-z]{1,18}",
        font in prop::sample::select(vec![
            ("mathbf", 0x1d41a),
            ("boldsymbol", 0x1d482),
            ("mathsf", 0x1d5ba),
            ("mathtt", 0x1d68a),
            ("mathbb", 0x1d552),
            ("mathds", 0x1d552),
        ]),
    ) {
        let (name, base) = font;
        let html = latex_to_mathml(&format!("Q\\{name}{{{letters}}}Z"), None, 0);
        let mut expected = String::from("Q");
        for ch in letters.chars() {
            expected.push(char::from_u32(base + ch as u32 - 'a' as u32).unwrap());
        }
        expected.push('Z');
        let glyphs: String = html
            .split("<mi>")
            .skip(1)
            .map(|part| part.split_once("</mi>").unwrap().0)
            .collect();
        prop_assert_eq!(glyphs, expected, "{}", html);
        prop_assert!(!html.contains("mathvariant"));
    }

    // DL154. A fence can open in one cell and close across an alignment
    // character or a row break. Invisible delimiters do not print dots.
    #[test]
    fn braces_and_invisible_fences_do_not_swallow_matrix_boundaries(
        rows in 1..6usize,
        cols in 1..6usize,
        open in prop::sample::select(vec!["\\{", "\\left\\{", "\\left\\lbrace ", "\\left."]),
        close in prop::sample::select(vec!["\\}", "\\right\\}", "\\right\\rbrace ", "\\right."]),
        gap in any::<bool>(),
    ) {
        let mut data = vec![vec!["x".to_owned(); cols]; rows];
        data[0][0].insert_str(0, open);
        data[rows - 1][cols - 1].push_str(close);
        let rows_text: Vec<_> = data.iter().map(|row| row.join(" & ")).collect();
        let sep = if gap { "\\\\[2pt]\n" } else { "\\\\ " };
        let src = format!(
            "\\begin{{array}}{{{}}}{}\\end{{array}}",
            "c".repeat(cols),
            rows_text.join(sep)
        );
        let html = latex_to_mathml(&src, None, 0);
        for (part, n) in [
            ("<mtr>", rows),
            ("<mtd>", rows * cols),
            ("<mi>x</mi>", rows * cols),
            ("<mo>{</mo>", usize::from(!open.ends_with('.'))),
            ("<mo>}</mo>", usize::from(!close.ends_with('.'))),
            ("<mo>.</mo>", 0),
            ("<mo>\\</mo>", 0),
        ] {
            prop_assert_eq!(
                html.matches(part).count(),
                n,
                "{} in {} for {}",
                part,
                html,
                src
            );
        }
    }

    // DL130. Preserve escaped text, the source annotation and the wrapper,
    // including LyX's empty display formula and whitespace-only inline math.
    #[test]
    fn formulas_keep_empty_display_and_escape_the_annotation(
        content in "[a-zA-Z0-9<>&é🙂]{0,26}",
        pad in "[ \t\n]{0,6}",
        wrapper in 0..5usize,
    ) {
        let (left, right) = [
            ("$", "$"),
            ("$$", "$$"),
            ("\\[", "\\]"),
            ("\\begin{equation}", "\\end{equation}"),
            ("\\begin{equation*}", "\\end{equation*}"),
        ][wrapper];
        let src = format!("{pad}{left}{pad}{content}{pad}{right}{pad}");
        let unwrapped = unwrap_latex_source(&src);
        let display = wrapper != 0 || (content.is_empty() && pad.is_empty());
        prop_assert_eq!(unwrapped.display, display);
        prop_assert_eq!(unwrapped.numbered, wrapper == 3);
        prop_assert_eq!(&unwrapped.body, &content);
        let html = render_formula_html(&src, &[Some("17")], None);
        let escaped = content
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        prop_assert!(
            html.contains(&format!("application/x-tex\">{escaped}</annotation>")),
            "{}",
            html
        );
        prop_assert_eq!(html.contains("display=\"block\""), display);
        prop_assert_eq!(html.contains("class=\"eqno\""), wrapper == 3);
    }

    #[test]
    fn aligned_numbers_stay_on_their_rows_with_tags_suppression_and_nested_matrices(
        forms in prop::collection::vec(0..5usize, 2..12),
        env in prop::sample::select(vec![
            "align", "alignat", "xalignat", "flalign", "gather", "eqnarray",
        ]),
        spacing in any::<bool>(),
        nested in any::<bool>(),
    ) {
        let mut rows = Vec::new();
        let mut expected = Vec::new();
        let mut numbers = Vec::new();
        for (i, &form) in forms.iter().enumerate() {
            numbers.push((i + 13).to_string());
            let cmd = ["", "\\notag", "\\nonumber", "\\tag{custom}", "\\tag*{raw}"][form];
            let matrix = if nested && i % 2 == 0 {
                "\\begin{pmatrix}a&b\\\\c&d\\end{pmatrix}"
            } else {
                "x"
            };
            rows.push(format!("{matrix}&={i}\\label{{eq:row{i}}}{cmd}"));
            expected.push(match form {
                0 => Some(format!("({})", i + 13)),
                3 => Some("(custom)".into()),
                4 => Some("raw".into()),
                _ => None,
            });
        }
        let cols = if env.ends_with("at") { "{2}" } else { "" };
        let sep = if spacing { "\\\\*[4pt]\n" } else { "\\\\\n" };
        let src = format!("\\begin{{{env}}}{cols}{}\\end{{{env}}}", rows.join(sep));
        let numbers: Vec<_> = numbers.iter().map(|n| Some(n.as_str())).collect();
        let html = render_formula_html(&src, &numbers, None);
        let actual: Vec<_> = html
            .split("<span class=\"formula-row\">")
            .skip(1)
            .map(|row| {
                row.split_once("class=\"eqno\">")
                    .map(|(_, s)| s.split_once("</span>").unwrap().0.to_owned())
            })
            .collect();
        prop_assert_eq!(actual, expected, "{} => {}", src, html);
        prop_assert!(!html.contains("eq:row"));
    }
}

proptest! {
    #![proptest_config(crate::common::property_cases(40))]

    // DL130, DL132. Preserve optional arguments in nested commands and
    // stop following a cycle or a long chain at the documented fallback.
    #[test]
    fn optional_arguments_keep_frame_color_and_recursion_has_a_visible_fallback(
        text in "[a-z]{1,9}",
        color in prop::sample::select(vec!["red", "green", "blue", "white"]),
        override_default in any::<bool>(),
        cycle in any::<bool>(),
        n in 1..90usize,
    ) {
        let mut preamble = String::from(r"\newcommand{\fr}[3][white]{\fcolorbox{#2}{#1}{$#3$}}");
        let name = |i| format!("cmd{}", "a".repeat(i));
        for i in 0..n {
            let target = if i + 1 < n {
                format!("\\{}", name(i + 1))
            } else if cycle {
                format!("\\{}", name(0))
            } else {
                "Z".into()
            };
            preamble.push_str(&format!("\\newcommand{{\\{}}}{{{target}}}", name(i)));
        }
        let macros = parse_newcommands(&preamble);
        let option = if override_default {
            format!("[{color}]")
        } else {
            String::new()
        };
        let src = format!("\\fr{option}{{{color}}}{{\\underline{{{text}}}}}");
        let html = latex_to_mathml(&src, Some(&macros), 0);
        let background = if override_default { color } else { "white" };
        prop_assert!(
            html.contains(&format!("border:2px solid {color}")),
            "{}",
            html
        );
        prop_assert!(
            html.contains(&format!("mathbackground=\"{background}\"")),
            "{}",
            html
        );
        prop_assert!(html.contains("notation=\"bottom\""));
        let result = latex_to_mathml("\\cmd", Some(&macros), 0);
        if cycle || n > 64 {
            // Stop at the first repeated invocation, or at the depth limit.
            let index = if cycle && n <= 64 { 0 } else { 64 };
            prop_assert_eq!(result, format!("<mtext>\\{}</mtext>", name(index)));
        } else {
            prop_assert_eq!(result, "<mi>Z</mi>");
        }
    }

    #[test]
    fn a_truncated_preamble_keeps_only_complete_definitions(
        ch in prop::sample::select(vec!["字", "é", "🙂", "ξ"]),
        prefix in "[a-z]{0,8}",
        depth in 1..6usize,
    ) {
        let source = format!(
            "\\newcommand{{\\ok}}{{x}}\\newcommand{{\\incomplete}}{}{prefix}{ch}",
            "{".repeat(depth)
        );
        let macros = parse_newcommands(&source);
        prop_assert_eq!(macros.len(), 1);
        prop_assert_eq!(&macros["ok"].body, "x");
    }

    // InsetMathMacroTemplate diagnoses arities above nine. Unsupported
    // declarations must never allocate or read that many arguments.
    #[test]
    fn unsupported_argument_counts_leave_later_definitions_usable(
        count in 10..=u32::MAX,
        name in "[a-z]{1,20}",
    ) {
        let source =
            format!("\\newcommand{{\\bad{name}}}[{count}]{{#1}}\\newcommand{{\\good}}[1]{{#1}}");
        let macros = parse_newcommands(&source);
        prop_assert_eq!(macros.len(), 1);
        prop_assert_eq!(macros["good"].nargs, 1);
    }

    // DL132. A depth limit alone lets siblings multiply at every step.
    // Start just below the old depth cap so this test is cheap on old builds.
    #[test]
    fn recursive_macros_stop_on_the_active_call_and_keep_following_symbols(
        branches in 2..4usize,
        left in "[a-f]{1,8}",
        right in "[g-z]{1,8}",
        indirect in any::<bool>(),
    ) {
        let body = if indirect { "\\other" } else { "\\again" };
        let one = std::iter::repeat_n(body, branches)
            .collect::<Vec<_>>()
            .join("+");
        let macros = parse_newcommands(&format!(
            "\\newcommand{{\\again}}{{{one}}}\\newcommand{{\\other}}{{\\again}}"
        ));
        let out = latex_to_mathml(&format!("{left}+\\again+{right}"), Some(&macros), 56);
        prop_assert!(out.contains("\\again"));
        prop_assert!(
            out.matches("\\again").count() <= branches,
            "{} repetitions",
            out.matches("\\again").count()
        );
        prop_assert!(
            out.contains(&format!("<mi>{}</mi>", right.chars().last().unwrap())),
            "{}",
            out.len()
        );
    }

    #[test]
    fn substitution_keeps_escaped_delimiters_and_never_reexpands_an_arguments_slots(
        prefix in "[a-z]{1,7}",
        escaped in prop::sample::select(vec![r"\#1", r"\{", r"\}", r"\$", r"\#2", r"\{\#1\}"]),
        nested in 1..7usize,
    ) {
        let macros =
            parse_newcommands(r"\newcommand{\pair}[2]{#1+#2}\newcommand{\braced}[1]{[#1]}");
        let mut argument = format!("{escaped}Z");
        let mut expected = argument.clone();
        for i in 0..nested {
            argument = format!("\\braced{{{argument}}}");
            expected = if i == 0 {
                format!("[{expected}]")
            } else {
                format!("[{{{expected}}}]")
            };
        }
        let tex = format!("\\pair{{{prefix}}}{{{argument}}}+X");
        let actual = latex_to_mathml(&tex, Some(&macros), 0);
        let plain = latex_to_mathml(&format!("{{{prefix}+{{{expected}}}}}+X"), None, 0);
        prop_assert_eq!(actual, plain, "{}", tex);
    }

    // Acyclic branching can be large too. Preserve the TeX annotation and
    // show the unexpanded invocation when its work budget is exhausted.
    #[test]
    fn wide_expansions_have_a_visible_fallback_with_a_complete_source_annotation(
        levels in 12..15usize,
        symbol in "[a-z]",
    ) {
        let name = |i| format!("cmd{}", "a".repeat(i));
        let mut preamble = String::new();
        for i in 0..=levels {
            let child = name(i + 1);
            let body = if i == levels {
                symbol.clone()
            } else {
                format!("\\{child}+\\{child}")
            };
            preamble.push_str(&format!("\\newcommand{{\\{}}}{{{body}}}", name(i)));
        }
        let commands = parse_newcommands(&preamble);
        let html = render_formula_html(r"$\cmd+Z$", &[], Some(&commands));
        prop_assert!(
            html.contains("<mtext>\\cmd</mtext>"),
            "{} bytes",
            html.len()
        );
        prop_assert!(html.contains("<mi>Z</mi>"));
        prop_assert!(
            html.contains(r#"<annotation encoding="application/x-tex">\cmd+Z</annotation>"#)
        );
        prop_assert!(html.len() < 1024);
    }

    // A matrix starts with its first cell, including a group or square
    // bracket. LyX 2.5.0 exported {A+B} in pmatrix, [a] in matrix and
    // {Q+R} in aligned. Only array, subarray and alignedat have a mandatory
    // group before the first cell (MathParser.cpp).
    #[test]
    fn first_matrix_cells_are_content_after_only_the_environment_options(
        env in prop::sample::select(vec![
            "pmatrix",
            "matrix",
            "bmatrix",
            "Bmatrix",
            "smallmatrix",
            "vmatrix",
            "Vmatrix",
            "aligned",
            "alignedat",
            "gathered",
            "cases",
            "split",
            "array",
            "subarray",
        ]),
        count in 1..10usize,
        letter in "[a-z]",
        align in prop::sample::select(vec!["", "[t]", "[b]"]),
        bracket in any::<bool>(),
    ) {
        let takes_position = matches!(
            env,
            "array" | "subarray" | "aligned" | "alignedat" | "gathered"
        );
        let columns = match env {
            "array" => "{cc}",
            "subarray" => "{c}",
            "alignedat" => "{1}",
            _ => "",
        };
        let position = if takes_position { align } else { "" };
        let content = format!("{letter}+β");
        let cell = if bracket && !takes_position {
            format!("[{content}]")
        } else {
            format!("{{{content}}}")
        };
        let line = if matches!(env, "subarray" | "gathered") {
            cell
        } else {
            format!("{cell}&9")
        };
        // A bracket immediately after \\ is the optional row spacing,
        // even for a plain matrix. Fill that slot before the next cell.
        let body = vec![line; count].join("\\\\[2pt]");
        let tex = format!("\\begin{{{env}}}{position}{columns}{body}\\end{{{env}}}");
        let html = latex_to_mathml(&tex, None, 0);
        prop_assert_eq!(html.matches("<mtr>").count(), count, "{}", tex);
        prop_assert_eq!(html.matches("<mi>β</mi>").count(), count, "{}", html);
        prop_assert_eq!(
            html.matches(&format!("<mi>{letter}</mi>")).count(),
            count,
            "{}",
            html
        );
        prop_assert_eq!(html.matches("<mo>+</mo>").count(), count, "{}", html);
        prop_assert!(!html.contains("<mn>1</mn>"), "{}", html);
        prop_assert!(!html.contains("<mn>2</mn>"), "{}", html);
    }

    // DL130, c4140c6. LyX exported H^{λ} as H^{\lambda}. Every
    // Unicode script and the terms after it survive a trip through \ce.
    #[test]
    fn chemical_terms_advance_by_character_and_preserve_bonds_and_arrow_labels(
        ch in prop::sample::select(vec!['λ', 'β', 'μ', 'é', '文', '𝛅', 'Å', '∞']),
        sub in any::<bool>(),
        grouped in any::<bool>(),
        direction in any::<bool>(),
        bonds in prop::collection::vec(0..3usize, 1..10),
    ) {
        let standalone = latex_to_mathml(&format!("\\ce{{H{ch}Z}}"), None, 0);
        prop_assert!(
            standalone.contains(ch) && standalone.contains(">Z</mi>"),
            "{}",
            standalone
        );
        let (script, tag) = if sub { ('_', "msub") } else { ('^', "msup") };
        let arg = if grouped {
            format!("{{{ch}}}")
        } else {
            ch.to_string()
        };
        let arrow = if direction { "->" } else { "<-" };
        let glyph = if direction { '→' } else { '←' };
        let tex = format!("\\ce{{H{script}{arg} {arrow}[{ch}][k] O2}}");
        let lookup = latex_to_mathml(&tex, None, 0);
        prop_assert_eq!(lookup.matches(ch).count(), 2, "{}", lookup);
        let script_end = format!("<mi>{ch}</mi></{tag}>");
        prop_assert!(lookup.contains(&script_end), "{}", lookup);
        let labels = format!("<munderover><mo>{glyph}</mo><mi>k</mi><mi>{ch}</mi></munderover>");
        prop_assert!(lookup.contains(&labels), "{}", lookup);
        prop_assert!(lookup.contains("<mn>2</mn></msub>"), "{}", lookup);
        let bond_names = ["sbond", "dbond", "tbond"];
        let operators = ['−', '=', '≡'];
        let chain = bonds
            .iter()
            .map(|&n| format!("\\{} B", bond_names[n]))
            .collect::<String>();
        let result = latex_to_mathml(&format!("\\ce{{A{chain}}}"), None, 0);
        let signs: String = result
            .split("<mo>")
            .skip(1)
            .map(|tail| tail.chars().next().unwrap())
            .collect();
        let expected: String = bonds.iter().map(|&i| operators[i]).collect();
        prop_assert_eq!(signs, expected, "{}", result);
    }
}

proptest! {
    #![proptest_config(crate::common::property_cases(12))]

    // Check the CLI process too. Its stack can be smaller than the test
    // thread's. A fallback must leave both the document and next formula
    // available, even for commands that start a parser on their arguments.
    #[test]
    fn deeply_nested_commands_fall_back_to_escaped_tex_and_resume_after_the_formula(
        levels in 500..3000usize,
        wrappers in prop::collection::vec(
            prop::sample::select(vec![
                ("{", "}"),
                ("\\sqrt{", "}"),
                ("\\textcolor{red}{", "}"),
                ("\\frac{", "}{1}"),
                ("\\left(", "\\right)"),
                ("\\displaystyle ", ""),
                ("\\ensuremath{", "}"),
                ("\\phantom{", "}"),
                ("\\substack{", "}"),
            ]),
            1..5,
        ),
    ) {
        use crate::common::{MutationSession, path_arg};
        let terms = wrappers.iter().cycle().take(levels).collect::<Vec<_>>();
        let shallow = &terms[..8];
        let mut short = shallow.iter().map(|t| t.0).collect::<String>();
        short.push('x');
        short.extend(shallow.iter().rev().map(|t| t.1));
        prop_assert!(
            latex_to_mathml(&short, None, 0).contains("<mi>x</mi>"),
            "{}",
            short
        );
        let mut source = terms.iter().map(|t| t.0).collect::<String>();
        source.push_str("x<y");
        source.extend(terms.iter().rev().map(|t| t.1));
        let body = format!(
            "\\begin_layout Standard\n\\begin_inset Formula ${source}$\n\\end_inset\nFollowing\n\
             \\begin_inset Formula $Z$\n\\end_inset\n\\end_layout\n"
        );
        let session = MutationSession::new();
        let file = session.write_lyx("depth.lyx", &body, "\\textclass article\n");
        let result = session.run(&["preview", path_arg(&file)]);
        let html = result["html"].as_str().unwrap();
        let escaped = source.replace('<', "&lt;");
        let literal = format!("<mtext>{escaped}</mtext>");
        let annotation = format!("application/x-tex\">{escaped}</annotation>");
        prop_assert!(html.contains(&literal), "{} bytes of source", source.len());
        prop_assert!(html.contains(&annotation));
        prop_assert!(html.contains("Following") && html.contains("<mi>Z</mi>"));
    }

    #[test]
    fn deeply_nested_scripts_share_the_formula_limit_and_leave_the_next_paragraph_visible(
        depth in prop_oneof![Just(63usize), Just(64usize), Just(65usize), 700..3_000usize],
        terms in prop::collection::vec(
            prop::sample::select(vec!["x^{", "x_{", "\\sum^{", "\\sum_{"]),
            1..8,
        ),
    ) {
        use crate::common::{MutationSession, path_arg};
        let mut src = terms
            .iter()
            .cycle()
            .take(depth)
            .copied()
            .collect::<String>();
        src.push_str("x<y");
        src.push_str(&"}".repeat(depth));
        let body = format!(
            "\\begin_layout Standard\n\\begin_inset Formula ${src}$\n\\end_inset\n\\end_layout\n\
             \\begin_layout Standard\nFollowing\n\\begin_inset Formula $Z$\n\\end_inset\n\\end_layout\n"
        );
        let env = MutationSession::new();
        let path = env.write_lyx("scripts.lyx", &body, "\\textclass article\n");
        let page = env.run(&["preview", path_arg(&path)]);
        let html = page["html"].as_str().unwrap();
        let escaped = src.replace('<', "&lt;");
        let shown = format!("<mtext>{escaped}</mtext>");
        let annotation = format!("application/x-tex\">{escaped}</annotation>");
        prop_assert_eq!(html.contains(&shown), depth > 64, "{}", depth);
        prop_assert_eq!(html.contains("<mo>&lt;</mo>"), depth <= 64, "{}", depth);
        prop_assert!(html.contains(&annotation));
        prop_assert!(html.contains("Following") && html.contains("<mi>Z</mi>"));
    }
}

proptest! {
    #![proptest_config(crate::common::property_cases(140))]

    #[test]
    fn scripts_stay_on_their_atom_and_rows_never_cross_a_matrix_cell(
        atoms in prop::collection::vec(
            (
                prop::sample::select(vec![
                    ("x", "<mi>x</mi>"),
                    ("0123", "<mn>0123</mn>"),
                    ("Ω", "<mi>Ω</mi>"),
                    ("<", "<mo>&lt;</mo>"),
                    (">", "<mo>&gt;</mo>"),
                    ("...", "<mo>…</mo>"),
                    ("{}", "<mrow/>"),
                    ("\\&", "<mo>&amp;</mo>"),
                    ("\\beta", "<mi>β</mi>"),
                    ("\\sum", "<mo largeop=\"true\">∑</mo>"),
                    ("{x+y}", "<mrow><mi>x</mi><mo>+</mo><mi>y</mi></mrow>"),
                    ("\\text{z}", "<mtext>z</mtext>"),
                ]),
                any::<bool>(),
                any::<bool>(),
                any::<bool>(),
                0..5usize,
            ),
            1..27,
        ),
        width in 1..8usize,
        matrix in any::<bool>(),
    ) {
        let mut cells = Vec::new();
        let mut expected = Vec::new();
        for chunk in atoms.chunks(if matrix { width } else { atoms.len() }) {
            let mut tex = Vec::new();
            let mut rendered = Vec::new();
            for &((input, base), lower, upper, reverse, n) in chunk {
                let sub = if lower { "_{3}" } else { "" };
                let sup = if upper { "^a" } else { "" };
                let marks = "'".repeat(n);
                tex.push(if reverse {
                    format!("{input}{sup}{marks}{sub}")
                } else {
                    format!("{input}{sub}{sup}{marks}")
                });
                let mut superscript = if upper {
                    "<mi>a</mi>".to_owned()
                } else {
                    String::new()
                };
                for _ in 0..n {
                    let prime = "<mo>′</mo>";
                    superscript = if superscript.is_empty() {
                        prime.into()
                    } else {
                        format!("<mrow>{superscript}{prime}</mrow>")
                    };
                }
                let tag = match (input == "\\sum", lower, upper || n > 0) {
                    (_, false, false) => {
                        rendered.push(base.to_owned());
                        continue;
                    }
                    (false, true, false) => "msub",
                    (false, false, true) => "msup",
                    (false, true, true) => "msubsup",
                    (true, true, false) => "munder",
                    (true, false, true) => "mover",
                    (true, true, true) => "munderover",
                };
                let subscript = if lower { "<mn>3</mn>" } else { "" };
                rendered.push(format!("<{tag}>{base}{subscript}{superscript}</{tag}>"));
            }
            cells.push(tex.join(" "));
            let body = rendered.concat();
            let row = if rendered.len() > 1 {
                format!("<mrow>{body}</mrow>")
            } else {
                body
            };
            expected.push(if matrix {
                format!("<mtd>{row}</mtd>")
            } else {
                row
            });
        }
        let mut source = cells.join("&");
        let mut html = expected.concat();
        if matrix {
            source = format!("\\begin{{matrix}}{source}\\end{{matrix}}");
            html = format!("<mtable><mtr>{html}</mtr></mtable>");
        }
        prop_assert_eq!(latex_to_mathml(&source, None, 0), html, "{}", source);
    }

    #[test]
    fn infix_fractions_take_the_preceding_atom_without_grouping_its_neighbors(
        pairs in prop::collection::vec((any::<bool>(), 0..5usize, any::<bool>()), 1..9),
    ) {
        let mut tex = Vec::new();
        let mut atoms = Vec::new();
        for (bracket, run, marked) in pairs {
            for _ in 0..run {
                atoms.push("<mi>Z</mi>".to_owned());
                tex.push("Z".to_owned());
            }
            let (open, command, close) = if bracket {
                ("[", "brack", "]")
            } else {
                ("{", "brace", "}")
            };
            let left = if marked {
                "<msup><mi>x</mi><mn>2</mn></msup>"
            } else {
                "<mi>x</mi>"
            };
            let script = if marked { "^2" } else { "" };
            tex.push(format!("x{script}\\{command} y"));
            atoms.push(format!("<mrow><mo>{open}</mo><mfrac linethickness=\"0\">{left}<mi>y</mi></mfrac><mo>{close}</mo></mrow>"));
        }
        let source = tex.join(" ");
        let html = atoms.concat();
        let expected = if atoms.len() == 1 {
            html
        } else {
            format!("<mrow>{html}</mrow>")
        };
        prop_assert_eq!(latex_to_mathml(&source, None, 0), expected, "{}", source);
    }

    #[test]
    fn successive_chemical_scripts_wrap_only_their_term_in_input_order(
        labels in prop::collection::vec(
            (
                any::<bool>(),
                any::<bool>(),
                prop::sample::select(vec![
                    ("3", "<mn>3</mn>"),
                    ("λ", "<mi>λ</mi>"),
                    ("b", "<mi>b</mi>"),
                    ("{12}", "<mn>12</mn>"),
                ]),
                prop::sample::select(vec!["", " ", "\t"]),
            ),
            1..92,
        ),
        index in any::<bool>(),
        before in any::<bool>(),
    ) {
        let mut tex = String::from(if before { "\\ce{N+H" } else { "\\ce{H" });
        let mut expected = String::from("<mi mathvariant=\"normal\">H</mi>");
        if index {
            tex.push('2');
            expected = format!("<msub>{expected}<mn>2</mn></msub>");
        }
        for (upper, group, (raw, term), space) in labels {
            let (operator, wrapper) = if upper { ('^', "msup") } else { ('_', "msub") };
            tex.push_str(space);
            tex.push(operator);
            if group && !raw.starts_with('{') {
                tex.push_str(&format!("{{{raw}}}"));
            } else {
                tex.push_str(raw);
            }
            expected = format!("<{wrapper}>{expected}{term}</{wrapper}>");
        }
        tex.push_str("+O}");
        let first = if before {
            "<mi mathvariant=\"normal\">N</mi><mo>+</mo>"
        } else {
            ""
        };
        let html =
            format!("<mrow>{first}{expected}<mo>+</mo><mi mathvariant=\"normal\">O</mi></mrow>");
        prop_assert_eq!(latex_to_mathml(&tex, None, 0), html, "{}", tex);
    }
}
