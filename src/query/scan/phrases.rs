//! A block interrupts a phrase, so only one set of cursors is live at a
//! time. Keep hits on the stack, never paragraph text. The two revisions
//! must remain separate until a block's own change marker has been applied.
use super::Frame;
use crate::text_utils::{TextRegion, literal::Literal};

#[derive(Default, Clone, Copy)]
pub(super) struct Hits {
    accepted: u64,
    original: u64,
}

impl Hits {
    pub fn finish(&mut self, inherited: TextRegion) -> u64 {
        match inherited {
            TextRegion::Inserted => self.original = 0,
            TextRegion::Deleted => self.accepted = 0,
            TextRegion::Current => {}
        }
        self.accepted | self.original
    }

    pub fn include(&mut self, nested: Self) {
        self.accepted |= nested.accepted;
        self.original |= nested.original;
    }
}

pub(super) struct Phrase {
    needle: Literal<'static>,
    filter: u64,
    bit: u64,
}

impl Phrase {
    pub fn new(needle: String, filter: u64, bit: u64) -> Self {
        Self {
            needle: Literal::new(&needle).into_owned(),
            filter,
            bit,
        }
    }

    fn search(&self, text: &str, matched: &mut usize, hits: &mut u64) {
        if *hits & self.bit == 0 && self.needle.advance(text.as_bytes(), matched).is_some() {
            *hits |= self.bit;
        }
    }

    pub fn append(&self, frame: &mut Frame, text: &str, cursor: &mut [usize; 2]) {
        if !frame.visibility.permits(self.filter) {
            return;
        }
        if frame.cursor.region != TextRegion::Deleted {
            self.search(text, &mut cursor[0], &mut frame.hits.accepted);
        }
        if frame.cursor.region != TextRegion::Inserted {
            self.search(text, &mut cursor[1], &mut frame.hits.original);
        }
    }
}
