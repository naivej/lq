//! `lq bib` (Deno `cli.ts` bib branches).

use super::common::{CliError, ParsedArgs, Sequence, print_json, read_lyx_source};
use super::projection::visit_selected;
use crate::bib::{Citation, bibliography_filenames, for_each_record};
use crate::paths::resolve_document_asset;
use crate::query::FlatSelector;
use crate::text_utils::inset_param;
use regex::RegexSetBuilder;
use serde::Serialize;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

fn search_filter(search: Option<&str>) -> Result<impl Fn(&Citation) -> bool, CliError> {
    let terms = search
        .filter(|s| !s.trim().is_empty())
        .map(|s| RegexSetBuilder::new(s.split_whitespace().map(regex::escape))
            .case_insensitive(true)
            .build())
        .transpose()
        .map_err(|error| {
            CliError::new(
                "INVALID_FLAG",
                format!("Could not prepare the bibliography search ({error}). Try a shorter --search value."),
            )
        })?;
    Ok(move |c: &Citation| {
        let Some(terms) = &terms else { return true };
        let haystack = format!(
            "{} {} {} {}",
            c.key,
            c.author.as_deref().unwrap_or_default(),
            c.title.as_deref().unwrap_or_default(),
            c.year.as_deref().unwrap_or_default(),
        );
        terms.matches(&haystack).iter().count() == terms.len()
    })
}

fn read_database(path: &Path) -> Result<String, CliError> {
    fs::read_to_string(path).map_err(|error| {
        let reason = if error.kind() == std::io::ErrorKind::InvalidData {
            format!(
                "File exists but is not valid UTF-8: {}. Save the file as UTF-8 and retry.",
                path.display()
            )
        } else {
            format!(
                "Could not read or parse bib file '{}': {error}",
                path.display()
            )
        };
        CliError::new("BIB_READ_ERROR", reason)
    })
}

// Later records win without moving the key's first position.
struct ByKey<K, V> {
    positions: HashMap<K, usize>,
    rows: Vec<V>,
}

impl<K: std::hash::Hash + Eq, V> ByKey<K, V> {
    fn new() -> Self {
        Self {
            positions: HashMap::new(),
            rows: Vec::new(),
        }
    }

    fn into_rows(self) -> Vec<V> {
        self.rows
    }

    fn insert(&mut self, key: K, record: V) {
        let index = *self.positions.entry(key).or_insert(self.rows.len());
        if index == self.rows.len() {
            self.rows.push(record);
        } else {
            self.rows[index] = record;
        }
    }
}

#[derive(Serialize)]
struct Bibliography<T> {
    data: T,
}

fn print_bib_files(bib_paths: &[PathBuf], search: Option<&str>) -> Result<(), CliError> {
    if bib_paths.is_empty() {
        return Err(CliError::new(
            "NO_BIBFILE",
            "No .bib files are referenced by the bibliography inset. Add a .bib file in LyX, then rerun 'lq bib'.",
        ));
    }
    let matches = search_filter(search)?;
    if let [path] = bib_paths {
        let raw = read_database(path)?;
        let mut index = ByKey::new();
        for_each_record(&raw, |record| index.insert(record.key, record));
        let rows = index.into_rows();
        print_json(Bibliography {
            data: Sequence(|| rows.iter().map(|record| record.citation()).filter(&matches)),
        });
    } else {
        // A later database can replace a matching record with a non-match.
        // Keep its slot, release the file, and only print after all reads succeed.
        let mut index = ByKey::new();
        for path in bib_paths {
            let raw = read_database(path)?;
            for_each_record(&raw, |record| {
                let citation = record.citation();
                let value = matches(&citation).then(|| Box::new(citation));
                index.insert(record.key.to_owned(), value);
            });
        }
        let rows = index.into_rows();
        print_json(Bibliography {
            data: Sequence(|| rows.iter().flatten()),
        });
    }
    Ok(())
}

fn lyx_dir(file_path: &str) -> PathBuf {
    let path = Path::new(file_path);
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    };
    abs.parent().map(Path::to_path_buf).unwrap_or(abs)
}

fn collect_bib_paths(file_path: &str) -> Result<Vec<PathBuf>, CliError> {
    let source = read_lyx_source(file_path)?;
    let plan = FlatSelector::parse("inset[CommandInset bibtex]", false)
        .expect("a structural inset selector");
    let selected = plan
        .select(&source)
        .map_err(|e| CliError::new("PARSE_ERROR", e.message))?;
    let mut found = false;
    let mut databases = Vec::new();
    visit_selected(&source, selected, |doc, node, _| {
        found = true;
        if let Some(value) = inset_param(doc, node, "bibfiles") {
            databases.push(value.to_owned());
        }
    })?;
    if !found {
        return Err(CliError::new(
            "NO_BIBLIO",
            format!(
                "No bibliography inset was found. Inspect the document with 'lq read {file_path} \"inset[CommandInset bibtex]\"' or add a bibliography in LyX, then rerun 'lq bib'."
            ),
        ));
    }
    let lyx_dir = lyx_dir(file_path);
    let mut bib_paths = Vec::new();
    for value in databases {
        bib_paths.extend(
            bibliography_filenames(&value, |name| {
                resolve_document_asset(name, [lyx_dir.as_path()]).is_file()
            })
            .map(|name| resolve_document_asset(&name, [lyx_dir.as_path()])),
        );
    }
    Ok(bib_paths)
}

pub fn run_direct_bib(file_path: &str, flags: &ParsedArgs) -> Result<(), CliError> {
    print_bib_files(&[PathBuf::from(file_path)], flags.str("search"))
}

pub fn run_document_bib(file_path: &str, flags: &ParsedArgs) -> Result<(), CliError> {
    let bib_paths = collect_bib_paths(file_path)?;
    print_bib_files(&bib_paths, flags.str("search"))
}
