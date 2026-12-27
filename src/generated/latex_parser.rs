fn parse_cd_group(line: &str, mut i: usize) -> (&str, usize) {
    if let Some(group) = take_group(line, &mut i, '{', '}') {
        return (group, i);
    }
    let b = line.as_bytes();
    let start = i;
    while i < b.len() {
        let ch = b[i] as char;
        if matches!(ch, '@' | '>' | '<' | 'A' | 'V' | '|' | '=' | '.') {
            break;
        }
        i += 1;
    }
    (&line[start..i], i)
}

fn arrow_with_scripts(ch: &str, top: &str, bottom: &str) -> String {
    let arrow = format!("<mo>{ch}</mo>");
    match (top.is_empty(), bottom.is_empty()) {
        (false, false) => format!("<munderover>{arrow}{bottom}{top}</munderover>"),
        (false, true) => format!("<mover>{arrow}{top}</mover>"),
        (true, false) => format!("<munder>{arrow}{bottom}</munder>"),
        (true, true) => arrow,
    }
}

fn labeled_arrow(ch: &str, over: &str, under: &str, work: &mut MathWork) -> String {
    let mut label = |text: &str| {
        if text.is_empty() {
            String::new()
        } else {
            mathml_with_work(text, None, 0, work)
        }
    };
    arrow_with_scripts(ch, &label(over), &label(under))
}

fn parse_cd_arrow(line: &str, at: usize, work: &mut MathWork) -> (String, usize) {
    let after = at + 1; // '@'
    let Some(&mark) = line.as_bytes().get(after) else {
        return (String::new(), after);
    };
    let glyph = match mark {
        b'.' => return (String::new(), after + 1),
        b'=' => return ("<mo>=</mo>".into(), after + 1),
        b'|' => return ("<mo>∥</mo>".into(), after + 1),
        b'>' => "→",
        b'<' => "←",
        b'A' => "↑",
        b'V' => "↓",
        _ => return (String::new(), after),
    };
    let (over, next) = parse_cd_group(line, after + 1);
    if line.as_bytes().get(next) != Some(&mark) {
        return (labeled_arrow(glyph, over, "", work), next);
    }
    let (under, end) = parse_cd_group(line, next + 1);
    let next = end + usize::from(line.as_bytes().get(end) == Some(&mark));
    (labeled_arrow(glyph, over, under, work), next)
}

fn expand_chem_expr(tex: &str, work: &mut MathWork) -> String {
    let s = tex.trim();
    let b = s.as_bytes();
    let mut out = String::new();
    let mut parts = MathRow::new(&mut out);
    let mut i = 0usize;
    while i < b.len() {
        if s[i..].starts_with("<=>") || s[i..].starts_with("<->") {
            parts.next().push_str("<mo>⇌</mo>");
            i += 3;
            continue;
        }
        if s[i..].starts_with("->") || s[i..].starts_with("<-") {
            let arrow = if b[i] == b'-' { "→" } else { "←" };
            i += 2;
            let over = take_group(s, &mut i, '[', ']').unwrap_or_default();
            let under = take_group(s, &mut i, '[', ']').unwrap_or_default();
            parts
                .next()
                .push_str(&labeled_arrow(arrow, over, under, work));
            continue;
        }
        if matches!(b[i], b'^' | b'_') {
            // Each new script wraps the entire previous term. Collect the
            // arguments first so we can emit the opening tags from outside
            // in and then render each argument once, in source order.
            let mut scripts = Vec::new();
            while i < b.len() && matches!(b[i], b'^' | b'_') {
                let upper = b[i] == b'^';
                i += 1;
                let script =
                    take_group(s, &mut i, '{', '}').unwrap_or_else(|| take_scalar(s, &mut i));
                scripts.push((upper, script));
                while i < b.len() && (b[i] as char).is_whitespace() {
                    i += 1;
                }
            }
            let prev = parts.take_last();
            let dest = parts.next();
            for &(upper, _) in scripts.iter().rev() {
                dest.push_str(if upper { "<msup>" } else { "<msub>" });
            }
            dest.push_str(prev.as_deref().unwrap_or("<mrow/>"));
            for (upper, script) in scripts {
                write_subexpression(dest, script, None, 0, work);
                dest.push_str(if upper { "</msup>" } else { "</msub>" });
            }
            continue;
        }
        if b[i].is_ascii_digit() {
            let start = i;
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1;
            }
            let n = &s[start..i];
            if parts.last().is_some_and(|p| p.starts_with("<mi")) {
                let prev = parts.take_last().unwrap();
                write!(parts.next(), "<msub>{prev}<mn>{n}</mn></msub>").unwrap();
            } else {
                write!(parts.next(), "<mn>{n}</mn>").unwrap();
            }
            continue;
        }
        if b[i].is_ascii_alphabetic() {
            let start = i;
            i += 1;
            if i < b.len() && b[i].is_ascii_lowercase() {
                i += 1;
            }
            write!(
                parts.next(),
                "<mi mathvariant=\"normal\">{}</mi>",
                &s[start..i]
            )
            .unwrap();
            continue;
        }
        if matches!(b[i], b'+' | b'-' | b'(' | b')' | b'[' | b']') {
            write!(parts.next(), "<mo>{}</mo>", b[i] as char).unwrap();
            i += 1;
            continue;
        }
        if (b[i] as char).is_whitespace() {
            i += 1;
            continue;
        }
        if b[i] == b'\\' {
            write_subexpression(parts.next(), &s[i..], None, 0, work);
            break;
        }
        let ch = take_scalar(s, &mut i);
        let dest = parts.next();
        dest.push_str("<mtext>");
        push_escaped(dest, ch);
        dest.push_str("</mtext>");
    }
    if parts.last().is_none() {
        return "<mrow/>".into();
    }
    parts.finish();
    out
}

struct Parser<'a> {
    s: &'a str,
    i: usize,
    macros: Option<&'a MathMacroMap>,
    macro_depth: usize,
    work: &'a mut MathWork,
    font: MathFontState,
}

impl<'a> Parser<'a> {
    fn new(
        s: &'a str,
        macros: Option<&'a MathMacroMap>,
        macro_depth: usize,
        work: &'a mut MathWork,
    ) -> Self {
        Self {
            s,
            i: 0,
            macros,
            macro_depth,
            work,
            font: DEFAULT_MATH_FONT,
        }
    }

    fn peek(&self) -> Option<char> {
        self.s[self.i.min(self.s.len())..].chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.i += c.len_utf8();
        Some(c)
    }

    fn starts_lit(&self, lit: &str) -> bool {
        self.s.get(self.i..).is_some_and(|t| t.starts_with(lit))
    }

    fn with_font(&mut self, patch: FontPatch, body: impl FnOnce(&mut Self) -> String) -> String {
        let prev = self.font;
        self.font = MathFontState {
            family: patch.family.unwrap_or(prev.family),
            series: patch.series.unwrap_or(prev.series),
            shape: patch.shape.unwrap_or(prev.shape),
        };
        let out = body(self);
        self.font = prev;
        out
    }

    fn write_ident(&self, out: &mut String, ch: &str) {
        let glyph = if is_default_font(self.font) {
            ch
        } else {
            styled_alphanum(ch, self.font)
        };
        out.push_str(if needs_upright_mi(self.font) {
            "<mi mathvariant=\"normal\">"
        } else {
            "<mi>"
        });
        push_escaped(out, glyph);
        out.push_str("</mi>");
    }

    fn write_number(&self, out: &mut String, n: &str) {
        let upright = needs_upright_mi(self.font);
        out.push_str(if upright {
            "<mn mathvariant=\"normal\">"
        } else {
            "<mn>"
        });
        if is_default_font(self.font) || upright {
            out.push_str(n);
        } else {
            // A numeric token is a run of ASCII digits.
            for i in 0..n.len() {
                out.push_str(styled_alphanum(&n[i..i + 1], self.font));
            }
        }
        out.push_str("</mn>");
    }

    fn parse_expr(&mut self) -> String {
        let mut out = String::new();
        self.write_expr(&mut out);
        out
    }

    fn write_expr(&mut self, out: &mut String) {
        let mut parts = MathRow::new(out);
        while self.i < self.s.len() {
            if self.peek() == Some('}') {
                break;
            }
            if matches!(self.peek(), Some('&' | '\n' | '\r')) {
                self.i += 1;
                continue;
            }
            self.write_scripted(parts.next());
            self.skip_space();
            if self.starts_command("brack") || self.starts_command("brace") {
                self.i += 1;
                let (open, close) = if self.read_word() == "brack" {
                    ("[", "]")
                } else {
                    ("{", "}")
                };
                let left = parts.take_last().unwrap_or_default();
                let dest = parts.next();
                dest.push_str("<mrow><mo>");
                dest.push_str(open);
                dest.push_str("</mo><mfrac linethickness=\"0\">");
                dest.push_str(&left);
                self.write_scripted(dest);
                dest.push_str("</mfrac><mo>");
                dest.push_str(close);
                dest.push_str("</mo></mrow>");
            }
        }
        parts.finish();
    }

    fn parse_with_scripts(&mut self) -> String {
        let mut out = String::new();
        self.write_scripted(&mut out);
        out
    }

    fn write_scripted(&mut self, out: &mut String) {
        // The base stays open until all its scripts have been parsed.
        // A chain of braced superscripts can recurse without nesting bases.
        if !self.enter_atom() {
            return;
        }
        let start = out.len();
        self.write_atom(out);
        let mut sub = None;
        let mut sup = None;
        let mut primes = 0usize;
        while self.i < self.s.len() {
            self.skip_space();
            match self.peek() {
                Some('_') => {
                    self.i += 1;
                    sub = Some(self.parse_group_or_atom());
                }
                Some('^') => {
                    self.i += 1;
                    sup = Some(self.parse_group_or_atom());
                    primes = 0;
                }
                Some('\'') => {
                    self.i += 1;
                    primes += 1;
                }
                _ => break,
            }
        }
        self.work.depth -= 1;
        if sub.is_none() && sup.is_none() && primes == 0 {
            return;
        }
        let large = out[start..].contains("largeop=\"true\"");
        let (open, close) = match (large, sub.is_some(), sup.is_some() || primes > 0) {
            (true, true, true) => ("<munderover>", "</munderover>"),
            (false, true, true) => ("<msubsup>", "</msubsup>"),
            (true, true, false) => ("<munder>", "</munder>"),
            (false, true, false) => ("<msub>", "</msub>"),
            (true, false, _) => ("<mover>", "</mover>"),
            (false, false, _) => ("<msup>", "</msup>"),
        };
        out.insert_str(start, open);
        if let Some(sub) = sub {
            out.push_str(&sub);
        }
        if sup.is_some() || primes > 0 {
            // Consecutive primes nest to the left. Defer their wrappers
            // until the superscript is final, then write each one once.
            let wrappers = primes - usize::from(sup.is_none());
            for _ in 0..wrappers {
                out.push_str("<mrow>");
            }
            out.push_str(sup.as_deref().unwrap_or("<mo>′</mo>"));
            for _ in 0..wrappers {
                out.push_str("<mo>′</mo></mrow>");
            }
        }
        out.push_str(close);
    }

    fn parse_group_or_atom(&mut self) -> String {
        let mut out = String::new();
        self.skip_space();
        if self.peek() == Some('{') {
            self.write_group(&mut out);
        } else if self.enter_atom() {
            self.write_atom(&mut out);
            self.work.depth -= 1;
        }
        out
    }

    fn write_group(&mut self, out: &mut String) {
        self.i += 1;
        let start = out.len();
        self.write_expr(out);
        if self.peek() == Some('}') {
            self.i += 1;
        }
        if out.len() == start {
            out.push_str("<mrow/>");
        }
    }

    fn enter_atom(&mut self) -> bool {
        if self.work.too_deep || self.work.depth > MAX_MATH_NESTING {
            self.work.too_deep = true;
            self.i = self.s.len();
            return false;
        }
        self.work.depth += 1;
        true
    }

    fn write_atom(&mut self, out: &mut String) {
        self.skip_space();
        let Some(ch) = self.peek() else {
            return;
        };
        match ch {
            '{' => return self.write_group(out),
            '\\' => {
                let atom = self.parse_command();
                if out.is_empty() {
                    *out = atom;
                } else {
                    out.push_str(&atom);
                }
                return;
            }
            '.' if self.starts_lit("...") => {
                self.i += 3;
                out.push_str("<mo>…</mo>");
                return;
            }
            _ => {}
        }
        let start = self.i;
        self.bump();
        if ch.is_ascii_digit() {
            while self.peek().is_some_and(|c| c.is_ascii_digit()) {
                self.i += 1;
            }
            self.write_number(out, &self.s[start..self.i]);
        } else if matches!(
            ch,
            '=' | '+' | '-' | '*' | '/' | ',' | ':' | ';' | '(' | ')' | '[' | ']' | '|' | '<' | '>'
        ) {
            out.push_str("<mo>");
            push_escaped(out, &self.s[start..self.i]);
            out.push_str("</mo>");
        } else if ch == '\'' {
            out.push_str("<mo>′</mo>");
        } else {
            self.write_ident(out, &self.s[start..self.i]);
        }
    }

    fn parse_cd(&mut self) -> String {
        let rest = &self.s[self.i..];
        let end_at = rest.find("\\end{CD}");
        let raw = if let Some(at) = end_at {
            rest[..at].trim()
        } else {
            rest.trim()
        };
        self.i = if let Some(at) = end_at {
            self.i + at + "\\end{CD}".len()
        } else {
            self.s.len()
        };
        let mut table = String::from("<mtable columnspacing=\"0.4em\" rowspacing=\"0.4em\">");
        for line in raw.split("\\\\").map(str::trim).filter(|l| !l.is_empty()) {
            table.push_str("<mtr>");
            self.write_cd_line(line, &mut table);
            table.push_str("</mtr>");
        }
        table.push_str("</mtable>");
        table
    }

    fn write_cd_line(&mut self, line: &str, table: &mut String) {
        let vertical = line.starts_with('@');
        let mut i = 0;
        while i < line.len() {
            // The horizontal-arrow columns are empty in vertical rows.
            if vertical && i != 0 {
                table.push_str("<mtd></mtd>");
            }
            table.push_str("<mtd>");
            if line.as_bytes()[i] == b'@' {
                let (html, next) = parse_cd_arrow(line, i, self.work);
                table.push_str(&html);
                i = next;
            } else {
                let end = line[i..].find('@').map_or(line.len(), |at| i + at);
                let cell = line[i..end].trim();
                if !cell.is_empty() {
                    write_subexpression(table, cell, None, 0, self.work);
                }
                i = end;
            }
            table.push_str("</mtd>");
        }
    }

    fn parse_matrix(&mut self, env: &str) -> String {
        self.skip_space();
        // Match LyX's MathParser. In a matrix, split or cases the first
        // bracket or group is already part of the first cell.
        if matches!(
            env,
            "array" | "subarray" | "aligned" | "alignedat" | "gathered"
        ) {
            self.optional_argument();
        }
        self.skip_space();
        if matches!(env, "array" | "subarray" | "alignedat") {
            self.read_group_text();
        }
        let (open, close) = matrix_fences(env).unwrap_or(("", ""));
        let mut table = String::new();
        if !open.is_empty() {
            table.push_str("<mrow>");
            table.push_str(&fence_mo(open));
        }
        table.push_str("<mtable>");
        let start = table.len();
        loop {
            self.skip_space();
            if matches!(self.peek(), Some('\n' | '\r')) {
                self.i += 1;
                continue;
            }
            if self.starts_command("end") {
                self.i += 1 + "end".len();
                self.read_group_text();
                break;
            }
            if self.i >= self.s.len() {
                break;
            }
            let row_start = table.len();
            let mut populated = false;
            table.push_str("<mtr>");
            loop {
                let at = self.i;
                table.push_str("<mtd>");
                let start = table.len();
                self.write_matrix_cell(&mut table);
                populated |= !self.s[at..self.i].trim().is_empty();
                if table.len() == start {
                    table.push_str("<mrow/>");
                }
                table.push_str("</mtd>");
                if self.peek() != Some('&') {
                    break;
                }
                // Even '&\end{matrix}' introduces one more cell.
                self.i += 1;
            }
            table.push_str("</mtr>");
            if self.starts_lit("\\\\") {
                self.i += 2;
                self.skip_space();
                self.optional_argument();
                continue;
            }
            if !self.starts_command("end") {
                break;
            }
            // As in LyX's delEmptyLastRow, a blank final row is not a
            // change to the matrix shape. Inner blank rows are explicit.
            if !populated && row_start > start {
                table.truncate(row_start);
            }
        }
        table.push_str("</mtable>");
        if !open.is_empty() {
            table.push_str(&fence_mo(close));
            table.push_str("</mrow>");
        }
        table
    }

    fn write_matrix_cell(&mut self, out: &mut String) {
        let mut parts = MathRow::new(out);
        while self.i < self.s.len() {
            self.skip_space();
            if self.peek() == Some('&') {
                break;
            }
            if self.starts_lit("\\\\") {
                break;
            }
            if self.starts_command("end") {
                break;
            }
            if matches!(self.peek(), Some('\n' | '\r')) {
                self.i += 1;
                continue;
            }
            self.write_scripted(parts.next());
        }
        parts.finish();
    }

    fn expand_macro(&mut self, start: usize, name: &str, definition: &MathMacro) -> String {
        if self.macro_depth >= MAX_MACRO_EXPANSION_DEPTH || definition.nargs > MAX_MACRO_ARGS {
            return format!("<mtext>\\{name}</mtext>");
        }
        let mut args = Vec::with_capacity(definition.nargs);
        if definition.nargs > 0
            && let Some(default) = &definition.optional_default
        {
            if let Some((value, tail)) = self.s[self.i..]
                .strip_prefix('[')
                .and_then(|s| s.split_once(']'))
            {
                args.push(Cow::Borrowed(value));
                self.i = self.s.len() - tail.len();
            } else {
                args.push(Cow::Borrowed(default.as_str()));
            }
        }
        while args.len() < definition.nargs {
            self.skip_space();
            let Some((value, tail)) = braced_argument(&self.s[self.i..]) else {
                args.push(Cow::Borrowed(""));
                continue;
            };
            self.i = self.s.len() - tail.len();
            args.push(value);
        }
        let invocation = self.s[start..self.i].trim_end();
        let fallback = || format!("<mtext>{}</mtext>", escape_live_html(invocation));
        // The same macro may be nested with a different argument. Only a
        // repeated invocation on this path denotes a cycle.
        if self.work.charge(invocation.len()).is_none()
            || self.work.active.iter().any(|call| call == invocation)
        {
            return fallback();
        }
        let Some(body) = self.work.substitute(&definition.body, &args) else {
            return fallback();
        };
        self.work.active.push(invocation.to_owned());
        let html = mathml_with_work(&body, self.macros, self.macro_depth + 1, self.work);
        self.work.active.pop();
        if self.work.remaining.is_some() {
            html
        } else {
            fallback()
        }
    }

    fn attach_brace_limits(&mut self, brace: String) -> String {
        let mut sub: Option<String> = None;
        let mut sup: Option<String> = None;
        while self.i < self.s.len() {
            self.skip_space();
            if self.peek() == Some('_') {
                self.i += 1;
                sub = Some(self.parse_group_or_atom());
                continue;
            }
            if self.peek() == Some('^') {
                self.i += 1;
                sup = Some(self.parse_group_or_atom());
                continue;
            }
            break;
        }
        match (sub, sup) {
            (Some(sub), Some(sup)) => format!("<munderover>{brace}{sub}{sup}</munderover>"),
            (Some(sub), None) => format!("<munder>{brace}{sub}</munder>"),
            (None, Some(sup)) => format!("<mover>{brace}{sup}</mover>"),
            (None, None) => brace,
        }
    }

    fn parse_side_scripts(&mut self, tex: &str) -> (String, String) {
        let mut p = Parser::new(tex, None, 0, self.work);
        let mut sub = "<none/>".to_string();
        let mut sup = "<none/>".to_string();
        while p.i < p.s.len() {
            p.skip_space();
            if p.i >= p.s.len() {
                break;
            }
            if p.peek() == Some('_') {
                p.i += 1;
                let s = p.parse_group_or_atom();
                sub = if s.is_empty() { "<none/>".into() } else { s };
                continue;
            }
            if p.peek() == Some('^') {
                p.i += 1;
                let s = p.parse_group_or_atom();
                sup = if s.is_empty() { "<none/>".into() } else { s };
                continue;
            }
            if p.peek() == Some('\'') {
                p.i += 1;
                let primes = "<mo>′</mo>";
                sup = if sup != "<none/>" {
                    format!("<mrow>{sup}{primes}</mrow>")
                } else {
                    primes.into()
                };
                continue;
            }
            break;
        }
        (sub, sup)
    }

    fn wrap_fences(&self, open: &str, inner: &str, close: Option<&str>) -> String {
        let a = fence_mo(open);
        let b = close.map(fence_mo).unwrap_or_default();
        if a.is_empty() && b.is_empty() {
            return inner.to_string();
        }
        format!("<mrow>{a}{inner}{b}</mrow>")
    }

    fn at_fence_break(&self) -> bool {
        if self.peek() == Some('&') {
            return true;
        }
        if self.starts_lit("\\\\") {
            return true;
        }
        self.starts_command("end")
    }

    fn read_delimiter(&mut self) -> String {
        self.skip_space();
        if self.peek() == Some('.') {
            self.i += 1;
            return String::new();
        }
        if self.peek() == Some('\\') {
            self.i += 1;
            if self.peek().is_some_and(|c| !c.is_ascii_alphabetic()) {
                let ch = self.bump().unwrap();
                if ch == '{' || ch == '}' {
                    return ch.to_string();
                }
                if ch == '.' {
                    return String::new();
                }
                if ch == '|' {
                    return "∥".into();
                }
                return ch.to_string();
            }
            let mut name = String::new();
            while self.peek().is_some_and(|c| c.is_ascii_alphabetic()) {
                name.push(self.bump().unwrap());
            }
            return match name.as_str() {
                "lvert" | "rvert" | "vert" => "|".into(),
                "lVert" | "rVert" | "Vert" => "∥".into(),
                "langle" => "⟨".into(),
                "rangle" => "⟩".into(),
                "lbrace" => "{".into(),
                "rbrace" => "}".into(),
                "lceil" => "⌈".into(),
                "rceil" => "⌉".into(),
                "lfloor" => "⌊".into(),
                "rfloor" => "⌋".into(),
                "backslash" => "\\".into(),
                _ => lookup_sym_mo(&name).unwrap_or(&name).to_string(),
            };
        }
        self.bump().map(|c| c.to_string()).unwrap_or_default()
    }

    fn read_group_text(&mut self) -> &'a str {
        self.skip_space();
        take_group(self.s, &mut self.i, '{', '}').unwrap_or_default()
    }

    fn parse_expr_until(&mut self, stop: char) -> String {
        let mut out = String::new();
        let mut parts = MathRow::new(&mut out);
        while self.i < self.s.len() && self.peek() != Some(stop) {
            if self.peek() == Some('}') {
                break;
            }
            self.write_scripted(parts.next());
        }
        parts.finish();
        out
    }

    fn starts_command(&self, name: &str) -> bool {
        if self.peek() != Some('\\') {
            return false;
        }
        let rest = &self.s[self.i + 1..];
        if !rest.starts_with(name) {
            return false;
        }
        !rest[name.len()..]
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic())
    }

    fn read_word(&mut self) -> &'a str {
        self.skip_space();
        let start = self.i;
        while self.peek().is_some_and(|c| c.is_ascii_alphabetic()) {
            self.i += 1;
        }
        &self.s[start..self.i]
    }

    fn skip_space(&mut self) {
        while matches!(self.peek(), Some(' ' | '\t')) {
            self.i += 1;
        }
    }
}
