//! The files used by a set of parsed LyX definitions. A new overlay can
//! change the result even when every previously loaded file is unchanged.

use super::{TextReadError, read_text_file};
use crate::cache::hash_bytes;
use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

#[derive(Default)]
pub(crate) struct Dependencies(Option<Checks>);

struct Checks {
    paths: Vec<(PathBuf, Input)>,
    files: HashMap<String, (PathBuf, usize)>,
    remaining: usize,
}

enum Input {
    NoFile,
    NotFound,
    Directory(bool),
}

impl Checks {
    fn accepts(&self, path: &Path) -> bool {
        self.paths.len() + self.files.len() < 256 && path.as_os_str().len() <= 4096
    }
}

impl Dependencies {
    pub fn record() -> Self {
        Self(Some(Checks {
            paths: Vec::new(),
            files: HashMap::new(),
            remaining: 512 * 1024,
        }))
    }

    pub fn discard(&mut self) {
        self.0 = None;
    }

    pub fn reusable(&self) -> bool {
        self.0.is_some()
    }

    fn add(&mut self, path: &Path, input: Input) {
        if let Some(checks) = &mut self.0 {
            if !checks.accepts(path) {
                self.discard();
            } else {
                checks.paths.push((path.to_owned(), input));
            }
        }
    }

    pub fn directory(&mut self, path: &Path) -> bool {
        let present = path.is_dir();
        self.add(path, Input::Directory(present));
        present
    }

    pub fn find(&mut self, name: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
        for dir in dirs {
            let path = dir.join(name);
            if path.is_file() {
                return Some(path);
            }
            self.add(&path, Input::NoFile);
        }
        None
    }

    pub fn read(&mut self, path: &Path) -> Result<String, TextReadError> {
        let result = read_text_file(path);
        if let Some(checks) = &mut self.0 {
            match &result {
                Ok(text) if text.len() <= checks.remaining && checks.accepts(path) => {
                    checks.remaining -= text.len();
                    let digest = hash_bytes(text.as_bytes());
                    // Binding deduplication and recursive Input both use
                    // canonical paths. If two files contain identical bytes,
                    // a new alias between them could change that decision.
                    // Replaying the same file after NoStyle or in another
                    // module is fine. Its contents need checking only once.
                    let (seen, _) = checks
                        .files
                        .entry(digest)
                        .or_insert_with(|| (path.to_owned(), text.len()));
                    if seen != path {
                        self.discard();
                    }
                }
                Err(e) if e.is_not_found() => self.add(path, Input::NotFound),
                _ => self.discard(),
            }
        }
        result
    }

    pub fn unchanged(&self) -> bool {
        let Some(checks) = &self.0 else { return false };
        if !checks.paths.iter().all(|(path, input)| match input {
            Input::NoFile => !path.is_file(),
            Input::NotFound => matches!(path.try_exists(), Ok(false)),
            Input::Directory(present) => path.is_dir() == *present,
        }) {
            return false;
        }
        let mut bytes = Vec::new();
        checks.files.iter().all(|(digest, (path, length))| {
            bytes.clear();
            // A file may be much larger now. Read at most one byte
            // beyond its original length, irrespective of metadata.
            #[cfg(unix)]
            if !path.is_file() {
                return false;
            }
            File::open(path)
                .and_then(|file| file.take(*length as u64 + 1).read_to_end(&mut bytes))
                .is_ok_and(|n| n == *length && hash_bytes(&bytes) == *digest)
        })
    }
}
