//! `lq bib` (Deno `cli.ts` bib branches).

use super::common::{CliError, ParsedArgs, print_json};
use crate::Document;
use crate::bib::{Citation, bibliography_filenames, parse_bibtex};
use crate::paths::resolve_document_asset;
use crate::query::query;
use crate::text_utils::inset_param;
use regex::RegexSetBuilder;
use serde_json::json;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

fn parse_bib_flags(flags: &ParsedArgs) -> Option<String> {
    flags
        .str("search")
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn dedup_citations(citations: Vec<Citation>) -> Vec<Citation> {
    let mut order: Vec<Citation> = Vec::new();
    let mut index_of: HashMap<String, usize> = HashMap::new();
    for citation in citations {
        if let Some(&idx) = index_of.get(&citation.key) {
            order[idx] = citation;
        } else {
            index_of.insert(citation.key.clone(), order.len());
            order.push(citation);
        }
    }
    order
}

fn filter_search(
    mut citations: Vec<Citation>,
    search: Option<&str>,
) -> Result<Vec<Citation>, CliError> {
    let Some(search) = search.filter(|search| !search.trim().is_empty()) else {
        return Ok(citations);
    };
    let terms = RegexSetBuilder::new(search.split_whitespace().map(regex::escape))
        .case_insensitive(true)
        .build()
        .map_err(|error| {
            CliError::new(
                "INVALID_FLAG",
                format!("Could not prepare the bibliography search ({error}). Try a shorter --search value."),
            )
        })?;
    citations.retain(|c| {
        let haystack = format!(
            "{} {} {} {}",
            c.key,
            c.author.as_deref().unwrap_or_default(),
            c.title.as_deref().unwrap_or_default(),
            c.year.as_deref().unwrap_or_default(),
        );
        terms.matches(&haystack).iter().count() == terms.len()
    });
    Ok(citations)
}

fn print_bib_files(bib_paths: &[PathBuf], search: Option<&str>) -> Result<(), CliError> {
    let mut citations = Vec::new();
    for bib_path in bib_paths {
        let raw = match fs::read(bib_path) {
            Ok(bytes) => match String::from_utf8(bytes) {
                Ok(text) => text,
                Err(_) => {
                    return Err(CliError::new(
                        "BIB_READ_ERROR",
                        format!(
                            "File exists but is not valid UTF-8: {}. Save the file as UTF-8 and retry.",
                            bib_path.display()
                        ),
                    ));
                }
            },
            Err(error) => {
                return Err(CliError::new(
                    "BIB_READ_ERROR",
                    format!(
                        "Could not read or parse bib file '{}': {error}",
                        bib_path.display()
                    ),
                ));
            }
        };
        citations.extend(parse_bibtex(&raw));
    }
    if bib_paths.is_empty() {
        return Err(CliError::new(
            "NO_BIBFILE",
            "No .bib files are referenced by the bibliography inset. Add a .bib file in LyX, then rerun 'lq bib'.",
        ));
    }
    let unique = filter_search(dedup_citations(citations), search)?;
    print_json(json!({ "data": unique }));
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

fn collect_bib_paths(ast: &Document, file_path: &str) -> Result<Vec<PathBuf>, CliError> {
    let nodes = match query(ast, "inset[CommandInset bibtex]") {
        Ok(nodes) => nodes,
        Err(error) => return Err(CliError::new("INVALID_SELECTOR", error.message)),
    };
    if nodes.is_empty() {
        return Err(CliError::new(
            "NO_BIBLIO",
            format!(
                "No bibliography inset was found. Inspect the document with 'lq read {file_path} \"inset[CommandInset bibtex]\"' or add a bibliography in LyX, then rerun 'lq bib'."
            ),
        ));
    }
    let lyx_dir = lyx_dir(file_path);
    let mut bib_paths = Vec::new();
    for node in nodes {
        if let Some(value) = inset_param(ast, node, "bibfiles") {
            bib_paths.extend(
                bibliography_filenames(value, |name| {
                    resolve_document_asset(name, [lyx_dir.as_path()]).is_file()
                })
                .map(|name| resolve_document_asset(&name, [lyx_dir.as_path()])),
            );
        }
    }
    Ok(bib_paths)
}

pub fn run_direct_bib(file_path: &str, flags: &ParsedArgs) -> Result<(), CliError> {
    let search = parse_bib_flags(flags);
    print_bib_files(&[PathBuf::from(file_path)], search.as_deref())
}

pub fn run_document_bib(
    ast: &Document,
    file_path: &str,
    flags: &ParsedArgs,
) -> Result<(), CliError> {
    let search = parse_bib_flags(flags);
    let bib_paths = collect_bib_paths(ast, file_path)?;
    print_bib_files(&bib_paths, search.as_deref())
}
