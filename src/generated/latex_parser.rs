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
    let mut parts: Vec<String> = Vec::new();
    let mut i = 0usize;
    while i < b.len() {
        if s[i..].starts_with("<=>") || s[i..].starts_with("<->") {
            parts.push("<mo>⇌</mo>".into());
            i += 3;
            continue;
        }
        if s[i..].starts_with("->") || s[i..].starts_with("<-") {
            let arrow = if b[i] == b'-' { "→" } else { "←" };
            i += 2;
            let over = take_group(s, &mut i, '[', ']').unwrap_or_default();
            let under = take_group(s, &mut i, '[', ']').unwrap_or_default();
            parts.push(labeled_arrow(arrow, over, under, work));
            continue;
        }
        if matches!(b[i], b'^' | b'_') {
            let tag = if b[i] == b'^' { "msup" } else { "msub" };
            i += 1;
            let script = take_group(s, &mut i, '{', '}').unwrap_or_else(|| take_scalar(s, &mut i));
            let prev = parts.pop().unwrap_or_else(|| "<mrow/>".into());
            parts.push(format!(
                "<{tag}>{prev}{}</{tag}>",
                mathml_with_work(script, None, 0, work)
            ));
            continue;
        }
        if (b[i] as char).is_ascii_digit() {
            let mut n = String::new();
            while i < b.len() && (b[i] as char).is_ascii_digit() {
                n.push(b[i] as char);
                i += 1;
            }
            if parts
                .last()
                .is_some_and(|p| p.starts_with("<mi"))
            {
                let prev = parts.pop().unwrap();
                parts.push(format!("<msub>{prev}<mn>{n}</mn></msub>"));
            } else {
                parts.push(format!("<mn>{n}</mn>"));
            }
            continue;
        }
        if (b[i] as char).is_ascii_alphabetic() {
            let mut name = String::new();
            name.push(b[i] as char);
            i += 1;
            if i < b.len() && (b[i] as char).is_ascii_lowercase() {
                name.push(b[i] as char);
                i += 1;
            }
            parts.push(format!(
                "<mi mathvariant=\"normal\">{}</mi>",
                escape_live_html(&name)
            ));
            continue;
        }
        if matches!(b[i], b'+' | b'-' | b'(' | b')' | b'[' | b']') {
            let ch = b[i] as char;
            i += 1;
            parts.push(format!("<mo>{}</mo>", escape_live_html(&ch.to_string())));
            continue;
        }
        if (b[i] as char).is_whitespace() {
            i += 1;
            continue;
        }
        if b[i] == b'\\' {
            parts.push(mathml_with_work(&s[i..], None, 0, work));
            break;
        }
        let ch = take_scalar(s, &mut i);
        parts.push(format!("<mtext>{}</mtext>", escape_live_html(ch)));
    }
    match parts.len() {
        0 => "<mrow/>".into(),
        1 => parts.remove(0),
        _ => format!("<mrow>{}</mrow>", parts.join("")),
    }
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

    fn emit_ident(&self, ch: &str) -> String {
        if is_default_font(self.font) {
            return format!("<mi>{}</mi>", escape_live_html(ch));
        }
        let glyph = styled_alphanum(ch, self.font);
        let attr = if needs_upright_mi(self.font) {
            " mathvariant=\"normal\""
        } else {
            ""
        };
        format!("<mi{attr}>{}</mi>", escape_live_html(&glyph))
    }

    fn emit_number(&self, n: &str) -> String {
        if is_default_font(self.font) || needs_upright_mi(self.font) {
            let attr = if needs_upright_mi(self.font) {
                " mathvariant=\"normal\""
            } else {
                ""
            };
            return format!("<mn{attr}>{n}</mn>");
        }
        let glyphs: String = n
            .chars()
            .map(|d| styled_alphanum(&d.to_string(), self.font))
            .collect();
        format!("<mn>{}</mn>", escape_live_html(&glyphs))
    }

    fn parse_expr(&mut self) -> String {
        let mut parts: Vec<String> = Vec::new();
        while self.i < self.s.len() {
            if self.peek() == Some('}') {
                break;
            }
            if self.peek() == Some('&') {
                self.i += 1;
                continue;
            }
            if matches!(self.peek(), Some('\n' | '\r')) {
                self.i += 1;
                continue;
            }
            parts.push(self.parse_with_scripts());
            self.skip_space();
            if self.starts_command("brack") || self.starts_command("brace") {
                let which = if self.starts_command("brack") {
                    "brack"
                } else {
                    "brace"
                };
                self.i += 1 + which.len();
                let right = self.parse_with_scripts();
                let left = parts.pop().unwrap_or_default();
                let (open, close) = if which == "brack" {
                    ("[", "]")
                } else {
                    ("{", "}")
                };
                parts.push(format!(
                    "<mrow><mo>{open}</mo><mfrac linethickness=\"0\">{left}{right}</mfrac><mo>{close}</mo></mrow>"
                ));
            }
        }
        match parts.len() {
            0 => String::new(),
            1 => parts.remove(0),
            _ => format!("<mrow>{}</mrow>", parts.join("")),
        }
    }

    fn parse_with_scripts(&mut self) -> String {
        let base = self.parse_nucleus();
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
            if self.peek() == Some('\'') {
                self.i += 1;
                let primes = "<mo>′</mo>";
                sup = Some(match sup {
                    Some(s) => format!("<mrow>{s}{primes}</mrow>"),
                    None => primes.into(),
                });
                continue;
            }
            break;
        }
        let large = base.contains("largeop=\"true\"");
        match (sub, sup) {
            (Some(sub), Some(sup)) if large => {
                format!("<munderover>{base}{sub}{sup}</munderover>")
            }
            (Some(sub), Some(sup)) => format!("<msubsup>{base}{sub}{sup}</msubsup>"),
            (Some(sub), None) if large => format!("<munder>{base}{sub}</munder>"),
            (Some(sub), None) => format!("<msub>{base}{sub}</msub>"),
            (None, Some(sup)) if large => format!("<mover>{base}{sup}</mover>"),
            (None, Some(sup)) => format!("<msup>{base}{sup}</msup>"),
            (None, None) => base,
        }
    }

    fn parse_group_or_atom(&mut self) -> String {
        self.skip_space();
        if self.peek() == Some('{') {
            self.i += 1;
            let inner = self.parse_expr();
            if self.peek() == Some('}') {
                self.i += 1;
            }
            return if inner.is_empty() {
                "<mrow/>".into()
            } else {
                inner
            };
        }
        self.parse_nucleus()
    }

    fn parse_nucleus(&mut self) -> String {
        if self.work.too_deep || self.work.depth > MAX_MATH_NESTING {
            self.work.too_deep = true;
            self.i = self.s.len();
            return String::new();
        }
        self.work.depth += 1;
        let atom = self.parse_atom();
        self.work.depth -= 1;
        atom
    }

    fn parse_atom(&mut self) -> String {
        self.skip_space();
        if self.i >= self.s.len() {
            return String::new();
        }
        let ch = self.peek().unwrap();
        if ch == '{' {
            return self.parse_group_or_atom();
        }
        if ch == '\\' {
            return self.parse_command();
        }
        if ch == '.' && self.starts_lit("...") {
            self.i += 3;
            return "<mo>…</mo>".into();
        }
        self.bump();
        if ch.is_ascii_digit() {
            let mut n = ch.to_string();
            while self.peek().is_some_and(|c| c.is_ascii_digit()) {
                n.push(self.bump().unwrap());
            }
            return self.emit_number(&n);
        }
        if ch.is_ascii_alphabetic() {
            return self.emit_ident(&ch.to_string());
        }
        if matches!(
            ch,
            '=' | '+'
                | '-'
                | '*'
                | '/'
                | ','
                | ':'
                | ';'
                | '('
                | ')'
                | '['
                | ']'
                | '|'
                | '<'
                | '>'
        ) {
            return format!("<mo>{}</mo>", escape_live_html(&ch.to_string()));
        }
        if ch == '\'' {
            return "<mo>′</mo>".into();
        }
        self.emit_ident(&ch.to_string())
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
        let rows: Vec<String> = raw
            .split("\\\\")
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(|line| {
                let cells = self.parse_cd_line(line);
                format!(
                    "<mtr>{}</mtr>",
                    cells
                        .into_iter()
                        .map(|c| format!("<mtd>{c}</mtd>"))
                        .collect::<Vec<_>>()
                        .join("")
                )
            })
            .collect();
        format!(
            "<mtable columnspacing=\"0.4em\" rowspacing=\"0.4em\">{}</mtable>",
            rows.join("")
        )
    }

    fn parse_cd_line(&mut self, line: &str) -> Vec<String> {
        let mut cells = Vec::new();
        let mut i = 0usize;
        let take_text = |i: &mut usize, work: &mut MathWork| -> String {
            let start = *i;
            while *i < line.len() && line.as_bytes()[*i] != b'@' {
                *i += 1;
            }
            let raw = line[start..*i].trim();
            if raw.is_empty() {
                String::new()
            } else {
                mathml_with_work(raw, None, 0, work)
            }
        };
        if !line.starts_with('@') {
            cells.push(take_text(&mut i, self.work));
        }
        while i < line.len() {
            if line.as_bytes()[i] != b'@' {
                cells.push(take_text(&mut i, self.work));
                continue;
            }
            let (html, next) = parse_cd_arrow(line, i, self.work);
            i = next;
            cells.push(html);
            if i < line.len() && line.as_bytes()[i] != b'@' {
                cells.push(take_text(&mut i, self.work));
            }
        }
        if line.starts_with('@') {
            let mut padded = Vec::new();
            for (c, cell) in cells.iter().enumerate() {
                padded.push(cell.clone());
                if c < cells.len() - 1 {
                    padded.push(String::new());
                }
            }
            return padded;
        }
        cells
    }

    fn parse_matrix(&mut self, env: &str) -> String {
        self.skip_space();
        // Match LyX's MathParser. In a matrix, split or cases the first
        // bracket or group is already part of the first cell.
        if matches!(env, "array" | "subarray" | "aligned" | "alignedat" | "gathered")
            && self.peek() == Some('[')
        {
            self.i += 1;
            self.parse_expr_until(']');
            if self.peek() == Some(']') {
                self.i += 1;
            }
        }
        self.skip_space();
        if matches!(env, "array" | "subarray" | "alignedat") {
            self.read_group_text();
        }
        let mut rows: Vec<Vec<String>> = Vec::new();
        let mut row: Vec<String> = Vec::new();
        loop {
            self.skip_space();
            if matches!(self.peek(), Some('\n' | '\r')) {
                self.i += 1;
                continue;
            }
            if self.starts_command("end") {
                self.i += 1 + "end".len();
                self.read_group_text();
                if !row.is_empty() {
                    rows.push(std::mem::take(&mut row));
                }
                break;
            }
            if self.i >= self.s.len() {
                if !row.is_empty() {
                    rows.push(std::mem::take(&mut row));
                }
                break;
            }
            let cell = self.parse_matrix_cell();
            row.push(if cell.is_empty() {
                "<mrow/>".into()
            } else {
                cell
            });
            self.skip_space();
            if self.peek() == Some('&') {
                self.i += 1;
                continue;
            }
            if self.starts_lit("\\\\") {
                self.i += 2;
                self.skip_space();
                if self.peek() == Some('[') {
                    self.i += 1;
                    self.parse_expr_until(']');
                    if self.peek() == Some(']') {
                        self.i += 1;
                    }
                }
                rows.push(std::mem::take(&mut row));
                continue;
            }
            if !row.is_empty() {
                rows.push(std::mem::take(&mut row));
            }
            if self.starts_command("end") {
                continue;
            }
            break;
        }
        let table = format!(
            "<mtable>{}</mtable>",
            rows.iter()
                .map(|r| format!(
                    "<mtr>{}</mtr>",
                    r.iter()
                        .map(|c| format!("<mtd>{c}</mtd>"))
                        .collect::<String>()
                ))
                .collect::<String>()
        );
        let (open, close) = matrix_fences(env).unwrap_or(("", ""));
        if open.is_empty() && close.is_empty() {
            return table;
        }
        let close_html = if close.is_empty() {
            String::new()
        } else {
            format!("<mo>{}</mo>", escape_live_html(close))
        };
        format!(
            "<mrow><mo>{}</mo>{table}{close_html}</mrow>",
            escape_live_html(open)
        )
    }

    fn parse_matrix_cell(&mut self) -> String {
        let mut parts: Vec<String> = Vec::new();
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
            parts.push(self.parse_with_scripts());
        }
        match parts.len() {
            0 => String::new(),
            1 => parts.remove(0),
            _ => format!("<mrow>{}</mrow>", parts.join("")),
        }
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
        let mut parts: Vec<String> = Vec::new();
        while self.i < self.s.len() && self.peek() != Some(stop) {
            if self.peek() == Some('}') {
                break;
            }
            parts.push(self.parse_with_scripts());
        }
        match parts.len() {
            0 => String::new(),
            1 => parts.remove(0),
            _ => format!("<mrow>{}</mrow>", parts.join("")),
        }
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
