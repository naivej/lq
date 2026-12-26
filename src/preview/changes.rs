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
    pub(super) rows: Vec<Mark>,
    pub(super) columns: bool,
}

pub(super) struct Mark {
    author: u32,
    ts: Box<str>,
    pub type_: LiveChangeType,
    pub snippet: String,
    pub paragraph_break: bool,
}

impl PreviewChanges {
    // Author numbers are local to the file. A child can use the same
    // number for another author, who must get a new color and name.
    pub(super) fn begin(
        &mut self,
        id: i32,
        name: &str,
        type_: LiveChangeType,
        ts: &str,
    ) -> (usize, u32) {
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
            ts: if ts.is_empty() { "0" } else { ts }.into(),
            type_,
            snippet: String::new(),
            paragraph_break: false,
        });
        (index, author)
    }

    fn entries(&self) -> impl Iterator<Item = LiveChangeEntry> + '_ {
        self.rows.iter().enumerate().map(|(index, mark)| {
            let ordinal = index as u32 + 1;
            LiveChangeEntry {
                ordinal,
                type_: mark.type_.clone(),
                author: self.authors[mark.author as usize].to_string(),
                ts: mark.ts.to_string(),
                anchor_id: format!("change-{ordinal}"),
                snippet: mark.snippet.clone(),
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
        let mut out = serializer.serialize_struct("ChangeColumns", 5)?;
        let rows = &self.rows;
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
        out.serialize_field("ts", &Column(rows.iter().map(|mark| &mark.ts)))?;
        out.serialize_field("snippets", &Column(rows.iter().map(|mark| &mark.snippet)))?;
        let breaks = rows
            .iter()
            .enumerate()
            .filter_map(|(index, mark)| mark.paragraph_break.then_some(index + 1));
        out.serialize_field("breaks", &Column(breaks))?;
        out.end()
    }
}
