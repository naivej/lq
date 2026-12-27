//! Retain source windows only for matching owners. Discarding other prose
//! is safe after every candidate spanning that window has closed. A brief
//! record of block openings preserves global and nested selector ranks.
use super::{
    Frame, HiddenInsets, ParseError, Query,
    excerpts::{Excerpts, Source},
};
use crate::address::{BlockId, Openings, SourceAddresses};
use crate::ast::Syntax;
use crate::parser::stream::{SavedWindow, Window};

#[derive(Default)]
pub(in crate::cli::find) struct Capture {
    pub(super) hits: Vec<u32>,
    pub(super) windows: Windows,
}

#[derive(Default)]
pub(super) struct Windows {
    batches: Vec<Batch>,
    pending: usize,
    since: usize,
}

struct Batch {
    first: usize,
    text: Option<SavedWindow>,
    openings: Openings,
    keep: bool,
}

impl Windows {
    pub(super) fn start(&mut self, window: &Window<'_>) -> &mut Openings {
        let text = window.save();
        self.batches.push(Batch {
            first: text.first_line(),
            text: Some(text),
            openings: Openings::default(),
            keep: false,
        });
        &mut self.batches.last_mut().unwrap().openings
    }

    pub(super) fn skip(&mut self, first: usize) -> &mut Openings {
        self.batches.push(Batch {
            first,
            text: None,
            openings: Openings::default(),
            keep: false,
        });
        self.pending = self.batches.len();
        &mut self.batches.last_mut().unwrap().openings
    }

    pub(super) fn discard_hits(&mut self) {
        for batch in &mut self.batches[self.since..] {
            batch.text = None;
        }
        self.pending = self.batches.len();
        self.since = self.pending;
    }

    fn containing(&self, line: u32) -> usize {
        self.batches
            .partition_point(|batch| batch.first <= line as usize)
            - 1
    }

    pub(super) fn close(&mut self, hits: &[u32], frames: &[Frame<'_>]) {
        // A hit is reported at the owner's closing boundary. Keep the
        // entire passage back to its opening, including nested insets.
        if let Some(&first) = hits.iter().min() {
            let start = self.containing(first);
            for batch in &mut self.batches[start..] {
                batch.keep = true;
            }
        }

        let end = frames
            .iter()
            .find(|frame| frame.search.is_some())
            .map_or(self.batches.len(), |frame| self.containing(frame.line));
        for batch in &mut self.batches[self.pending..end] {
            if !batch.keep {
                batch.text = None;
            }
        }
        self.pending = end;
    }

    pub(super) fn index<'a>(
        &'a self,
        addresses: &mut SourceAddresses<'a>,
        hidden: &HiddenInsets,
        mut hit: impl FnMut(u32, BlockId),
    ) {
        for batch in &self.batches {
            batch.openings.replay(addresses, hidden, &mut hit);
        }
    }

    pub(super) fn visit<'a>(
        &'a self,
        mut send: impl FnMut(Option<(usize, u32, Syntax<'a>)>),
    ) -> Result<(), ParseError> {
        for batch in &self.batches {
            if let Some(text) = &batch.text {
                text.visit(|d, l, k| send(Some((d, l, k))))?;
            } else {
                send(None);
            }
        }
        Ok(())
    }
}

impl Capture {
    pub(in crate::cli::find) fn excerpts<'a>(
        &'a mut self,
        query: Query<'a>,
    ) -> Result<Excerpts<'a>, ParseError> {
        // Branches requiring a header index use the whole-file reader.
        Source::Windows(&self.windows).index(&mut self.hits, query, HiddenInsets::default())
    }
}
