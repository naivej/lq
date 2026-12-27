//! Keep the author palette and change order once. A row's position defines
//! both its public ordinal and its HTML anchor, even across nested insets.

use super::tokens::Column;
use super::{LiveChangeEntry, LiveChangeType};
use serde::{Serialize, Serializer, ser::SerializeStruct};
use std::collections::HashMap;
use std::rc::Rc;

#[derive(Default)]
pub(crate) struct PreviewChanges {
    slots: HashMap<i32, HashMap<Rc<str>, u32>>,
    authors: Vec<Rc<str>>,
    rows: Vec<Mark>,
    // Store each timestamp beside its completed snippet. Marks open in
    // document order but close inside out when they contain other marks.
    text: String,
    scratch: String,
    enclosing: Option<LiveChangeType>,
    pub(crate) columns: bool,
}

struct Mark {
    author: u32,
    type_: LiveChangeType,
    stamp: std::ops::Range<usize>,
    end: usize,
    paragraph_break: bool,
}

impl Mark {
    fn ts<'a>(&self, text: &'a str) -> &'a str {
        &text[self.stamp.clone()]
    }

    fn snippet<'a>(&self, text: &'a str) -> &'a str {
        &text[self.stamp.end..self.end]
    }
}

pub(super) struct Run<'a> {
    index: usize,
    parent: Option<LiveChangeType>,
    pub author_id: i32,
    pub type_: LiveChangeType,
    pub slot: u32,
    stamp: &'a str,
    snippet: Snippet,
}

impl Run<'_> {
    pub fn ordinal(&self) -> u32 {
        self.index as u32 + 1
    }

    pub fn push(&mut self, text: &str) {
        self.snippet.push(text, 80);
    }
}

pub(super) fn snippet(text: &str, limit: usize) -> String {
    let mut result = Snippet::default();
    result.push(text, limit);
    result.text
}

/// Keep a bounded prefix after collapsing whitespace, even when
/// a single change spans thousands of runs or contains an entire paste.
#[derive(Default)]
struct Snippet {
    text: String,
    len: usize,
    space: bool,
}

impl Snippet {
    fn push(&mut self, text: &str, limit: usize) {
        for ch in text.chars() {
            if self.len == limit {
                break;
            }
            if ch.is_whitespace() {
                self.space = self.len != 0;
                continue;
            }
            if self.space {
                self.text.push(' ');
                self.len += 1;
                self.space = false;
                if self.len == limit {
                    break;
                }
            }
            self.text.push(ch);
            self.len += 1;
        }
    }
}

impl PreviewChanges {
    /// The nearest open <ins> or <del> owns a disclosure's label and
    /// expanded box. The webview can paint both without walking the page.
    pub(super) fn disclosure_mark(&self) -> &'static str {
        match self.enclosing {
            Some(LiveChangeType::Inserted) => r#" data-change-kind="ins""#,
            Some(LiveChangeType::Deleted) => r#" data-change-kind="del""#,
            None => "",
        }
    }

    // Author numbers are local to the file. A child can use the same
    // number for another author, who must get a new color and name.
    pub(super) fn begin<'a>(
        &mut self,
        id: i32,
        name: &str,
        type_: LiveChangeType,
        ts: &'a str,
    ) -> Run<'a> {
        let names = self.slots.entry(id).or_default();
        let author = match names.get(name) {
            Some(&slot) => slot,
            None => {
                let slot = self.authors.len() as u32;
                let name: Rc<str> = name.into();
                self.authors.push(name.clone());
                names.insert(name, slot);
                slot
            }
        };
        let index = self.rows.len();
        self.rows.push(Mark {
            author,
            type_: type_.clone(),
            stamp: 0..0,
            end: 0,
            paragraph_break: false,
        });
        Run {
            index,
            parent: self.enclosing.replace(type_.clone()),
            type_,
            author_id: id,
            slot: author % super::mapping::AUTHOR_COLOR_COUNT,
            stamp: ts,
            snippet: Snippet {
                text: std::mem::take(&mut self.scratch),
                ..Snippet::default()
            },
        }
    }

    pub(super) fn complete(&mut self, mut run: Run<'_>, paragraph_break: bool) {
        self.enclosing = run.parent;
        let mark = &mut self.rows[run.index];
        let start = self.text.len();
        self.text.push_str(run.stamp);
        mark.stamp = start..self.text.len();
        self.text.push_str(&run.snippet.text);
        mark.end = self.text.len();
        mark.paragraph_break = paragraph_break;
        run.snippet.text.clear();
        self.scratch = run.snippet.text;
    }

    fn entries(&self) -> impl Iterator<Item = LiveChangeEntry> + '_ {
        self.rows.iter().enumerate().map(|(index, mark)| {
            let ordinal = index as u32 + 1;
            LiveChangeEntry {
                ordinal,
                type_: mark.type_.clone(),
                author: self.authors[mark.author as usize].to_string(),
                ts: mark.ts(&self.text).to_owned(),
                anchor_id: format!("change-{ordinal}"),
                snippet: mark.snippet(&self.text).to_owned(),
                paragraph_break: mark.paragraph_break,
            }
        })
    }
}

impl From<PreviewChanges> for Vec<LiveChangeEntry> {
    fn from(changes: PreviewChanges) -> Self {
        changes.entries().collect()
    }
}

impl Serialize for PreviewChanges {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if !self.columns {
            return serializer.collect_seq(self.entries());
        }
        let mut out = serializer.serialize_struct("ChangeColumns", 6)?;
        let rows = &self.rows;
        out.serialize_field("markedDisclosures", &true)?;
        out.serialize_field("authors", &self.authors)?;
        out.serialize_field(
            "by",
            &Column(rows.iter().map(|mark| {
                let number = i64::from(mark.author) + 1;
                match mark.type_ {
                    LiveChangeType::Inserted => number,
                    LiveChangeType::Deleted => -number,
                }
            })),
        )?;
        out.serialize_field("ts", &Column(rows.iter().map(|mark| mark.ts(&self.text))))?;
        out.serialize_field(
            "snippets",
            &Column(rows.iter().map(|mark| mark.snippet(&self.text))),
        )?;
        let breaks = rows
            .iter()
            .enumerate()
            .filter_map(|(index, mark)| mark.paragraph_break.then_some(index + 1));
        out.serialize_field("breaks", &Column(breaks))?;
        out.end()
    }
}
