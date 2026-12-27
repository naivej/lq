//! Line CST writer (Deno `serializer.ts`). Always joins with `\n`.
use crate::ast::{Document, NodeId, Syntax};
use crate::cache::hex_digest;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;

pub fn serialize(doc: &Document) -> String {
    let mut out = Output::new(Vec::new(), SavedLines::default());
    out.nodes(doc, doc.children(doc.root()))
        .expect("invariant: writing to a Vec cannot fail");
    String::from_utf8(out.writer).expect("invariant: LyX lines are UTF-8")
}

/// Lines in the serialized revision. Only nodes reachable from the root can have a line.
#[derive(Default)]
pub(crate) struct SavedLines(Vec<u32>);

impl SavedLines {
    pub(crate) fn line(&self, id: NodeId) -> Option<u32> {
        self.0.get(id.index()).copied().filter(|&line| line > 0)
    }
}

/// Keep the checked handle until undo publication or removal finishes.
/// An edit can spend time parsing, or waiting for input on stdin. The file
/// may have been changed or removed in the meantime, even at the same size.
pub(crate) struct Destination<'a> {
    file: File,
    original: Option<&'a [u8]>,
}

impl<'a> Destination<'a> {
    pub(crate) fn open(path: &Path, input: Option<&'a str>) -> io::Result<Self> {
        let Some(original) = input.map(str::as_bytes) else {
            // The public library also supports writing a new document.
            return Ok(Self {
                file: File::create(path)?,
                original: None,
            });
        };
        let conflict = || {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "'{}' changed or was removed after lq read it. Check the current file and retry the edit.",
                    path.display()
                ),
            )
        };
        let mut file = File::options()
            .read(true)
            .write(true)
            .open(path)
            .map_err(|error| {
                if error.kind() == io::ErrorKind::NotFound {
                    conflict()
                } else {
                    error
                }
            })?;
        file.try_lock().map_err(|error| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "Could not lock '{}' for writing ({error}). Check whether another process is writing the file and retry.",
                    path.display()
                ),
            )
        })?;
        if file.metadata()?.len() != original.len() as u64 {
            return Err(conflict());
        }
        let mut buffer = vec![0; original.len().min(128 * 1024)];
        for chunk in original.chunks(128 * 1024) {
            let bytes = &mut buffer[..chunk.len()];
            file.read_exact(bytes)?;
            if bytes != chunk {
                return Err(conflict());
            }
        }
        Ok(Self {
            file,
            original: Some(original),
        })
    }
}

/// Preflight the reachable revision before opening the file. A footnote
/// or split can be deeper than the original input. Keep the same immutable
/// revision until the final separator and its snapshot hash are written.
pub(crate) struct Save<'a> {
    doc: &'a Document,
    lines: SavedLines,
}

impl<'a> Save<'a> {
    pub(crate) fn prepare(doc: &'a Document, source_lines: bool) -> io::Result<Self> {
        fn validate(doc: &Document, ids: &[NodeId], depth: usize) -> io::Result<()> {
            for &id in ids {
                let node = doc.view(id);
                match node.kind {
                    Syntax::Block { .. } => {
                        if depth == crate::parser::MAX_BLOCK_DEPTH {
                            return Err(io::Error::new(
                                io::ErrorKind::InvalidData,
                                format!(
                                    "This edit would create more than {} nested blocks. Choose a less deeply nested location or simplify the inserted content.",
                                    crate::parser::MAX_BLOCK_DEPTH
                                ),
                            ));
                        }
                        validate(doc, node.children, depth + 1)?;
                    }
                    Syntax::Document => validate(doc, node.children, depth)?,
                    _ => {}
                }
            }
            Ok(())
        }
        validate(doc, doc.children(doc.root()), 0)?;
        let lines = if source_lines {
            SavedLines(vec![0; doc.node_count()])
        } else {
            SavedLines::default()
        };
        Ok(Self { doc, lines })
    }

    /// When making a snapshot, return a key only if the bytes changed.
    /// Leave equivalent batches on disk. Only shorten the original file
    /// after successfully writing the entire new revision.
    pub(crate) fn write(
        self,
        destination: &mut Destination<'_>,
        snapshot: bool,
    ) -> io::Result<(SavedLines, Option<String>)> {
        let file = SavedFile {
            file: &mut destination.file,
            digest: snapshot.then(Sha256::new),
            remaining: destination.original.unwrap_or_default(),
            position: 0,
            seek: destination.original.is_some(),
            changed: destination.original.is_none(),
        };
        let mut out = Output::new(BufWriter::with_capacity(128 * 1024, file), self.lines);
        out.nodes(self.doc, self.doc.children(self.doc.root()))?;
        let written = out.writer.into_inner().map_err(|e| e.into_error())?;
        let shorter = !written.remaining.is_empty();
        if shorter {
            written.file.set_len(written.position)?;
        }
        let hash = written
            .digest
            .filter(|_| written.changed || shorter)
            .map(|h| hex_digest(&h.finalize()));
        Ok((out.lines, hash))
    }
}

// The open file was verified against the original bytes. The output
// cursor advances through skipped batches too, independently of where
// verification or the last physical write left the handle.
struct SavedFile<'a> {
    remaining: &'a [u8],
    position: u64,
    seek: bool,
    changed: bool,
    file: &'a mut File,
    digest: Option<Sha256>,
}

impl Write for SavedFile<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let n = if self.remaining.starts_with(bytes) {
            self.seek = true;
            bytes.len()
        } else {
            if self.seek {
                self.file.seek(SeekFrom::Start(self.position))?;
                self.seek = false;
            }
            self.changed = true;
            self.file.write(bytes)?
        };
        self.position += n as u64;
        self.remaining = self.remaining.get(n..).unwrap_or_default();
        if let Some(hash) = &mut self.digest {
            hash.update(&bytes[..n]);
        }
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

struct Output<W> {
    writer: W,
    lines: SavedLines,
    first: bool,
    next_line: usize,
}

impl<W: Write> Output<W> {
    fn new(writer: W, lines: SavedLines) -> Self {
        Self {
            writer,
            lines,
            first: true,
            next_line: 1,
        }
    }

    fn push(&mut self, node: Option<NodeId>, parts: &[&str]) -> io::Result<()> {
        // An empty first chunk is a real line too.
        if !self.first {
            self.writer.write_all(b"\n")?;
        }
        self.first = false;
        if !self.lines.0.is_empty() {
            if let Some(id) = node {
                self.lines.0[id.index()] = u32::try_from(self.next_line).unwrap_or_default();
            }
            self.next_line += 1;
            for part in parts {
                self.next_line += part.bytes().filter(|&byte| byte == b'\n').count();
            }
        }
        for part in parts {
            self.writer.write_all(part.as_bytes())?;
        }
        Ok(())
    }

    fn nodes(&mut self, doc: &Document, ids: &[NodeId]) -> io::Result<()> {
        for &id in ids {
            let node = doc.view(id);
            match node.kind {
                Syntax::Document => self.nodes(doc, node.children)?,
                Syntax::Block {
                    tag,
                    args,
                    is_begin_variant,
                } => {
                    let prefix = if is_begin_variant { "\\begin_" } else { "\\" };
                    match args {
                        Some(args) => self.push(Some(id), &[prefix, tag, " ", args])?,
                        None => self.push(Some(id), &[prefix, tag])?,
                    }
                    self.nodes(doc, node.children)?;
                    self.push(None, &["\\end_", tag])?;
                }
                Syntax::Property { key, value } => match value {
                    Some(value) => self.push(Some(id), &["\\", key, " ", value])?,
                    None => self.push(Some(id), &["\\", key])?,
                },
                Syntax::Text(text) => self.push(Some(id), &[text])?,
            }
        }
        Ok(())
    }
}
