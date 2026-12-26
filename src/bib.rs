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

pub(crate) fn clean_bib_text(raw: &str) -> String {
    let mut s = regex_space(raw.trim());
    // Ordinary text, identifiers and dates need only whitespace handling.
    if s.contains('\\') {
        s = replace_cmd(&s, "textsc");
        s = replace_cmd(&s, "emph");
        for (name, label) in [
            ("\\LaTeXe", "LaTeX2ε"),
            ("\\LaTeX", "LaTeX"),
            ("\\TeX", "TeX"),
            ("\\LyX", "LyX"),
        ] {
            if s.contains(name) {
                s = s
                    .replace(&format!("{name}{{}}"), label)
                    .replace(name, label);
            }
        }
    }
    if s.contains("--") {
        s = s.replace("---", "—").replace("--", "–");
    }
    if s.contains(['~', '{', '}']) {
        s = s.replace('~', " ").replace(['{', '}'], "");
        return s.trim().to_owned();
    }
    s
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

pub fn parse_bibtex(content: &str) -> Vec<Citation> {
    let mut citations = Vec::new();
    for_each_citation(content, |_| true, |entry| citations.push(entry));
    citations
}

/// The reference audit only needs keys and whether the file parsed in full.
/// Keep keys found in incomplete entries so valid citations still resolve.
pub(crate) fn scan_bib_keys(content: &str, mut emit: impl FnMut(&str)) -> bool {
    visit_entries(content, |_, key, body| {
        emit(key);
        visit_fields(body, |_, _| {})
    })
}

pub(crate) fn for_each_citation(
    content: &str,
    wanted: impl Fn(&str) -> bool,
    mut emit: impl FnMut(Citation),
) {
    for_each_record(content, |record| {
        if wanted(record.key)
            && let Some(entry) = record.citation(|_| true)
        {
            emit(entry);
        }
    });
}

/// Boundaries and keys are enough to decide which record wins. Defer
/// interpreting fields until a reader actually needs this entry.
#[derive(Clone, Copy)]
pub(crate) struct Record<'a> {
    pub key: &'a str,
    kind: &'a str,
    body: &'a str,
}

pub(crate) fn for_each_record<'a>(content: &'a str, mut emit: impl FnMut(Record<'a>)) {
    visit_entries(content, |kind, key, body| {
        emit(Record { key, kind, body });
        true
    });
}

#[derive(Default)]
struct Fields<'a> {
    title: Option<&'a str>,
    author: Option<&'a str>,
    year: Option<&'a str>,
    date: Option<&'a str>,
    journal: Option<&'a str>,
    journal_title: Option<&'a str>,
    volume: Option<&'a str>,
    number: Option<&'a str>,
    pages: Option<&'a str>,
    doi: Option<&'a str>,
    publisher: Option<&'a str>,
    booktitle: Option<&'a str>,
}

impl Record<'_> {
    /// Search the same cleaned key, author, title and year that the user
    /// sees. Leave all other fields borrowed until a match needs them.
    pub fn citation(self, include: impl FnOnce([&str; 4]) -> bool) -> Option<Citation> {
        let mut fields = Fields::default();
        visit_fields(self.body, |name, raw| {
            let slot = match name.to_ascii_lowercase().as_str() {
                "title" => &mut fields.title,
                "author" => &mut fields.author,
                "year" => &mut fields.year,
                "date" => &mut fields.date,
                "journal" => &mut fields.journal,
                "journaltitle" => &mut fields.journal_title,
                "volume" => &mut fields.volume,
                "number" => &mut fields.number,
                "pages" => &mut fields.pages,
                "doi" => &mut fields.doi,
                "publisher" => &mut fields.publisher,
                "booktitle" => &mut fields.booktitle,
                _ => return,
            };
            slot.get_or_insert(raw);
        });

        let title = fields.title.map(clean_bib_text);
        let author = fields.author.map(clean_bib_text);
        // LyX BibTeXInfo::getYear prefers a numeric year to a biblatex date.
        let year = [fields.year, fields.date]
            .into_iter()
            .flatten()
            .find_map(|value| first_year(&clean_bib_text(value)));
        if !include([
            self.key,
            author.as_deref().unwrap_or_default(),
            title.as_deref().unwrap_or_default(),
            year.as_deref().unwrap_or_default(),
        ]) {
            return None;
        }
        Some(Citation {
            key: self.key.to_owned(),
            type_: Some(self.kind.to_ascii_lowercase()),
            title,
            author,
            year,
            journal: fields.journal.or(fields.journal_title).map(clean_bib_text),
            volume: fields.volume.map(clean_bib_text),
            number: fields.number.map(clean_bib_text),
            pages: fields.pages.map(clean_bib_text),
            doi: fields.doi.map(clean_bib_text),
            publisher: fields.publisher.map(clean_bib_text),
            booktitle: fields.booktitle.map(clean_bib_text),
        })
    }
}

fn visit_entries<'a>(
    content: &'a str,
    mut entry_fields: impl FnMut(&'a str, &'a str, &'a str) -> bool,
) -> bool {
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
        let type_ = &rest[..type_len];
        let after_type = &rest[type_len..];
        rest = after_type.trim_start();
        let Some(open @ (b'{' | b'(')) = rest.bytes().next() else {
            // BibTeX also accepts an unbraced comment between entries.
            if type_.eq_ignore_ascii_case("comment") {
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
        if type_.eq_ignore_ascii_case("comment") {
            continue;
        }
        if type_.eq_ignore_ascii_case("string") {
            complete &= visit_fields(entry, |_, _| {});
            continue;
        }
        if type_.eq_ignore_ascii_case("preamble") {
            complete &= consume_bib_value(entry.trim()).is_some_and(|(_, rest)| rest.is_empty());
            continue;
        }
        let (key, body) = entry.split_once(',').unwrap_or((entry, ""));
        let key = key.trim();
        if key.is_empty() || key.contains(char::is_whitespace) {
            complete = false;
            continue;
        }
        complete &= entry_fields(type_, key, body);
    }
    complete
}

// Visit each top-level field once. Names inside quoted or braced values
// (especially abstracts, notes and URLs) are never fields of their own.
fn visit_fields<'a>(mut fields: &'a str, mut emit: impl FnMut(&str, &'a str)) -> bool {
    let mut complete = true;
    fields = fields.trim_start();
    while !fields.is_empty() {
        if let Some((name, raw, rest)) = consume_field(fields) {
            emit(name, raw);
            if rest.is_empty() {
                break;
            }
            if let Some(next) = rest.strip_prefix(',') {
                fields = next.trim_start();
                continue;
            }
        }

        // A damaged field reduces audit coverage. Keep reading later fields
        // for bib and Preview, skipping commas nested in the damaged value.
        complete = false;
        let Some(comma) = bib_entry_end(fields, b',') else {
            break;
        };
        fields = fields[comma + 1..].trim_start();
    }
    complete
}

fn consume_field(fields: &str) -> Option<(&str, &str, &str)> {
    let sep = fields.find(['=', ','])?;
    let name = fields[..sep].trim_end();
    if fields.as_bytes()[sep] != b'='
        || name.is_empty()
        || name.contains(char::is_whitespace)
        || name.contains(['#', '{', '}', '"'])
    {
        return None;
    }
    let (raw, rest) = consume_bib_value(fields[sep + 1..].trim_start())?;
    Some((name, raw, rest))
}

// Keep the first component for display as before, but consume the whole
// expression so concatenations cannot shift the following field.
fn consume_bib_value(mut value: &str) -> Option<(&str, &str)> {
    let mut first = None;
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
        let part = first.get_or_insert_with(|| match value.as_bytes()[0] {
            b'{' | b'"' => &value[1..end - 1],
            _ => &value[..end],
        });
        let rest = value[end..].trim_start();
        if let Some(next) = rest.strip_prefix('#') {
            value = next.trim_start();
        } else {
            return Some((*part, rest));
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
            b',' if open == b',' && groups == 0 && !quoted => return Some(index),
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
