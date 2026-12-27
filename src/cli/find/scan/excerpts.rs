//! Resolve selectors before producing JSON. Replay only verified in-memory
//! source, keeping the current outermost matching paragraph and its insets.
use super::capture::Windows;
use super::{HiddenInsets, ParseError, Query};
use crate::address::{BlockId, SourceAddresses};
use crate::annotated::Sequence;
use crate::ast::{NodeId, Syntax};
use crate::cli::find::Paragraph;
use crate::parser::{TreeBuilder, visit_document};
use crate::prose::{Prose, search_text};
use crate::text_utils::ChangeContext;
use serde::{Serialize, Serializer, ser::SerializeSeq};
use std::borrow::Cow;

pub(in crate::cli::find) struct Excerpts<'a> {
    source: Source<'a>,
    query: Query<'a>,
    hidden: HiddenInsets,
    addresses: SourceAddresses<'a>,
    hits: Vec<(u32, BlockId)>,
}

pub(super) enum Source<'a> {
    File(&'a str),
    Windows(&'a Windows),
}

impl<'a> Source<'a> {
    pub(super) fn index(
        self,
        hits: &mut [u32],
        query: Query<'a>,
        hidden: HiddenInsets,
    ) -> Result<Excerpts<'a>, ParseError> {
        let mut addresses = SourceAddresses::default();
        let mut selected = Vec::with_capacity(hits.len());
        hits.sort_unstable();
        let mut waiting = hits.iter().copied().peekable();
        let mut record = |line, block| {
            if waiting.next_if_eq(&line).is_some() {
                selected.push((line, block));
            }
        };
        match self {
            Self::File(source) => visit_document(source, |depth, line, kind| {
                if let Some(block) = addresses.record(depth, line, kind, &hidden) {
                    record(line, block);
                }
            })?,
            Self::Windows(windows) => windows.index(&mut addresses, &hidden, record),
        }
        addresses.finish();
        Ok(Excerpts {
            source: self,
            query,
            hidden,
            addresses,
            hits: selected,
        })
    }

    /// A discarded window contains no part of a selected paragraph.
    /// Flush an earlier excerpt before crossing such a gap.
    fn visit(
        &self,
        mut send: impl FnMut(Option<(usize, u32, Syntax<'a>)>),
    ) -> Result<(), ParseError> {
        match self {
            Self::File(source) => visit_document(source, |d, l, k| send(Some((d, l, k)))),
            Self::Windows(windows) => windows.visit(send),
        }
    }
}

pub(in crate::cli::find) fn excerpts<'a>(
    source: &'a str,
    hits: &mut [u32],
    query: Query<'a>,
    hidden: HiddenInsets,
) -> Result<Excerpts<'a>, ParseError> {
    Source::File(source).index(hits, query, hidden)
}

/// A layout with no nested owners has one searchable run. Borrow an
/// unsplit stretch of prose, and join wrapped or marked text only when
/// it contributes more than one piece to the accepted revision.
struct Flat<'a> {
    line: u32,
    address: BlockId,
    changes: ChangeContext,
    text: Cow<'a, str>,
    // Exclusive character end and physical line, only with sourceLines.
    sources: Vec<(usize, u32)>,
}

impl<'a> Flat<'a> {
    fn push(&mut self, line: u32, kind: Syntax<'a>, source_lines: bool) {
        let start = self.text.len();
        search_text(kind, !self.changes.deleted(), |part| {
            if self.text.is_empty() {
                self.text = Cow::Borrowed(part);
            } else if !part.is_empty() {
                self.text.to_mut().push_str(part);
            }
        });
        if source_lines && self.text.len() > start {
            let chars = self.sources.last().map_or(0, |&(end, _)| end);
            self.sources
                .push((chars + self.text[start..].chars().count(), line));
        }
        if let Syntax::Property { key, .. } = kind {
            self.changes.advance(key);
        }
    }

    fn line_at(&self, start: usize) -> Option<u32> {
        let slice = self.sources.partition_point(|&(end, _)| end <= start);
        self.sources.get(slice).map(|&(_, line)| line)
    }
}

struct Writer<'a, 'doc, S> {
    input: &'a Excerpts<'doc>,
    paragraphs: S,
    flat: Option<Flat<'doc>>,
    tree: TreeBuilder,
    owners: Vec<(NodeId, BlockId)>,
}

impl<'doc, S: SerializeSeq> Writer<'_, 'doc, S> {
    fn push(&mut self, depth: usize, line: u32, kind: Syntax<'doc>, address: Option<BlockId>) {
        if depth == 0
            && let Some(address) = address
            && self.input.addresses.is_leaf_layout(address)
        {
            self.flat = Some(Flat {
                line,
                address,
                changes: ChangeContext::CURRENT,
                text: Cow::default(),
                sources: Vec::new(),
            });
        } else if let Some(flat) = &mut self.flat {
            if depth == 1 {
                flat.push(line, kind, self.input.query.source_lines);
            }
        } else {
            let node = self.tree.push(depth, line, kind);
            if let Some(address) = address {
                self.owners.push((node, address));
            }
        }
    }

    fn flush(&mut self) -> Result<(), S::Error> {
        let input = self.input;
        if let Some(flat) = self.flat.take() {
            return self.paragraphs.serialize_element(&Paragraph {
                at: input.addresses.selector(flat.address),
                text: &flat.text,
                matches: Sequence(|| input.query.hits(&flat.text, 0, |start| flat.line_at(start))),
                line: input.query.source_lines.then_some(flat.line),
            });
        }

        let prose = Prose::scanned(&self.tree.doc, &input.hidden);
        for (node, address) in self.owners.drain(..) {
            input
                .query
                .paragraph(&mut self.paragraphs, &self.tree.doc, &prose, node, || {
                    input.addresses.selector(address)
                })?;
        }
        self.tree.clear();
        Ok(())
    }
}

impl Serialize for Excerpts<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut writer = Writer {
            input: self,
            paragraphs: serializer.serialize_seq(None)?,
            flat: None,
            tree: TreeBuilder::new(),
            owners: Vec::new(),
        };
        let mut remaining = self.hits.as_slice();
        let mut outer = None;
        let mut result = Ok(());
        self.source
            .visit(|event| {
                if result.is_err() {
                    return;
                }
                if outer.is_some_and(|start| event.is_none_or(|(depth, _, _)| depth <= start)) {
                    result = writer.flush();
                    outer = None;
                }
                let Some((depth, line, kind)) = event else {
                    return;
                };
                let mut address = None;
                if let Some(&(at, owner)) = remaining.first()
                    && at == line
                {
                    remaining = &remaining[1..];
                    outer.get_or_insert(depth);
                    address = Some(owner);
                }
                if let Some(start) = outer {
                    writer.push(depth - start, line, kind, address);
                }
            })
            .map_err(|e| serde::ser::Error::custom(e.message))?;
        result?;
        writer.flush()?;
        writer.paragraphs.end()
    }
}
