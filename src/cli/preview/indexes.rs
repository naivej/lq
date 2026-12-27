//! A save often changes only prose. Let the extension keep an index
//! it has already checked when its complete column JSON is identical.
//! Compare the two indexes separately, including source lines, child
//! origins, authors, timestamps and snippets.

use crate::cache::hex_digest;
use serde::{Serialize, Serializer, ser::Error};
use sha2::{Digest, Sha256};
use std::io::{self, BufWriter, Write};

pub(super) struct Index<T> {
    pub data: T,
    prior: Option<String>,
}

impl<T> From<T> for Index<T> {
    fn from(data: T) -> Self {
        Self { data, prior: None }
    }
}

pub(super) fn offer<T, C>(request: &str, tokens: &mut Index<T>, changes: &mut Index<C>) {
    let Some((left, right)) = request
        .strip_prefix("keys-1:")
        .and_then(|s| s.split_once(':'))
    else {
        return;
    };
    let valid = |key: &str| {
        key.is_empty() || (key.len() == 64 && key.bytes().all(|b| b.is_ascii_hexdigit()))
    };
    if valid(left) && valid(right) {
        tokens.prior = (!left.is_empty()).then(|| left.into());
        changes.prior = (!right.is_empty()).then(|| right.into());
    }
}

#[derive(Default)]
struct Fingerprint {
    hash: Sha256,
    bytes: usize,
}

impl Write for Fingerprint {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.hash.update(data);
        self.bytes += data.len();
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[derive(Serialize)]
struct Reference {
    reuse: String,
    bytes: usize,
}

impl<T: Serialize> Serialize for Index<T> {
    fn serialize<S: Serializer>(&self, writer: S) -> Result<S::Ok, S::Error> {
        let Some(prior) = &self.prior else {
            return self.data.serialize(writer);
        };
        // Do not allocate an index-sized string just to decide whether
        // to send it. Both passes stream the same immutable column view.
        let mut fingerprint = Fingerprint::default();
        let mut out = BufWriter::with_capacity(64 * 1024, &mut fingerprint);
        serde_json::to_writer(&mut out, &self.data).map_err(S::Error::custom)?;
        out.flush().map_err(S::Error::custom)?;
        drop(out);
        let key = hex_digest(&fingerprint.hash.finalize());
        if prior != &key {
            return self.data.serialize(writer);
        }
        Reference {
            reuse: key,
            bytes: fingerprint.bytes,
        }
        .serialize(writer)
    }
}
