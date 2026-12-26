use lq::{latex_to_mathml, render_formula_html};
use proptest::prelude::*;

fn math(tex: &str) -> String {
    latex_to_mathml(tex, None, 0)
}

proptest! {
    #![proptest_config(crate::common::property_cases(128))]

    // e7449f2. Above and below are opposite to MathML child order. A CD
    // arrow occupies its own matrix cell, with blank cells between columns.
    #[test]
    fn arrow_scripts_stay_with_their_operator_in_diagrams_and_expressions(
        top in "[A-Z]",
        bottom in "[a-z]",
        forward in any::<bool>(),
        columns in 2..9usize,
        show_bottom in any::<bool>(),
    ) {
        let (dir, name, glyph) = if forward {
            ('>', "xrightarrow", '→')
        } else {
            ('<', "xleftarrow", '←')
        };
        let below = if show_bottom {
            format!("[{bottom}]")
        } else {
            String::new()
        };
        let tex = format!("\\{name}{below}{{{top}}}");
        let expected = if show_bottom {
            format!("<munderover><mo>{glyph}</mo><mi>{bottom}</mi><mi>{top}</mi></munderover>")
        } else {
            format!("<mover><mo>{glyph}</mo><mi>{top}</mi></mover>")
        };
        prop_assert_eq!(&math(&tex), &expected);
        let under = if show_bottom {
            format!("{{{bottom}}}")
        } else {
            String::new()
        };
        let arrow = format!("@{dir}{{{top}}}{dir}{under}{dir}");
        let line = vec!["X"; columns].join(&arrow);
        let vertical = if forward { "@AAA" } else { "@VVV" };
        let source = format!(
            "\\begin{{CD}}{line}\\\\{}\\\\{line}\\end{{CD}}",
            vertical.repeat(columns)
        );
        let html = math(&source);
        prop_assert_eq!(html.matches("<mtr>").count(), 3, "{}", html);
        prop_assert_eq!(
            html.matches("<mtd>").count(),
            3 * (2 * columns - 1),
            "{}",
            html
        );
        prop_assert_eq!(
            html.matches(&expected).count(),
            2 * (columns - 1),
            "{}",
            html
        );
        prop_assert_eq!(
            html.matches(if forward { '↑' } else { '↓' }).count(),
            columns
        );
        let display = render_formula_html(&format!("\\[{source}\\]"), &[Some("93")], None);
        prop_assert!(!display.contains("class=\"eqno\""));
    }

    // 31523c8, cf55ee5 and 5a29b06. Every enclosure covers the complete
    // argument. Commands after a colored group keep their original style.
    #[test]
    fn colored_brackets_and_strikes_enclose_the_entire_group(
        letters in "[a-z]{2,15}",
        color in prop::sample::select(vec!["red", "green", "blue", "purple", "black"]),
        command in prop::sample::select(vec![
            ("cancel", "updiagonalstrike"),
            ("bcancel", "downdiagonalstrike"),
            ("xcancel", "updiagonalstrike downdiagonalstrike"),
            ("underline", "bottom"),
            ("underbar", "bottom"),
        ]),
        fence in prop::sample::select(vec![
            ("Bra", '⟨', '|'),
            ("Ket", '|', '⟩'),
            ("Braket", '⟨', '⟩'),
        ]),
    ) {
        let (name, notation) = command;
        let (kind, left, right) = fence;
        let source = format!("\\textcolor{{{color}}}{{\\{name}{{\\{kind}{{{letters}}}}}}}Q");
        let body = letters
            .chars()
            .map(|ch| format!("<mi>{ch}</mi>"))
            .collect::<String>();
        let fenced = format!("<mrow><mo>{left}</mo><mrow>{body}</mrow><mo>{right}</mo></mrow>");
        let expected = format!(
            "<mstyle mathcolor=\"{color}\"><menclose notation=\"{notation}\">{fenced}</menclose></mstyle><mi>Q</mi>"
        );
        let html = math(&source);
        prop_assert!(html.contains(&expected), "{}", html);
    }

    // 2e00739. A size declaration ends with its group. Fraction style and
    // rule thickness are parameters, never extra numerator terms.
    #[test]
    fn generalized_fractions_keep_sized_scripts_and_optional_fences_local(
        style in
            prop::sample::select(vec![("scriptstyle", "75%"), ("scriptscriptstyle", "60%")]),
        bar in prop::sample::select(vec!["", "0", "0pt", "0mm"]),
        fence in prop::sample::select(vec![("(", ")"), ("[", "]"), ("", "")]),
        top in 1..100usize,
        bottom in 100..999usize,
        display in 0..4u8,
    ) {
        let (cmd, size) = style;
        let (left, right) = fence;
        let tex = format!(
            "P{{\\{cmd}\\genfrac{{{left}}}{{{right}}}{{{bar}}}{{{display}}}{{{top}}}{{{bottom}}}}}Q"
        );
        let html = math(&tex);
        let before = format!("<mi>P</mi><mstyle mathsize=\"{size}\">");
        prop_assert!(
            html.contains(&before) && html.contains("</mstyle><mi>Q</mi>"),
            "{}",
            html
        );
        prop_assert_eq!(html.contains("linethickness=\"0\""), !bar.is_empty());
        prop_assert_eq!(html.matches("<mn>").count(), 2);
        let numbers = format!("<mn>{top}</mn><mn>{bottom}</mn></mfrac>");
        prop_assert!(html.contains(&numbers), "{}", html);
        for side in [left, right].iter().filter(|s| !s.is_empty()) {
            prop_assert!(html.contains(&format!("<mo>{side}</mo>")), "{}", html);
        }
        let cfrac = math(&format!("\\cfrac[l]{{{top}}}{{{bottom}}}"));
        prop_assert!(
            cfrac.contains(&numbers) && !cfrac.contains("<mo>[</mo>"),
            "{}",
            cfrac
        );
    }

    // DL130. The script on a brace is a limit, not an ordinary superscript.
    #[test]
    fn brace_limits_and_operator_scripts_keep_their_mathml_roles(
        kind in prop::sample::select(vec![
            ("overbrace", "mover", "⏞", "^"),
            ("underbrace", "munder", "⏟", "_"),
            ("overbracket[3pt]", "mover", "⎴", "^"),
            ("underbracket[2pt]", "munder", "⎵", "_"),
        ]),
        n in 6..128usize,
        symbol in prop::sample::select(vec![("sum", "∑"), ("prod", "∏"), ("bigcup", "⋃")]),
        hidden in 1..14usize,
    ) {
        let (name, tag, accent, script) = kind;
        let html = math(&format!("\\{name}{{A+B}}{script}{{{n}}}"));
        let content = format!(
            "<{tag}><{tag}><mrow><mi>A</mi><mo>+</mo><mi>B</mi></mrow><mo>{accent}</mo></{tag}><mn>{n}</mn></{tag}>"
        );
        prop_assert_eq!(html, content);
        let (op, glyph) = symbol;
        let side = math(&format!("\\sideset{{}}{{'}}\\{op}^{{{n}}}_{{k=1}}"));
        prop_assert!(
            side.contains("<mmultiscripts>") && side.contains("<munderover>"),
            "{}",
            side
        );
        prop_assert!(side.contains(glyph) && side.contains('′'), "{}", side);
        let phantom = math(&format!("^{{{n}}}_{{\\phantom{{{hidden}}}9}}"));
        let padded = format!("<mphantom><mn>{hidden}</mn></mphantom>");
        prop_assert!(
            phantom.contains(&padded) && phantom.contains("<mn>9</mn>"),
            "{}",
            phantom
        );
    }

    // LyX 2.5.0 XHTML emits an empty <mtd> with <mrow/> for D&
    // in a two-column matrix. Only the final entirely blank row goes
    // away. An empty first cell or a blank row inside the matrix stays.
    #[test]
    fn explicit_empty_cells_keep_their_positions_across_row_breaks(
        cols in 2..14usize,
        rows in prop::collection::vec(any::<u16>(), 2..14),
        empty_tail in any::<bool>(),
        array in any::<bool>(),
    ) {
        let mut expected = String::from("<mtable>");
        let mut lines = Vec::new();
        for (i, mask) in rows.iter().enumerate() {
            expected.push_str("<mtr>");
            let mut cells = Vec::new();
            for j in 0..cols {
                let occupied = if i + 1 == rows.len() {
                    j == 0
                } else if i == 0 {
                    j == cols - 1
                } else {
                    mask & (1 << j) != 0
                };
                if occupied {
                    let value = i * cols + j;
                    cells.push(value.to_string());
                    expected.push_str(&format!("<mtd><mn>{value}</mn></mtd>"));
                } else {
                    cells.push(String::new());
                    expected.push_str("<mtd><mrow/></mtd>");
                }
            }
            lines.push(cells.join("&"));
            expected.push_str("</mtr>");
        }
        expected.push_str("</mtable>");
        if empty_tail {
            lines.push("&".repeat(cols - 1));
        }
        let (env, spec) = if array {
            ("array", format!("{{{}}}", "c".repeat(cols)))
        } else {
            ("matrix", String::new())
        };
        let tex = format!(
            "\\begin{{{env}}}{spec}{}\\end{{{env}}}",
            lines.join("\\\\\n")
        );
        prop_assert_eq!(math(&tex), expected, "{}", tex);
    }

    #[test]
    fn chained_atoms_wrap_exactly_once_and_bind_scripts_to_their_bases(
        atoms in prop::collection::vec(
            (
                prop::sample::select(vec![
                    ("x", "<mi>x</mi>"),
                    ("+", "<mo>+</mo>"),
                    ("\\alpha ", "<mi>α</mi>"),
                    ("{2}", "<mn>2</mn>"),
                    ("{}", "<mrow/>"),
                ]),
                prop::option::of(0..50usize),
            ),
            1..110,
        ),
    ) {
        let mut source = String::new();
        let mut expected = String::new();
        if atoms.len() > 1 {
            expected.push_str("<mrow>");
        }
        for ((tex, atom), script) in &atoms {
            source.push_str(tex);
            if let Some(value) = script {
                source.push_str(&format!("_{{{value}}}"));
                expected.push_str(&format!("<msub>{atom}<mn>{value}</mn></msub>"));
            } else {
                expected.push_str(atom);
            }
        }
        if atoms.len() > 1 {
            expected.push_str("</mrow>");
        }
        prop_assert_eq!(math(&source), expected, "{}", source);
    }
}
