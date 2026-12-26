//! The public JSON describes each owner independently. For the VS Code
//! pipe, a contiguous run of child owners needs its file and Include once.
//! Both representations serialize the same rows without a JSON value tree.

use super::{LivePreviewResponse, LiveToken, LiveTokenBundle, LiveTokenVia, PreviewChanges};
use crate::address::Selector;
use serde::{Serialize, Serializer, ser::SerializeStruct};
use std::rc::Rc;

pub(crate) const COLUMN_FORMAT: &str = "lyx-preview/columns-1";

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Origin {
    pub file: String,
    pub disk_hash: String,
    pub via: LiveTokenVia,
}

#[derive(Serialize)]
struct Owner {
    selector: Selector,
    #[serde(skip_serializing_if = "Option::is_none")]
    line: Option<u32>,
    #[serde(flatten)]
    origin: Option<Rc<Origin>>,
}

#[derive(Serialize)]
struct Row {
    id: OwnerId,
    bundle: Owner,
}

#[derive(Default)]
pub(crate) struct PreviewTokens {
    rows: Vec<Row>,
    columns: bool,
}

impl LivePreviewResponse<PreviewTokens, PreviewChanges> {
    pub(crate) fn use_columns(&mut self) {
        self.contract = COLUMN_FORMAT.into();
        self.tokens.columns = true;
        self.changes.columns = true;
    }
}

impl PreviewTokens {
    pub(super) fn push(
        &mut self,
        id: &str,
        selector: Selector,
        line: Option<u32>,
        origin: Option<Rc<Origin>>,
    ) {
        self.rows.push(Row {
            id: id.into(),
            bundle: Owner {
                selector,
                line,
                origin,
            },
        });
    }
}

// Only Rust library callers need owned LiveToken records.
impl From<PreviewTokens> for Vec<LiveToken> {
    fn from(tokens: PreviewTokens) -> Self {
        tokens
            .rows
            .into_iter()
            .map(|Row { id, bundle }| {
                let origin = bundle.origin.as_deref();
                LiveToken {
                    id: id.to_string(),
                    bundle: LiveTokenBundle {
                        selector: bundle.selector.to_string(),
                        line: bundle.line,
                        file: origin.map(|s| s.file.clone()),
                        disk_hash: origin.map(|s| s.disk_hash.clone()),
                        via: origin.map(|s| s.via.clone()),
                    },
                }
            })
            .collect()
    }
}

#[derive(Serialize)]
struct IncludeRange<'a> {
    start: usize,
    end: usize,
    #[serde(flatten)]
    origin: &'a Origin,
}

// Each column is projected directly from the same row slice. An Include
// interrupted by a nested Include resumes with another half-open range.
pub(super) struct Column<I>(pub(super) I);

impl<I: Iterator<Item: Serialize> + Clone> Serialize for Column<I> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.clone())
    }
}

// Preserve one column slot per DOM owner. Generated IDs come from two
// disjoint sequences. All other names, including headings, stay literal.
#[derive(Serialize)]
#[serde(untagged)]
enum Code<'a> {
    Literal(&'a Selector),
    Id(&'a OwnerId),
    Number(i64),
}

fn ordinal(text: &str) -> Option<u32> {
    let n = text.parse::<u32>().ok()?;
    (n > 0 && !text.starts_with(['0', '+'])).then_some(n)
}

// DOM IDs are already in the HTML. Retain just the ordinal for the
// generated sequences, including the change IDs also present in Changes.
enum OwnerId {
    Token(u32),
    Change(u32),
    Named(Box<str>),
}

impl From<&str> for OwnerId {
    fn from(id: &str) -> Self {
        if let Some(n) = id.strip_prefix("tok-").and_then(ordinal) {
            Self::Token(n)
        } else if let Some(n) = id.strip_prefix("change-").and_then(ordinal) {
            Self::Change(n)
        } else {
            Self::Named(id.into())
        }
    }
}

impl std::fmt::Display for OwnerId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Token(n) => write!(f, "tok-{n}"),
            Self::Change(n) => write!(f, "change-{n}"),
            Self::Named(id) => f.write_str(id),
        }
    }
}

impl Serialize for OwnerId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

fn id_code(id: &OwnerId, length: usize) -> Code<'_> {
    match id {
        OwnerId::Token(n) if *n as usize <= length => Code::Number(i64::from(*n)),
        OwnerId::Change(n) if *n as usize <= length => Code::Number(-i64::from(*n)),
        _ => Code::Id(id),
    }
}

impl Serialize for Selector {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

#[derive(Clone, Default)]
struct SelectorCodes<'a> {
    last_literal: Option<&'a Selector>,
}

impl<'a> SelectorCodes<'a> {
    // Zero refers to the last literal. Positive ranks replace the final
    // nth-match of that literal. Neither depends on earlier numeric slots.
    fn encode(&mut self, selector: &'a Selector) -> Code<'a> {
        if let Some(last) = self.last_literal
            && last.label == selector.label
        {
            if last.rank == selector.rank {
                return Code::Number(0);
            }
            if last.rank != 0 && selector.rank != 0 {
                return Code::Number(i64::from(selector.rank));
            }
        }
        self.last_literal = Some(selector);
        Code::Literal(selector)
    }
}

impl Serialize for PreviewTokens {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if !self.columns {
            return self.rows.serialize(serializer);
        }
        let rows = &self.rows;
        let has_lines = rows.iter().any(|row| row.bundle.line.is_some());
        let mut out = serializer.serialize_struct("TokenColumns", 3 + usize::from(has_lines))?;
        let count = rows.len();
        out.serialize_field(
            "ids",
            &Column(rows.iter().map(|row| id_code(&row.id, count))),
        )?;
        let mut codes = SelectorCodes::default();
        out.serialize_field(
            "selectors",
            &Column(
                rows.iter()
                    .map(move |row| codes.encode(&row.bundle.selector)),
            ),
        )?;
        if has_lines {
            out.serialize_field("lines", &Column(rows.iter().map(|row| row.bundle.line)))?;
        }
        let mut start = 0;
        let ranges = std::iter::from_fn(move || {
            while let Some(row) = rows.get(start) {
                let first = start;
                start += 1;
                if let Some(origin) = &row.bundle.origin {
                    while rows
                        .get(start)
                        .and_then(|r| r.bundle.origin.as_ref())
                        .is_some_and(|next| Rc::ptr_eq(origin, next))
                    {
                        start += 1;
                    }
                    return Some(IncludeRange {
                        start: first,
                        end: start,
                        origin,
                    });
                }
            }
            None
        });
        out.serialize_field("includes", &Column(ranges))?;
        out.end()
    }
}
