//! The public JSON describes each owner independently. For the VS Code
//! pipe, a contiguous run of child owners needs its file and Include once.
//! Both representations use the same append-only log, including rollback
//! during list lookahead. No document-sized JSON value is built.

use super::{LivePreviewResponse, LiveToken, LiveTokenBundle, LiveTokenVia};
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
    selector: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    line: Option<u32>,
    #[serde(flatten)]
    origin: Option<Rc<Origin>>,
}

#[derive(Serialize)]
struct Row {
    id: String,
    bundle: Owner,
}

#[derive(Default)]
pub(crate) struct PreviewTokens {
    rows: Vec<Row>,
    columns: bool,
}

impl LivePreviewResponse<PreviewTokens> {
    pub(crate) fn use_columns(&mut self) {
        self.contract = COLUMN_FORMAT.into();
        self.tokens.columns = true;
    }
}

impl PreviewTokens {
    pub(super) fn push(
        &mut self,
        id: &str,
        selector: &str,
        line: Option<u32>,
        origin: Option<Rc<Origin>>,
    ) {
        self.rows.push(Row {
            id: id.into(),
            bundle: Owner {
                selector: selector.into(),
                line,
                origin,
            },
        });
    }

    pub(super) fn len(&self) -> usize {
        self.rows.len()
    }

    pub(super) fn truncate(&mut self, len: usize) {
        self.rows.truncate(len);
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
                    id,
                    bundle: LiveTokenBundle {
                        selector: bundle.selector,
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
struct Column<I>(I);

impl<I: Iterator<Item: Serialize> + Clone> Serialize for Column<I> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.clone())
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
        out.serialize_field("ids", &Column(rows.iter().map(|row| &row.id)))?;
        out.serialize_field(
            "selectors",
            &Column(rows.iter().map(|row| &row.bundle.selector)),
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
