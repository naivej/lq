//! Literal matching across consecutive pieces of a LyX paragraph.
//! One prefix table can be shared by independent revision cursors.
use memchr::memmem::Finder;
use std::ops::Range;

pub(crate) struct Literal<'a> {
    finder: Finder<'a>,
    prefix: Vec<usize>,
}

impl<'a> Literal<'a> {
    pub(crate) fn new(text: &'a str) -> Self {
        let bytes = text.as_bytes();
        let mut prefix = vec![0; bytes.len()];
        let mut n = 0;
        for i in 1..bytes.len() {
            while n > 0 && bytes[n] != bytes[i] {
                n = prefix[n - 1];
            }
            if bytes[n] == bytes[i] {
                n += 1;
            }
            prefix[i] = n;
        }
        Self {
            finder: Finder::new(bytes),
            prefix,
        }
    }

    pub(crate) fn into_owned(self) -> Literal<'static> {
        Literal {
            finder: self.finder.into_owned(),
            prefix: self.prefix,
        }
    }

    pub(crate) fn find(&self, text: &str, from: usize) -> Option<Range<usize>> {
        let start = from + self.finder.find(&text.as_bytes()[from..])?;
        Some(start..start + self.finder.needle().len())
    }

    /// Return the end offset in this piece, retaining the longest matching
    /// suffix. A caller accepting a non-overlapping hit resets the cursor.
    pub(crate) fn advance(&self, bytes: &[u8], matched: &mut usize) -> Option<usize> {
        let size = self.finder.needle().len();
        if bytes.len() < 2 * size {
            return self.partial(bytes, matched);
        }
        // A match spanning pieces can only end in the first size - 1
        // bytes. Search the rest as a contiguous slice. After a miss,
        // only the last size - 1 bytes can still begin a match.
        if *matched != 0
            && let Some(end) = self.partial(&bytes[..size - 1], matched)
        {
            return Some(end);
        }
        if let Some(start) = self.finder.find(bytes) {
            *matched = self.prefix[size - 1];
            return Some(start + size);
        }
        *matched = 0;
        self.partial(&bytes[bytes.len() - (size - 1)..], matched)
    }

    fn partial(&self, bytes: &[u8], matched: &mut usize) -> Option<usize> {
        let needle = self.finder.needle();
        let mut n = *matched;
        for (i, &byte) in bytes.iter().enumerate() {
            while n > 0 && needle[n] != byte {
                n = self.prefix[n - 1];
            }
            if needle[n] == byte {
                n += 1;
                if n == needle.len() {
                    *matched = self.prefix[n - 1];
                    return Some(i + 1);
                }
            }
        }
        *matched = n;
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #[test]
        fn every_overlapping_byte_match_survives_arbitrary_splits(
            text in "[abΩ字]{0,180}",
            needle in prop_oneof!["[abΩ字]{1,15}", "[ab]{1,4}", Just("aaba".to_owned())],
            widths in prop::collection::vec(1..200usize, 1..10),
        ) {
            let pattern = Literal::new(&needle);
            let bytes = text.as_bytes();
            let expected = bytes
                .windows(needle.len())
                .enumerate()
                .filter_map(|(i, slice)| (slice == needle.as_bytes()).then_some(i + needle.len()))
                .collect::<Vec<_>>();
            let mut actual = Vec::new();
            let mut matched = 0;
            let mut start = 0;
            for width in widths.iter().cycle() {
                if start == bytes.len() {
                    break;
                }
                let end = (start + width).min(bytes.len());
                while let Some(n) = pattern.advance(&bytes[start..end], &mut matched) {
                    start += n;
                    actual.push(start);
                }
                let prefix = (0..needle.len())
                    .rev()
                    .find(|&n| bytes[..end].ends_with(&needle.as_bytes()[..n]))
                    .unwrap();
                prop_assert_eq!(matched, prefix);
                start = end;
            }
            prop_assert_eq!(actual, expected);
        }
    }
}
