//! Resolve selectors before producing JSON. Replay only verified in-memory
//! source, keeping the current outermost matching paragraph and its insets.
use super::capture::Windows;
use super::{HiddenInsets, ParseError, Query};
use crate::address::{BlockId, SourceAddresses};
use crate::ast::{NodeId, Syntax};
use crate::parser::{TreeBuilder, visit_document};
use crate::prose::Prose;
use serde::{Serialize, Serializer, ser::SerializeSeq};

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

struct Row<'a> {
    depth: usize,
    line: u32,
    kind: Syntax<'a>,
    address: Option<BlockId>,
}

struct Writer<'a, 'doc, S> {
    input: &'a Excerpts<'doc>,
    paragraphs: S,
    rows: Vec<Row<'doc>>,
    tree: TreeBuilder,
    owners: Vec<(NodeId, BlockId)>,
}

impl<'doc, S: SerializeSeq> Writer<'_, 'doc, S> {
    fn flush(&mut self) -> Result<(), S::Error> {
        if self.rows.is_empty() {
            return Ok(());
        }
        let input = self.input;
        if let [owner, child] = self.rows.as_slice()
            && let Syntax::Block { tag: "layout", .. } = owner.kind
            && let Some(address) = owner.address
            && let Syntax::Text(text) = child.kind
            && !text.contains("\\SpecialChar")
        {
            input.query.plain(
                &mut self.paragraphs,
                input.addresses.selector(address),
                text,
                owner.line,
                child.line,
            )?;
            self.rows.clear();
            return Ok(());
        }

        for row in self.rows.drain(..) {
            let node = self.tree.push(row.depth, row.line, row.kind);
            if let Some(address) = row.address {
                self.owners.push((node, address));
            }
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
            rows: Vec::new(),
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
                    writer.rows.push(Row {
                        depth: depth - start,
                        line,
                        kind,
                        address,
                    });
                }
            })
            .map_err(|e| serde::ser::Error::custom(e.message))?;
        result?;
        writer.flush()?;
        writer.paragraphs.end()
    }
}
