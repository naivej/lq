//! Parsing one math command. Keep recursive argument parsing in small
//! handlers so the parser can stop at its nesting limit on a CLI stack.
use super::*;

impl<'a> Parser<'a> {
    pub(super) fn parse_command(&mut self) -> String {
        let start = self.i;
        self.i += 1;
        let Some(next) = self.peek() else {
            return String::new();
        };
        if !next.is_ascii_alphabetic() {
            self.bump();
            return match next {
                ',' | ':' | ';' | ' ' => "<mspace width='0.16em'/>".into(),
                '\\' => "<mspace linebreak='newline'/>".into(),
                '_' | '%' => format!("<mi>{next}</mi>"),
                _ => format!("<mo>{}</mo>", escape_live_html(&next.to_string())),
            };
        }

        let name = self.read_word();
        self.skip_space();
        if let Some(definition) = self.macros.and_then(|macros| macros.get(name)) {
            return self.expand_macro(start, name, definition);
        }
        if let Some(patch) = math_font_cmd(name) {
            return self.with_font(patch, |p| p.parse_group_or_atom());
        }
        match name {
            "left" => self.parse_left(),
            "right" => fence_mo(&self.read_delimiter()),
            "frac" | "dfrac" | "tfrac" | "cfrac" | "nicefrac" | "unitfrac" | "binom" | "dbinom"
            | "tbinom" | "splitfrac" | "splitdfrac" | "genfrac" => self.fraction(name),
            "sqrt" => self.root(),
            "mbox" | "makebox" | "parbox" | "raisebox" | "boxed" | "fbox" | "framebox"
            | "colorbox" | "fcolorbox" | "color" | "textcolor" => self.box_or_color(name),
            "scriptstyle" | "scriptscriptstyle" | "textstyle" | "displaystyle" => self.sized(name),
            "underline" | "underbar" => self.enclose("bottom"),
            "cancel" => self.enclose("updiagonalstrike"),
            "bcancel" => self.enclose("downdiagonalstrike"),
            "xcancel" => self.enclose("updiagonalstrike downdiagonalstrike"),
            "cancelto" => {
                let to = self.parse_group_or_atom();
                let inner = self.enclose("updiagonalstrike");
                format!("<msup>{inner}{to}</msup>")
            }
            "pmod" | "pod" | "Bra" | "Ket" | "Braket" => self.fenced_term(name),
            "sideset" => self.sideset(),
            "smashoperator" => {
                self.optional_argument();
                self.parse_group_or_atom()
            }
            "substack" => self.substack(),
            "intertext" | "shortintertext" => format!(
                "<mtext>{}</mtext>",
                escape_live_html(self.read_group_text())
            ),
            "unit" => {
                let text = self.group_or_word();
                format!("<mtext>{}</mtext>", escape_live_html(text))
            }
            "ensuremath" | "ce" => {
                if self.peek() != Some('{') {
                    return self.parse_with_scripts();
                }
                let inner = self.read_group_text();
                if name == "ce" {
                    expand_chem_expr(inner, self.work)
                } else {
                    mathml_with_work(inner, None, 0, self.work)
                }
            }
            "footnotesize" | "scriptsize" => self.parse_with_scripts(),
            "lefteqn" | "shoveleft" | "oldstylenums" => self.parse_group_or_atom(),
            "phantom" | "hphantom" | "vphantom" => {
                let inner = self.parse_group_or_atom();
                format!("<mphantom>{inner}</mphantom>")
            }
            "underset" | "overset" | "stackrel" => self.scripted(name),
            "not" => {
                let next = self.parse_with_scripts();
                if next == "<mo>=</mo>" {
                    return "<mo>≠</mo>".into();
                }
                format!("<menclose notation=\"updiagonalstrike\">{next}</menclose>")
            }
            _ if is_text_plain(name) || text_font_style(name).is_some() => self.text_argument(name),
            _ if is_skip_next(name) => self.parse_with_scripts(),
            _ if is_skip_group(name) => {
                self.optional_argument();
                if self.peek() == Some('{') {
                    self.read_group_text();
                }
                String::new()
            }
            _ if name.starts_with('x')
                && (name.contains("arrow")
                    || name.contains("harpoon")
                    || name.contains("hook")) =>
            {
                self.long_arrow(name)
            }
            "overbrace" | "underbrace" | "overbracket" | "underbracket" => self.brace(name),
            "begin" => self.environment(),
            "end" => {
                self.read_group_text();
                String::new()
            }
            _ => self.symbol(name),
        }
    }

    pub(super) fn optional_argument(&mut self) -> Option<String> {
        if self.peek() != Some('[') {
            return None;
        }
        self.i += 1;
        let value = self.parse_expr_until(']');
        if self.peek() == Some(']') {
            self.i += 1;
        }
        Some(value)
    }

    fn group_or_word(&mut self) -> &'a str {
        if self.peek() == Some('{') {
            self.read_group_text()
        } else {
            self.read_word()
        }
    }

    fn enclose(&mut self, notation: &str) -> String {
        format!(
            "<menclose notation=\"{notation}\">{}</menclose>",
            self.parse_group_or_atom()
        )
    }

    fn fraction(&mut self, name: &str) -> String {
        let (left, right, no_rule) = match name {
            "binom" | "dbinom" | "tbinom" => ("", "", true),
            "splitfrac" | "splitdfrac" => ("", "", false),
            "genfrac" => {
                let left = self.read_group_text();
                let right = self.read_group_text();
                let bar = self.read_group_text();
                self.read_group_text();
                (left, right, matches!(bar, "0pt" | "0" | "0mm"))
            }
            _ => {
                self.optional_argument();
                ("", "", false)
            }
        };
        let a = self.parse_group_or_atom();
        let b = self.parse_group_or_atom();
        let rule = if no_rule { " linethickness=\"0\"" } else { "" };
        let frac = format!("<mfrac{rule}>{a}{b}</mfrac>");
        if left.is_empty() && right.is_empty() {
            return frac;
        }
        let fence = |delim: &str| {
            if delim.is_empty() {
                String::new()
            } else {
                format!("<mo>{}</mo>", escape_live_html(delim))
            }
        };
        format!("<mrow>{}{frac}{}</mrow>", fence(left), fence(right))
    }

    fn root(&mut self) -> String {
        let index = self.optional_argument();
        let inner = self.parse_group_or_atom();
        match index {
            Some(i) => format!("<mroot>{inner}{i}</mroot>"),
            None => format!("<msqrt>{inner}</msqrt>"),
        }
    }

    fn box_or_color(&mut self, name: &str) -> String {
        match name {
            "makebox" => {
                while self.optional_argument().is_some() {}
                self.parse_group_or_atom()
            }
            "parbox" => {
                self.optional_argument();
                if self.peek() == Some('{') {
                    self.read_group_text();
                }
                self.parse_group_or_atom()
            }
            "mbox" => self.parse_group_or_atom(),
            "raisebox" => {
                let height = escape_live_html(self.read_group_text().trim());
                let inner = self.parse_group_or_atom();
                format!("<mpadded voffset=\"{height}\">{inner}</mpadded>")
            }
            "boxed" | "framebox" | "fbox" => {
                if name != "boxed" {
                    self.optional_argument();
                }
                self.enclose("box")
            }
            "fcolorbox" => {
                let frame = self.read_group_text();
                let fill = self.read_group_text();
                let inner = self.parse_group_or_atom();
                let border = math_color(frame.trim());
                let bg = math_color(fill.trim());
                format!(
                    "<menclose notation=\"box\" style=\"border:2px solid {};padding:0.15em\"><mstyle mathbackground=\"{}\">{inner}</mstyle></menclose>",
                    escape_live_html(&border),
                    escape_live_html(&bg)
                )
            }
            _ => {
                let color = if name == "color" {
                    self.group_or_word()
                } else {
                    self.read_group_text()
                };
                let inner = if name == "color" {
                    self.parse_expr()
                } else {
                    self.parse_group_or_atom()
                };
                let attr = if name == "colorbox" {
                    "mathbackground"
                } else {
                    "mathcolor"
                };
                format!(
                    "<mstyle {attr}=\"{}\">{inner}</mstyle>",
                    escape_live_html(&math_color(color.trim()))
                )
            }
        }
    }

    fn sized(&mut self, name: &str) -> String {
        let rest = self.parse_expr();
        match name {
            "scriptstyle" => format!("<mstyle mathsize=\"75%\">{rest}</mstyle>"),
            "scriptscriptstyle" => format!("<mstyle mathsize=\"60%\">{rest}</mstyle>"),
            _ => rest,
        }
    }

    fn text_argument(&mut self, name: &str) -> String {
        let text = escape_live_html(self.read_group_text());
        match text_font_style(name) {
            Some(css) => format!("<mtext style=\"{css}\">{text}</mtext>"),
            None => format!("<mtext>{text}</mtext>"),
        }
    }

    fn fenced_term(&mut self, name: &str) -> String {
        let (left, right) = match name {
            "Bra" => ("⟨", "|"),
            "Ket" => ("|", "⟩"),
            "Braket" => ("⟨", "⟩"),
            _ => ("(", ")"),
        };
        let prefix = if name == "pmod" {
            "<mtext>mod </mtext>"
        } else {
            ""
        };
        let inner = self.parse_group_or_atom();
        format!("<mrow><mo>{left}</mo>{prefix}{inner}<mo>{right}</mo></mrow>")
    }

    fn scripted(&mut self, name: &str) -> String {
        let script = self.parse_group_or_atom();
        let base = self.parse_group_or_atom();
        let tag = if name == "underset" {
            "munder"
        } else {
            "mover"
        };
        format!("<{tag}>{base}{script}</{tag}>")
    }

    fn sideset(&mut self) -> String {
        let left = self.read_group_text();
        let right = self.read_group_text();
        let op = self.parse_with_scripts();
        let (lsub, lsup) = self.parse_side_scripts(left);
        let (rsub, rsup) = self.parse_side_scripts(right);
        format!("<mmultiscripts>{op}{rsub}{rsup}<mprescripts/>{lsub}{lsup}</mmultiscripts>")
    }

    fn substack(&mut self) -> String {
        let raw = self.read_group_text();
        let mut rows = String::from("<mtable>");
        for line in raw.split("\\\\") {
            rows.push_str("<mtr><mtd>");
            rows.push_str(&mathml_with_work(line.trim(), None, 0, self.work));
            rows.push_str("</mtd></mtr>");
        }
        rows.push_str("</mtable>");
        rows
    }

    fn long_arrow(&mut self, name: &str) -> String {
        let under = self.optional_argument().unwrap_or_default();
        let over = if self.peek() == Some('{') {
            self.parse_group_or_atom()
        } else {
            String::new()
        };
        let short = name.strip_prefix('x').unwrap_or(name);
        let core = short.strip_prefix("long").unwrap_or(short);
        let glyph = lookup_sym_mo(core)
            .or_else(|| lookup_sym_mo(name))
            .unwrap_or_else(|| {
                if name.to_ascii_lowercase().contains("left") {
                    "←"
                } else {
                    "→"
                }
            });
        arrow_with_scripts(glyph, &over, &under)
    }

    fn brace(&mut self, name: &str) -> String {
        self.optional_argument();
        let inner = self.parse_group_or_atom();
        let (tag, bar) = match name {
            "overbracket" => ("mover", "⎴"),
            "overbrace" => ("mover", "⏞"),
            "underbracket" => ("munder", "⎵"),
            _ => ("munder", "⏟"),
        };
        self.attach_brace_limits(format!("<{tag}>{inner}<mo>{bar}</mo></{tag}>"))
    }

    fn environment(&mut self) -> String {
        let env = self.read_group_text();
        if env == "CD" {
            self.parse_cd()
        } else if matrix_fences(env).is_some() {
            self.parse_matrix(env)
        } else {
            String::new()
        }
    }

    fn symbol(&mut self, name: &str) -> String {
        match name {
            "varliminf" => "<munder><mi>lim</mi><mo>―</mo></munder>".into(),
            "varlimsup" => "<mover><mi>lim</mi><mo>―</mo></mover>".into(),
            "varprojlim" => "<munder><mi>lim</mi><mo>←</mo></munder>".into(),
            "varinjlim" => "<munder><mi>lim</mi><mo>→</mo></munder>".into(),
            "relax" => String::new(),
            "uptau" => "<mi>τ</mi>".into(),
            "uppi" => "<mi>π</mi>".into(),
            "upmu" => "<mi>μ</mi>".into(),
            "upnu" => "<mi>ν</mi>".into(),
            "hfill" | "negmedspace" | "negthickspace" | "negthinspace" => {
                "<mspace width='0.2em'/>".into()
            }
            "hdotsfor" | "dotfill" => {
                if self.peek() == Some('{') {
                    self.read_group_text();
                }
                "<mo>⋯</mo>".into()
            }
            "hrulefill" => "<mo>─</mo>".into(),
            "quad" => "<mspace width='1em'/>".into(),
            "qquad" => "<mspace width='2em'/>".into(),
            "thinspace" => "<mspace width='0.16em'/>".into(),
            _ if let Some(acc) = lookup_accent_over(name) => {
                let inner = self.parse_group_or_atom();
                format!("<mover>{inner}<mo>{}</mo></mover>", escape_live_html(acc))
            }
            _ if let Some(acc) = lookup_accent_under(name) => {
                let inner = self.parse_group_or_atom();
                format!("<munder>{inner}<mo>{}</mo></munder>", escape_live_html(acc))
            }
            _ if is_big_cmd(name) => {
                format!("<mo>{}</mo>", escape_live_html(&self.read_delimiter()))
            }
            _ if let Some(ch) = largeop_char(name) => format!("<mo largeop=\"true\">{ch}</mo>"),
            _ if is_opname(name) => format!("<mi>{name}</mi>"),
            _ if let Some(ch) = lookup_sym_mo(name) => format!("<mo>{ch}</mo>"),
            _ if let Some(ch) = lookup_sym_mi(name) => {
                let mut out = String::new();
                self.write_ident(&mut out, ch);
                out
            }
            _ => {
                if self.peek() == Some('{') {
                    self.read_group_text();
                }
                // Control words are ASCII letters.
                format!("<mi>\\{name}</mi>")
            }
        }
    }

    fn parse_left(&mut self) -> String {
        let open = self.read_delimiter();
        let mut inner = String::new();
        let mut parts = MathRow::new(&mut inner);
        let mut close = None;
        while self.i < self.s.len() && self.peek() != Some('}') {
            self.skip_space();
            if self.at_fence_break() {
                break;
            }
            if self.starts_command("right") {
                self.i += 1 + "right".len();
                close = Some(self.read_delimiter());
                break;
            }
            self.write_scripted(parts.next());
        }
        parts.finish();
        self.wrap_fences(&open, &inner, close.as_deref())
    }
}
