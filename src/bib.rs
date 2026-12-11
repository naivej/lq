//! BibTeX parse and authoryear-ish HTML (Deno `bib.ts`).

use serde::Serialize;
use std::borrow::Cow;

pub(crate) fn bibliography_filenames<'a>(
    value: &'a str,
    exists: impl Fn(&str) -> bool + 'a,
) -> impl Iterator<Item = Cow<'a, str>> {
    // LyX's bibfiles parameter is a comma-separated list, with spaces allowed in paths.
    value.split(',').map(str::trim).filter_map(move |name| {
        let extension = name.rsplit_once('.').map(|(_, extension)| extension);
        match extension {
            Some(ext) if ext.eq_ignore_ascii_case("bib") => Some(Cow::Borrowed(name)),
            _ if name.is_empty() => None,
            _ => {
                let filename = format!("{name}.bib");
                // A stray style file is ignored. A database named e.g. review.bst.bib
                // is still a valid companion when saved as the stem review.bst.
                if extension.is_some_and(|ext| ext.eq_ignore_ascii_case("bst"))
                    && !exists(&filename)
                {
                    None
                } else {
                    Some(Cow::Owned(filename))
                }
            }
        }
    })
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Citation {
    pub key: String,
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub type_: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub year: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub journal: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub volume: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub number: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pages: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub doi: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub publisher: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub booktitle: Option<String>,
}

fn extract_braced(body: &str, start: usize) -> Option<(String, usize)> {
    let end = braced_end(body.get(start..)?)? + start;
    Some((body[start + 1..end - 1].to_owned(), end))
}

fn braced_end(value: &str) -> Option<usize> {
    if !value.starts_with('{') {
        return None;
    }
    let mut depth = 0usize;
    let mut escaped = false;
    for (index, byte) in value.bytes().enumerate() {
        if escaped {
            escaped = false;
            continue;
        }
        match byte {
            b'\\' => escaped = true,
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(index + 1);
                }
            }
            _ => {}
        }
    }
    None
}

fn is_word_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn extract_field(body: &str, name: &str) -> Option<String> {
    let lower_body = body.to_ascii_lowercase();
    let lower_name = name.to_ascii_lowercase();
    let mut search = 0;
    while let Some(rel) = lower_body[search..].find(&lower_name) {
        let idx = search + rel;
        let before_ok = idx == 0
            || body[..idx]
                .chars()
                .next_back()
                .is_none_or(|c| !is_word_char(c));
        let after = idx + name.len();
        if before_ok && let Some(eq_at) = find_equals(body.get(after..)?) {
            let mut i = after + eq_at + 1;
            while i < body.len() {
                let ch = body[i..].chars().next()?;
                if !ch.is_whitespace() {
                    break;
                }
                i += ch.len_utf8();
            }
            if i >= body.len() {
                return None;
            }
            let ch = body[i..].chars().next()?;
            if ch == '{' {
                return extract_braced(body, i).map(|(v, _)| v);
            }
            if ch == '"' {
                let end = body[i + 1..].find('"')?;
                return Some(body[i + 1..i + 1 + end].to_string());
            }
            let token: String = body[i..]
                .chars()
                .take_while(|c| !c.is_whitespace() && *c != ',' && *c != '}')
                .collect();
            if token.is_empty() {
                return None;
            }
            return Some(token);
        }
        search = idx + 1;
    }
    None
}

fn find_equals(after_name: &str) -> Option<usize> {
    let trimmed_off = after_name.len() - after_name.trim_start().len();
    after_name
        .get(trimmed_off..)
        .filter(|s| s.starts_with('='))
        .map(|_| trimmed_off)
}

pub(crate) fn clean_bib_text(raw: &str) -> String {
    let mut s = regex_space(raw);
    s = replace_cmd(&s, "textsc");
    s = replace_cmd(&s, "emph");
    s = s.replace("\\LaTeXe{}", "LaTeX2ε");
    s = s.replace("\\LaTeXe", "LaTeX2ε");
    s = s.replace("\\LaTeX{}", "LaTeX");
    s = s.replace("\\LaTeX", "LaTeX");
    s = s.replace("\\TeX{}", "TeX");
    s = s.replace("\\TeX", "TeX");
    s = s.replace("\\LyX{}", "LyX");
    s = s.replace("\\LyX", "LyX");
    s = s.replace("---", "—");
    s = s.replace("--", "–");
    s = s.replace('~', " ");
    s = s.replace(['{', '}'], "");
    s.trim().to_string()
}

fn regex_space(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_space = false;
    for c in raw.chars() {
        if c.is_whitespace() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            prev_space = false;
            out.push(c);
        }
    }
    out
}

fn replace_cmd(s: &str, name: &str) -> String {
    // \name{...} non-nested, case-insensitive command name
    let needle = format!("\\{name}{{");
    let lower = s.to_ascii_lowercase();
    let needle_l = needle.to_ascii_lowercase();
    let mut out = String::new();
    let mut i = 0;
    while let Some(rel) = lower[i..].find(&needle_l) {
        let at = i + rel;
        out.push_str(&s[i..at]);
        let inner_start = at + needle.len();
        if let Some(end) = s[inner_start..].find('}') {
            out.push_str(&s[inner_start..inner_start + end]);
            i = inner_start + end + 1;
        } else {
            out.push_str(&s[at..]);
            return out;
        }
    }
    out.push_str(&s[i..]);
    out
}

struct Person {
    first: String,
    last: String,
}

pub(crate) fn author_surnames(author: Option<&str>) -> Vec<String> {
    let Some(author) = author else {
        return Vec::new();
    };
    split_and(author)
        .into_iter()
        .map(|p| parse_person(&p).last)
        .filter(|s| !s.is_empty())
        .collect()
}

fn parse_person(part: &str) -> Person {
    let t = part.trim();
    if let Some(comma) = t.find(',') {
        Person {
            last: t[..comma].trim().to_string(),
            first: t[comma + 1..].trim().to_string(),
        }
    } else {
        let bits: Vec<&str> = t.split_whitespace().collect();
        if bits.is_empty() {
            Person {
                first: String::new(),
                last: t.to_string(),
            }
        } else {
            Person {
                last: bits[bits.len() - 1].to_string(),
                first: bits[..bits.len() - 1].join(" "),
            }
        }
    }
}

pub(crate) fn format_bib_authors(author: Option<&str>) -> String {
    let Some(author) = author else {
        return "Unknown".to_string();
    };
    let people: Vec<Person> = split_and(author)
        .into_iter()
        .map(|p| parse_person(&p))
        .filter(|p| !p.last.is_empty())
        .collect();
    if people.is_empty() {
        return "Unknown".to_string();
    }
    let one = |p: &Person| {
        if p.first.is_empty() {
            p.last.clone()
        } else {
            format!("{}, {}", p.last, p.first)
        }
    };
    match people.len() {
        1 => one(&people[0]),
        2 => format!("{} and {}", one(&people[0]), one(&people[1])),
        _ => format!("{} et al.", one(&people[0])),
    }
}

fn split_and(author: &str) -> Vec<String> {
    // `to_ascii_lowercase` keeps byte length, so indices into `lower` are valid
    // on `author`. Walk with `find` — a byte cursor panics on names like François.
    let lower = author.to_ascii_lowercase();
    let mut parts = Vec::new();
    let mut start = 0;
    let mut from = 0;
    while let Some(rel) = lower[from..].find(" and ") {
        let i = from + rel;
        parts.push(author[start..i].to_string());
        from = i + 5;
        start = from;
    }
    parts.push(author[start..].to_string());
    parts
}

fn escape_bib_html(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

pub fn format_bibliography_entry(c: &Citation) -> String {
    let mut bits: Vec<String> = vec![escape_bib_html(&format_bib_authors(c.author.as_deref()))];
    if let Some(year) = &c.year {
        bits.push(format!(" ({})", escape_bib_html(year)));
    }
    if let Some(title) = &c.title {
        bits.push(format!(". “{}”", escape_bib_html(&clean_bib_text(title))));
    }
    if let Some(journal) = &c.journal {
        bits.push(format!(
            ". In: <i>{}</i>",
            escape_bib_html(&clean_bib_text(journal))
        ));
    } else if let Some(booktitle) = &c.booktitle {
        bits.push(format!(
            ". In: <i>{}</i>",
            escape_bib_html(&clean_bib_text(booktitle))
        ));
    } else if let Some(publisher) = &c.publisher {
        bits.push(format!(". {}", escape_bib_html(&clean_bib_text(publisher))));
    }
    if let Some(volume) = &c.volume {
        bits.push(format!(" {}", escape_bib_html(volume)));
        if let Some(number) = &c.number {
            bits.push(format!(".{}", escape_bib_html(number)));
        }
    }
    if let Some(pages) = &c.pages {
        let collapsed: String = collapse_dashes(pages);
        bits.push(format!(", pp. {}", escape_bib_html(&collapsed)));
    }
    if let Some(doi) = &c.doi {
        bits.push(format!(". doi: {}", escape_bib_html(doi)));
    }
    bits.push(".".to_string());
    bits.join("")
}

fn collapse_dashes(pages: &str) -> String {
    // /-+/g → en-dash
    let mut out = String::new();
    let mut in_dash = false;
    for c in pages.chars() {
        if c == '-' {
            if !in_dash {
                out.push('–');
                in_dash = true;
            }
        } else {
            in_dash = false;
            out.push(c);
        }
    }
    out
}

fn field(body: &str, name: &str) -> Option<String> {
    extract_field(body, name).map(|raw| clean_bib_text(&raw))
}

pub fn parse_bibtex(content: &str) -> Vec<Citation> {
    parse_bibtex_with_coverage(content).0
}

pub(crate) fn parse_bibtex_with_coverage(content: &str) -> (Vec<Citation>, bool) {
    let mut citations = Vec::new();
    let mut complete = true;
    let mut rest = content;
    while let Some(at) = rest.find(['@', '%']) {
        if rest.as_bytes()[at] == b'%' {
            rest = rest[at..].split_once('\n').map_or("", |(_, next)| next);
            continue;
        }
        rest = &rest[at + 1..];
        let type_len = rest
            .find(|c: char| !c.is_ascii_alphabetic())
            .unwrap_or(rest.len());
        if type_len == 0 {
            complete = false;
            continue;
        }
        let type_ = rest[..type_len].to_ascii_lowercase();
        let after_type = &rest[type_len..];
        rest = after_type.trim_start();
        let Some(open @ (b'{' | b'(')) = rest.bytes().next() else {
            // BibTeX also accepts an unbraced comment between entries.
            if type_ == "comment" {
                rest = after_type.split_once('\n').map_or("", |(_, next)| next);
            } else {
                complete = false;
            }
            continue;
        };
        rest = &rest[1..];
        let Some(end) = bib_entry_end(rest, open) else {
            complete = false;
            break;
        };
        let entry = &rest[..end];
        rest = &rest[end + 1..];
        match type_.as_str() {
            "comment" => continue,
            "string" => {
                complete &= valid_bib_fields(entry);
                continue;
            }
            "preamble" => {
                complete &= consume_bib_value(entry.trim()).is_some_and(|rest| rest.is_empty());
                continue;
            }
            _ => {}
        }
        let (key, body) = entry.split_once(',').unwrap_or((entry, ""));
        let key = key.trim();
        if key.is_empty() || key.contains(char::is_whitespace) {
            complete = false;
            continue;
        }
        complete &= valid_bib_fields(body);

        // LyX `BibTeXInfo::getYear`: `year`, then biblatex `date` (YYYY-MM-DD…).
        let year = field(body, "year")
            .and_then(|y| first_year(&y))
            .or_else(|| field(body, "date").and_then(|d| first_year(&d)));

        let mut cit = Citation {
            key: key.to_owned(),
            type_: Some(type_),
            ..Citation::default()
        };
        cit.title = field(body, "title");
        cit.author = field(body, "author");
        cit.year = year;
        cit.journal = field(body, "journal").or_else(|| field(body, "journaltitle"));
        cit.volume = field(body, "volume");
        cit.number = field(body, "number");
        cit.pages = field(body, "pages");
        cit.doi = field(body, "doi");
        cit.publisher = field(body, "publisher");
        cit.booktitle = field(body, "booktitle");
        citations.push(cit);
    }
    (citations, complete)
}

fn valid_bib_fields(mut fields: &str) -> bool {
    fields = fields.trim_start();
    while !fields.is_empty() {
        let Some((name, value)) = fields.split_once('=') else {
            return false;
        };
        let name = name.trim();
        if name.is_empty()
            || name.contains(char::is_whitespace)
            || name.contains([',', '#', '{', '}', '"'])
        {
            return false;
        }
        let Some(rest) = consume_bib_value(value.trim_start()) else {
            return false;
        };
        if rest.is_empty() {
            return true;
        }
        let Some(rest) = rest.strip_prefix(',') else {
            return false;
        };
        fields = rest.trim_start();
    }
    true
}

fn consume_bib_value(mut value: &str) -> Option<&str> {
    loop {
        let end = match value.as_bytes().first()? {
            b'{' => braced_end(value)?,
            b'"' => bib_entry_end(&value[1..], b'"')? + 2,
            _ => value
                .find(|ch: char| {
                    ch.is_whitespace() || matches!(ch, ',' | '#' | '=' | '{' | '}' | '"')
                })
                .unwrap_or(value.len()),
        };
        if end == 0 {
            return None;
        }
        let rest = value[end..].trim_start();
        if let Some(next) = rest.strip_prefix('#') {
            value = next.trim_start();
        } else {
            return Some(rest);
        }
    }
}

fn bib_entry_end(entry: &str, open: u8) -> Option<usize> {
    let mut groups = 0usize;
    let mut quoted = false;
    let mut escaped = false;
    for (index, byte) in entry.bytes().enumerate() {
        if escaped {
            escaped = false;
            continue;
        }
        match byte {
            b'\\' => escaped = true,
            b'"' if groups == 0 && open == b'"' => return Some(index),
            b'"' if groups == 0 => quoted = !quoted,
            b'{' => groups += 1,
            b'}' if groups > 0 => groups -= 1,
            b'}' if open == b'{' && !quoted => return Some(index),
            b')' if open == b'(' && groups == 0 && !quoted => return Some(index),
            _ => {}
        }
    }
    None
}

fn first_year(y: &str) -> Option<String> {
    let bytes = y.as_bytes();
    bytes
        .windows(4)
        .find(|w| w.iter().all(u8::is_ascii_digit))
        .map(|w| {
            std::str::from_utf8(w)
                .expect("invariant: ascii digit window is utf-8")
                .to_string()
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn year_falls_back_to_biblatex_date() {
        let cits = parse_bibtex(
            "@article{coibion2020a,\n  author = {Coibion, Olivier and Gorodnichenko, Yuriy},\n  date = {2020},\n}\n",
        );
        assert_eq!(cits[0].key, "coibion2020a");
        assert_eq!(cits[0].year.as_deref(), Some("2020"));
    }

    #[test]
    fn format_bib_authors_accepts_multibyte_names() {
        assert_eq!(
            format_bib_authors(Some("François Moreau")),
            "Moreau, François"
        );
        assert_eq!(
            format_bib_authors(Some("François Moreau and Smith, Jane")),
            "Moreau, François and Smith, Jane"
        );
    }
}
