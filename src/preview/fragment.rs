//! Keep a large body intact until it reaches the page. Preview
//! assigns some outer IDs after the IDs inside a paragraph or inset,
//! so the renderer only knows their opening tags once it has the body.

use std::collections::VecDeque;
use std::fmt::Write;

const BATCH: usize = 64 * 1024;

/// Keep space for an ordinary paragraph, an inset body and its nested
/// text while streaming a page. A large paste or a deeply nested layout
/// cannot increase the pool beyond four batches.
#[derive(Default)]
pub(super) struct Buffers(Vec<String>);

impl Buffers {
    pub fn start(&mut self) -> Fragment {
        self.0.pop().unwrap_or_default().into()
    }

    fn release(&mut self, mut text: String) {
        if self.0.len() < 4 && (1..=BATCH).contains(&text.capacity()) {
            text.clear();
            self.0.push(text);
        }
    }
}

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

    pub fn append(&mut self, mut inner: Self, buffers: &mut Buffers) {
        if inner.parts.is_empty() && inner.tail.len() < BATCH {
            if self.tail.is_empty() {
                std::mem::swap(&mut self.tail, &mut inner.tail);
            } else {
                self.tail.push_str(&inner.tail);
            }
            buffers.release(inner.tail);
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

    pub fn wrap(self, opening: String, closing: &str, buffers: &mut Buffers) -> Self {
        let mut outer = Self::from(opening);
        outer.append(self, buffers);
        outer.tail.push_str(closing);
        outer
    }

    pub fn finish(mut self) -> String {
        if self.parts.is_empty() {
            return self.tail;
        }
        let bytes = self.parts().map(str::len).sum::<usize>();
        // A large paragraph, paste or formula often owns almost the
        // whole page. Fold the short opening tags into that allocation
        // instead of building a second page beside it. Bound any scratch
        // space for those tags even when there are many nested insets.
        let mut prefix = String::new();
        let pivot = self.parts().position(|s| s.len() > bytes / 2);
        if let Some(pivot) = pivot
            && self.parts().take(pivot).map(str::len).sum::<usize>() <= BATCH
        {
            prefix = self.parts.drain(..pivot).collect();
        }
        let mut out = self
            .parts
            .pop_front()
            .unwrap_or_else(|| std::mem::take(&mut self.tail));
        out.reserve(bytes - out.len());
        out.insert_str(0, &prefix);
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
    pub fn append(&mut self, html: Fragment, buffers: &mut Buffers) {
        if self.send.is_some() {
            for part in html.parts() {
                self.push_str(part);
            }
            buffers.release(html.tail);
        } else {
            self.buffer.append(html, buffers);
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
