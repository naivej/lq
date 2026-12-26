//! Help page renderers (Deno `help_render.ts`).

use crate::help::{HelpPage, grouped_pages, reach_of};
use std::io::IsTerminal;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RichMode {
    Auto,
    Always,
    Never,
}

const ANSI_RESET: &str = "\x1b[0m";
const ANSI_HEADING: &str = "\x1b[1;37m";
const ANSI_CODE: &str = "\x1b[36m";

const SPLASH: &str = concat!(
    "\n",
    "  \x1b[38;2;194;65;12m❯\x1b[0m\x1b[38;2;255;255;0m❯\x1b[0m \x1b[38;2;247;244;236mlq\x1b[0m\x1b[38;2;31;111;235m ▉\x1b[0m\n",
    "\n",
);

pub fn render_page(page: &HelpPage, rich: RichMode) -> String {
    render_page_tty(page, rich, std::io::stdout().is_terminal())
}

pub fn render_page_tty(page: &HelpPage, rich: RichMode, stdout_is_terminal: bool) -> String {
    let styled = match rich {
        RichMode::Always => true,
        RichMode::Never => false,
        RichMode::Auto => stdout_is_terminal,
    };
    HelpWriter::new(styled).page(page)
}

pub fn render_page_text(page: &HelpPage) -> String {
    HelpWriter::new(false).page(page)
}

pub fn render_page_rich(page: &HelpPage) -> String {
    HelpWriter::new(true).page(page)
}

struct HelpWriter {
    out: String,
    styled: bool,
}

impl HelpWriter {
    fn new(styled: bool) -> Self {
        Self {
            out: String::new(),
            styled,
        }
    }

    fn page(mut self, page: &HelpPage) -> String {
        let home = page.id == "home";
        if !home {
            self.heading(page.title, '=');
        } else if self.styled {
            self.out.push_str(SPLASH);
            self.out.push('\n');
        }
        for (i, section) in page.sections.iter().enumerate() {
            if !home || i > 0 {
                self.out.push('\n');
            }
            if !section.heading.is_empty() {
                self.heading(section.heading, '-');
            }
            self.body(section.body);
            self.out.push('\n');
        }
        if home {
            self.home_map();
        }
        if !page.further_reading.is_empty() {
            self.out.push('\n');
            self.heading("Further reading", '-');
            for link in page.further_reading {
                self.out.push_str("  ");
                self.command(reach_of(link.page));
                self.out.push_str(" - ");
                self.out.push_str(link.hint);
                self.out.push('\n');
            }
        }
        self.out
    }

    fn span(&mut self, style: &str, text: &str) {
        if self.styled {
            self.out.push_str(style);
        }
        self.out.push_str(text);
        if self.styled {
            self.out.push_str(ANSI_RESET);
        }
    }

    fn heading(&mut self, text: &str, underline: char) {
        self.span(ANSI_HEADING, text);
        self.out.push('\n');
        self.out.extend(std::iter::repeat_n(underline, text.len()));
        self.out.push('\n');
    }

    fn body(&mut self, source: &str) {
        let mut fenced = false;
        let mut first = true;
        for line in source.split('\n') {
            if line.trim_start().starts_with("```") {
                fenced = !fenced;
                continue;
            }
            if !first {
                self.out.push('\n');
            }
            first = false;
            if fenced {
                self.span(ANSI_CODE, line);
                continue;
            }
            for (i, part) in line.split('`').enumerate() {
                if i % 2 == 1 {
                    self.span(ANSI_CODE, part);
                } else {
                    self.out.push_str(part);
                }
            }
        }
    }

    fn command(&mut self, reach: &str) {
        if self.styled {
            self.out.push_str(ANSI_CODE);
        }
        self.out.push_str("lq help ");
        self.out.push_str(reach);
        if self.styled {
            self.out.push_str(ANSI_RESET);
        }
    }

    fn home_map(&mut self) {
        self.out.push('\n');
        self.heading("Pages", '-');
        let groups = grouped_pages();
        let width = groups
            .iter()
            .flat_map(|g| g.pages.iter().map(|p| reach_of(p.id).len()))
            .max()
            .unwrap_or(0);
        for group in groups {
            self.out.push_str(group.group.as_str());
            self.out.push_str("/\n");
            for page in group.pages {
                let reach = reach_of(page.id);
                self.out.push_str("  ");
                self.out.push_str(reach);
                self.out
                    .extend(std::iter::repeat_n(' ', width - reach.len() + 4));
                self.command(reach);
                self.out.push('\n');
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #[test]
        fn fenced_examples_preserve_literal_backticks_and_balance_each_ansi_span(
            examples in prop::collection::vec(("[a-zA-Z字β 🙂]{1,12}", "[a-zA-Z字β 🙂`#]{1,24}"), 1..8),
            indent in " {0,4}",
        ) {
            let mut body = String::new();
            let mut plain = String::new();
            let mut rich = String::new();
            for (subject, code) in examples {
                let example = format!("  lq {subject} `{code}");
                body.push_str(&format!("Read `{subject}`.\n{indent}```powershell\n{example}\n{indent}```\n"));
                plain.push_str(&format!("Read {subject}.\n{example}\n"));
                rich.push_str(&format!("Read {ANSI_CODE}{subject}{ANSI_RESET}.\n{ANSI_CODE}{example}{ANSI_RESET}\n"));
            }
            for (styled, expected) in [(false, plain), (true, rich)] {
                let mut writer = HelpWriter::new(styled);
                writer.body(&body);
                prop_assert_eq!(writer.out, expected);
            }
        }
    }
}
