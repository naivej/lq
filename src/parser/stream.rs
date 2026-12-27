//! Feed the strict line scanner complete UTF-8 lines. Borrow fields in place
//! within each window and retain only unclosed blocks across reads.

use super::{ParseError, Scanner, Syntax, missing_header};
use crate::paths::TextReadError;
use std::io::{ErrorKind, Read};

pub(crate) const WINDOW_BYTES: usize = 256 * 1024;

#[derive(Debug)]
pub(crate) enum ScanError {
    Read(TextReadError),
    Parse(ParseError),
}

#[derive(Default, Clone)]
struct Progress {
    open: Vec<(String, u32)>,
    opaque_end: Option<&'static str>,
    lines: usize,
}

impl Progress {
    fn resume(&self) -> Scanner<'_> {
        Scanner {
            stack: self
                .open
                .iter()
                .map(|(tag, line)| (tag.as_str(), *line))
                .collect(),
            opaque_end: self.opaque_end,
            lines: self.lines,
        }
    }
}

pub(crate) struct Window<'a> {
    progress: &'a mut Progress,
    text: &'a str,
}

/// Revisit one bounded batch with its original nesting and line numbers.
/// No file access is needed after the scan, even if the file has changed.
pub(crate) struct SavedWindow {
    before: Progress,
    text: String,
}

impl SavedWindow {
    pub(crate) fn syntax(&self, kind: crate::ast::SavedSyntax) -> Syntax<'_> {
        kind.read(&self.text)
    }

    /// A pipe, a small document or a file with an unusually long line.
    pub(crate) fn document(
        text: String,
        visit: impl FnMut(usize, u32, Syntax<'_>),
    ) -> Result<Self, ParseError> {
        super::visit_document(&text, visit)?;
        Ok(Self::validated(text))
    }

    /// Wrap a complete file already checked by the strict query scanner.
    pub(crate) fn validated(text: String) -> Self {
        Self {
            before: Progress::default(),
            text,
        }
    }

    /// Replay a successfully checked batch on demand. The bytes and the
    /// parser stack are identical to those of the validation pass.
    pub(crate) fn events(&self) -> impl Iterator<Item = (usize, u32, Syntax<'_>)> + Clone {
        let mut scanner = self.before.resume();
        let mut notes = Vec::new();
        self.text.split('\n').filter_map(move |line| {
            let mut event = None;
            scanner
                .feed(
                    std::iter::once(line),
                    false,
                    &mut notes,
                    &mut |depth, line, kind| {
                        event = Some((depth, line, kind));
                    },
                )
                .expect("validated input");
            event
        })
    }

    /// Reuse the strict scanner, including its original delimiter stack.
    /// Replaying consumes the saved progress and cannot alter other pages.
    pub(crate) fn replay<R>(mut self, read: impl FnOnce(Window<'_>) -> R) -> R {
        read(Window {
            progress: &mut self.before,
            text: &self.text,
        })
    }

    pub(crate) fn first_line(&self) -> usize {
        self.before.lines.saturating_add(1)
    }

    pub(crate) fn visit<'a>(
        &'a self,
        mut visit: impl FnMut(usize, u32, Syntax<'a>),
    ) -> Result<(), ParseError> {
        self.before
            .resume()
            .feed(self.text.split('\n'), false, &mut Vec::new(), &mut visit)
            .map(drop)
    }
}

impl<'a> Window<'a> {
    pub(crate) fn text(&self) -> &'a str {
        self.text
    }

    /// Copy the backing bytes only if an event will be needed again.
    pub(crate) fn retain(
        self,
        mut needed: impl FnMut(usize, u32, Syntax<'a>) -> bool,
    ) -> Result<Option<SavedWindow>, ParseError> {
        let before = self.progress.clone();
        let text = self.text;
        let mut keep = false;
        self.visit(|d, l, k| keep |= needed(d, l, k))?;
        Ok(keep.then(|| SavedWindow {
            before,
            text: text.to_owned(),
        }))
    }

    pub(crate) fn save(&self) -> SavedWindow {
        SavedWindow {
            before: self.progress.clone(),
            text: self.text.to_owned(),
        }
    }

    pub(crate) fn visit(self, visit: impl FnMut(usize, u32, Syntax<'a>)) -> Result<(), ParseError> {
        self.scan(visit).map(drop)
    }

    /// Return the number of blocks still open after any closing lines.
    /// End tags do not emit nodes. Consumers can release finished blocks
    /// before the bytes backing this batch go away.
    pub(crate) fn scan(
        self,
        mut visit: impl FnMut(usize, u32, Syntax<'a>),
    ) -> Result<usize, ParseError> {
        let mut scan = self.progress.resume();
        scan.feed(self.text.split('\n'), false, &mut Vec::new(), &mut visit)?;
        *self.progress = Progress {
            open: scan
                .stack
                .into_iter()
                .map(|(tag, line)| (tag.to_owned(), line))
                .collect(),
            opaque_end: scan.opaque_end,
            lines: scan.lines,
        };
        Ok(self.progress.open.len())
    }
}

/// Return false when one line would exceed the streaming buffer or the
/// consumer needs a whole-document index. Discard partial results in that
/// case and run the regular reader before reporting a result or an error.
///
/// Validate the entire file before publishing any result. A later read or
/// encoding error takes precedence over a syntax error, as with read_text_file.
pub(crate) fn windows(
    mut reader: impl Read,
    read_size: usize,
    needs_index: impl Fn(&str) -> bool,
    mut accept: impl FnMut(Window<'_>) -> Result<(), ParseError>,
) -> Result<bool, ScanError> {
    let mut bytes = vec![0; WINDOW_BYTES];
    let read_size = read_size.clamp(1, WINDOW_BYTES);
    let mut pending = 0;
    let mut failure = None;
    let mut header = false;
    let mut progress = Progress::default();
    loop {
        if pending == bytes.len() {
            return Ok(false);
        }
        let until = bytes.len().min(pending + read_size);
        let read = match reader.read(&mut bytes[pending..until]) {
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(ScanError::Read(TextReadError::Io(e))),
            Ok(n) => n,
        };
        let end = pending + read;
        // The scanner splits on LF, including a trailing empty line. Omit
        // the separator between windows and submit the final line even at EOF.
        let cut = if read == 0 {
            end
        } else if let Some(offset) = bytes[pending..end].iter().rposition(|&x| x == b'\n') {
            pending + offset
        } else {
            pending = end;
            continue;
        };
        let text = std::str::from_utf8(&bytes[..cut])
            .map_err(|_| ScanError::Read(TextReadError::NotUtf8))?;
        if !header && failure.is_none() {
            let first = text.trim_start();
            if !first.is_empty() {
                header = first.starts_with('#');
                if !header {
                    failure = Some(missing_header());
                }
            }
        }
        if failure.is_none() {
            if needs_index(text) {
                return Ok(false);
            }
            failure = accept(Window {
                progress: &mut progress,
                text,
            })
            .err();
        }
        if read == 0 {
            break;
        }
        bytes.copy_within(cut + 1..end, 0);
        pending = end - cut - 1;
    }
    if let Some(error) = failure {
        return Err(ScanError::Parse(error));
    }
    if !header {
        return Err(ScanError::Parse(missing_header()));
    }
    progress.resume().finish().map_err(ScanError::Parse)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::visit_document;
    use proptest::prelude::*;

    proptest! {
        #[test]
        fn saved_windows_never_wrap_a_late_source_line_to_zero(
            room in 1..129usize,
            count in 1..192usize,
        ) {
            let start = u32::MAX as usize - room;
            let saved = SavedWindow {
                before: Progress { lines: start, ..Default::default() },
                text: "\n".repeat(count - 1),
            };
            let mut lines = Vec::new();
            let result = saved.visit(|_, line, _| lines.push(line));
            prop_assert_eq!(result.is_ok(), count <= room);
            prop_assert!(lines.iter().copied().map(|n| n as usize)
                .eq((1..=count.min(room)).map(|n| start + n)));
        }

        #[test]
        fn chunk_size_never_changes_syntax_coordinates_or_the_first_parse_error(
            block in prop::sample::select(vec![
                "inset Formula",
                "inset ERT",
                "preamble",
                "layout Plain Layout",
            ]),
            pieces in prop::collection::vec(
                prop::sample::select(vec![
                    "",
                    "   ",
                    "字😄",
                    "\r",
                    "\\emph on",
                    "\\backslash",
                    "\\begin_inset Foot",
                    "\\end_inset",
                    "\\end_preamble",
                    "\\end_layout",
                    "\\branch hidden",
                    "\\end_branch",
                    "\\change_inserted 1 2",
                ]),
                1..28,
            ),
            padding in 0..30usize,
            valid_header in any::<bool>(),
            newline in prop::sample::select(vec!["\n", "\r\n"]),
            tail in 0..5usize,
            size in 1..112usize,
        ) {
            let mut text = "\n ".repeat(padding);
            if valid_header {
                text.push_str("#LyX\n");
            }
            text.push_str(&format!(
                "\\begin_document\n\\begin_body\n\\begin_{block}\n"
            ));
            text.push_str(&pieces.join("\n"));
            let tag = block.split_whitespace().next().unwrap();
            text.push_str(&format!("\n\\end_{tag}\n\\end_body\n\\end_document"));
            text.push_str(&"\n".repeat(tail));
            let text = text.replace('\n', newline);
            let mut expected = Vec::new();
            let result = visit_document(&text, |d, l, k| expected.push((d, l, k.into_owned())));
            let mut actual = Vec::new();
            let streamed = windows(text.as_bytes(), size, |_| false, |window| {
                if let Some(batch) = window.retain(|_, _, _| true)? {
                    actual.extend(batch.events().map(|(d, l, k)| (d, l, k.into_owned())));
                }
                Ok(())
            });
            match (result, streamed) {
                (Ok(()), Ok(true)) => prop_assert_eq!(actual, expected),
                (Err(a), Err(ScanError::Parse(b))) => prop_assert_eq!(a, b),
                pair => panic!("stream and document disagree: {pair:?}"),
            }
        }

        #[test]
        fn invalid_utf8_has_priority_even_after_an_unexpected_close(
            size in 1..127usize,
            padding in 0..513usize,
            invalid in 0x80..=0xffu8,
        ) {
            let mut source = b"#LyX\n\\end_inset\n".to_vec();
            source.extend("x\n".repeat(padding).bytes());
            source.push(invalid);
            let result = windows(source.as_slice(), size, |_| false, |window| window.visit(|_, _, _| {}));
            prop_assert!(matches!(
                result,
                Err(ScanError::Read(TextReadError::NotUtf8))
            ));
        }
    }
}
