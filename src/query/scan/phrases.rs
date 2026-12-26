//! A block interrupts a phrase, so only one set of cursors is live at a
//! time. Keep hits on the stack, never paragraph text. The two revisions
//! must remain separate until a block's own change marker has been applied.
use super::Frame;
use crate::text_utils::TextRegion;

#[derive(Default)]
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
    needle: Vec<u8>,
    prefix: Vec<usize>,
    filter: u64,
    bit: u64,
}

impl Phrase {
    pub fn new(needle: String, filter: u64, bit: u64) -> Self {
        // The selector parser has already rejected empty needles. A KMP
        // prefix table handles partial matches split by styles or changes.
        let needle = needle.into_bytes();
        let mut prefix = vec![0; needle.len()];
        let mut n = 0;
        for i in 1..needle.len() {
            while n > 0 && needle[n] != needle[i] {
                n = prefix[n - 1];
            }
            if needle[n] == needle[i] {
                n += 1;
            }
            prefix[i] = n;
        }
        Self {
            needle,
            prefix,
            filter,
            bit,
        }
    }

    fn search(&self, text: &str, matched: &mut usize, hits: &mut u64) {
        if *hits & self.bit != 0 {
            return;
        }
        let mut n = *matched;
        for byte in text.bytes() {
            while n > 0 && self.needle[n] != byte {
                n = self.prefix[n - 1];
            }
            if self.needle[n] == byte {
                n += 1;
                if n == self.needle.len() {
                    *hits |= self.bit;
                    return;
                }
            }
        }
        *matched = n;
    }

    pub fn append(&self, frame: &mut Frame<'_>, text: &str, cursor: &mut [usize; 2]) {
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
