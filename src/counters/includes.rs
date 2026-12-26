//! One immutable revision can appear many times in a document. Resolution
//! paths and counters belong to the occurrence, source addresses to the file.
use crate::address::{QueryIndex, build_query_index};
use crate::ast::{Document, NodeId};
use crate::cache::hash_text;
use crate::parser::parse_saved;
use crate::paths::read_text_file;
use crate::text_utils::{document_branches, find_body};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum IncludeMode {
    Numbers,
    Audit,
    /// Track label coverage and child revisions without numbering them.
    References,
    Preview {
        reference_names: bool,
    },
}

impl IncludeMode {
    pub(super) fn is_preview(self) -> bool {
        matches!(self, Self::Preview { .. })
    }

    pub(super) fn tracks_coverage(self) -> bool {
        matches!(self, Self::Audit | Self::References)
    }
}

#[derive(Clone)]
pub(crate) struct IncludedDocument {
    pub path: PathBuf,
    pub source: Arc<ChildSource>,
}

pub(crate) struct ChildSource {
    pub canonical: PathBuf,
    pub doc: Document,
    pub body: Vec<NodeId>,
    pub branches: HashMap<String, bool>,
    pub disk_hash: String,
    addresses: OnceLock<QueryIndex>,
    authors: OnceLock<HashMap<i32, String>>,
}

impl ChildSource {
    pub(crate) fn parse(
        text: String,
        canonical: PathBuf,
        master: &HashMap<String, bool>,
        mode: IncludeMode,
    ) -> Option<Self> {
        let text = Arc::new(text);
        let doc = parse_saved(Arc::clone(&text), false).ok()?.document;
        let body = find_body(&doc);
        let mut branches = document_branches(&doc);
        branches.extend(master.clone());
        Some(Self {
            canonical,
            doc,
            body,
            branches,
            disk_hash: if mode.is_preview() {
                hash_text(&text)
            } else {
                String::new()
            },
            addresses: OnceLock::new(),
            authors: OnceLock::new(),
        })
    }

    // Apply the same depth bound in numbering, audits and Preview, even
    // when each individual file is shallow enough to parse on its own.
    pub(crate) fn fits_at(&self, depth: usize) -> bool {
        depth + self.doc.source_depth <= crate::parser::MAX_BLOCK_DEPTH
    }

    pub(crate) fn authors(&self) -> &HashMap<i32, String> {
        self.authors
            .get_or_init(|| crate::tracked_changes::document_authors(&self.doc))
    }

    pub(crate) fn addresses(&self) -> &QueryIndex {
        self.addresses
            .get_or_init(|| build_query_index(&self.doc, self.doc.root()))
    }
}

pub(super) struct Sources {
    pub mode: IncludeMode,
    files: HashMap<PathBuf, Arc<ChildSource>>,
    bytes: usize,
    nodes: usize,
}

impl Sources {
    pub fn new(mode: IncludeMode) -> Self {
        Self {
            mode,
            files: HashMap::new(),
            bytes: 0,
            nodes: 0,
        }
    }

    /// Audits already need every child for the next pass. Preview can fall
    /// back to loading a child on demand, so bound retained text and tree
    /// size independently. A book with many chapters need not fit in memory.
    pub fn load(
        &mut self,
        path: &Path,
        canonical: PathBuf,
        master: &HashMap<String, bool>,
    ) -> Result<(Arc<ChildSource>, bool), &'static str> {
        if let Some(source) = self.files.get(&canonical) {
            return Ok((Arc::clone(source), true));
        }
        let text = read_text_file(path).map_err(|_| "unreadable")?;
        let size = text.len();
        let source = ChildSource::parse(text, canonical, master, self.mode).ok_or("parse_error")?;
        if !super::has_document_body(&source.doc) {
            return Err("parse_error");
        }
        let source = Arc::new(source);
        let retain = match self.mode {
            IncludeMode::Numbers => false,
            IncludeMode::Audit | IncludeMode::References => true,
            IncludeMode::Preview { .. } => {
                self.nodes + source.doc.node_count() <= 32_768
                    && self.bytes + size <= 2 * 1024 * 1024
            }
        };
        if retain {
            self.nodes += source.doc.node_count();
            self.bytes += size;
            self.files
                .insert(source.canonical.clone(), Arc::clone(&source));
        }
        Ok((source, retain))
    }
}
