//! Retain source windows only for matching owners. Discarding other prose
//! is safe after every candidate spanning that window has closed. A brief
//! record of block openings preserves global and nested selector ranks.
use super::{Collector, Excerpts, Frame, HiddenInsets, ParseError, Query};
use crate::address::Openings;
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
                batch.openings = Openings::default();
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
}

impl Capture {
    pub(in crate::cli::find) fn excerpts<'a>(
        &'a mut self,
        query: Query<'a>,
    ) -> Result<Excerpts<'a>, ParseError> {
        // Branches requiring a header index use the whole-file reader.
        let mut out = Collector::new(&mut self.hits, query, HiddenInsets::default());
        for batch in &self.windows.batches {
            if let Some(text) = &batch.text {
                text.visit(|depth, line, kind| out.push(depth, line, kind))?;
            } else {
                out.outer = None;
                batch
                    .openings
                    .replay(&mut out.result.addresses, &out.result.hidden);
            }
        }
        Ok(out.finish())
    }
}
