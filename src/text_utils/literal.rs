//! Literal matching across consecutive pieces of a LyX paragraph.
//! One prefix table can be shared by independent revision cursors.
pub(crate) struct Literal<T> {
    text: T,
    prefix: Vec<usize>,
}

impl<T: AsRef<str>> Literal<T> {
    pub(crate) fn new(text: T) -> Self {
        let bytes = text.as_ref().as_bytes();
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
        Self { text, prefix }
    }

    /// Return the end offset in this piece, retaining the longest matching
    /// suffix. A caller accepting a non-overlapping hit resets the cursor.
    pub(crate) fn advance(&self, bytes: &[u8], matched: &mut usize) -> Option<usize> {
        let needle = self.text.as_ref().as_bytes();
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
