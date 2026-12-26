//! Keep a large body intact until it reaches the page. Preview
//! assigns some outer IDs after the IDs inside a paragraph or inset,
//! so the renderer only knows their opening tags once it has the body.

use std::collections::VecDeque;
use std::fmt::Write;

const BATCH: usize = 64 * 1024;

#[derive(Default)]
pub(super) struct Fragment {
    // Ordinary paragraphs only use the last string. Completed large runs
    // travel together, with new opening tags added at the front.
    parts: VecDeque<String>,
    pub tail: String,
}

impl From<String> for Fragment {
    fn from(tail: String) -> Self {
        Self {
            tail,
            ..Self::default()
        }
    }
}

impl Fragment {
    pub fn parts(&self) -> impl Iterator<Item = &str> {
        self.parts
            .iter()
            .map(String::as_str)
            .chain([self.tail.as_str()])
    }

    pub fn is_empty(&self) -> bool {
        self.parts.is_empty() && self.tail.is_empty()
    }

    pub fn is_blank(&self) -> bool {
        self.parts().all(|s| s.trim().is_empty())
    }

    pub fn end(&self) -> (usize, usize) {
        (self.parts.len(), self.tail.len())
    }

    pub fn blank_after(&self, (part, byte): (usize, usize)) -> bool {
        let mut rest = self.parts().skip(part);
        rest.next()
            .and_then(|s| s.get(byte..))
            .is_some_and(|s| s.trim().is_empty())
            && rest.all(|s| s.trim().is_empty())
    }

    pub fn append(&mut self, mut inner: Self) {
        if inner.parts.is_empty() && inner.tail.len() < BATCH {
            if self.tail.is_empty() {
                self.tail = inner.tail;
            } else {
                self.tail.push_str(&inner.tail);
            }
            return;
        }
        if self.parts.is_empty() {
            if !self.tail.is_empty() {
                inner.parts.push_front(std::mem::take(&mut self.tail));
            }
            self.parts = inner.parts;
        } else {
            if !self.tail.is_empty() {
                self.parts.push_back(std::mem::take(&mut self.tail));
            }
            self.parts.append(&mut inner.parts);
        }
        if inner.tail.len() >= BATCH {
            self.parts.push_back(inner.tail);
        } else {
            self.tail = inner.tail;
        }
    }

    pub fn wrap(self, opening: String, closing: &str) -> Self {
        let mut outer = Self::from(opening);
        outer.append(self);
        outer.tail.push_str(closing);
        outer
    }

    pub fn finish(mut self) -> String {
        // The first part may be a full document followed by its index.
        // Grow that allocation once and release each part as we join it.
        let Some(mut out) = self.parts.pop_front() else {
            return self.tail;
        };
        out.reserve(self.parts().map(str::len).sum());
        for part in self.parts {
            out.push_str(&part);
        }
        out.push_str(&self.tail);
        out
    }
}

/// Only the top-level article can be streamed. Nested layouts may still
/// need to be inspected, wrapped or discarded by the enclosing inset.
#[derive(Default)]
pub(super) struct Page<'a> {
    pub buffer: Fragment,
    pub send: Option<&'a mut dyn FnMut(&str)>,
}

impl Page<'_> {
    pub fn append(&mut self, html: Fragment) {
        if self.send.is_some() {
            for part in html.parts() {
                self.push_str(part);
            }
        } else {
            self.buffer.append(html);
        }
    }

    pub fn push_str(&mut self, fragment: &str) {
        let buffer = &mut self.buffer.tail;
        if buffer.len() + fragment.len() >= BATCH
            && let Some(send) = &mut self.send
        {
            if !buffer.is_empty() {
                send(buffer);
                buffer.clear();
            }
            if fragment.len() >= BATCH {
                send(fragment);
                return;
            }
        }
        buffer.push_str(fragment);
    }
}

impl Write for Page<'_> {
    fn write_str(&mut self, fragment: &str) -> std::fmt::Result {
        self.push_str(fragment);
        Ok(())
    }
}
