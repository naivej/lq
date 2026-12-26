use super::{BROKEN_REFS, LABEL, OutlineList, Selection, Source};
use crate::ast::{NodeId, NodeKind};
use crate::bib::{bibliography_filenames, scan_bib_keys};
use crate::cli::common::{Sequence, with_line};
use crate::counters::{
    IncludedDocument, NumberedInclude, declared_master, float_kind, include_is_listings,
    is_longtable, starts_appendix,
};
use crate::latex_math::{literal_commands, plan_formula_lines};
use crate::paths::{read_text_file, resolve_document_asset};
use crate::prose::{MarkerExcerpts, Prose, project_ert};
use crate::text_utils::{
    document_branches, external_references, formula_source_node_at, formula_source_parts,
    inset_args, inset_param, is_non_output_inset, listing_param, split_keys,
};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Origin {
    Native,
    Formula,
    Ert,
}

impl Origin {
    fn name(self) -> &'static str {
        match self {
            Self::Native => "native",
            Self::Formula => "formula",
            Self::Ert => "ert",
        }
    }
}

#[derive(Clone, Copy)]
struct Site {
    inset: NodeId,
    source_node: NodeId,
    offset: usize,
}

impl Site {
    fn native(node: NodeId) -> Self {
        Self {
            inset: node,
            source_node: node,
            offset: 0,
        }
    }

    fn eligible(self, eligible: &impl Fn(NodeId) -> bool) -> bool {
        eligible(self.inset) || (self.source_node != self.inset && eligible(self.source_node))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Report {
    Labels,
    Broken,
    Counts,
}

struct Location {
    file: String,
    at: String,
    line: Option<u32>,
}

struct Definition {
    site: Site,
    nth: Option<usize>,
    key: String,
    origin: Origin,
    active: bool,
    row: Option<usize>,
    location: Option<Box<Location>>,
    target: Option<Arc<Value>>,
}

impl Definition {
    fn location(&self) -> Value {
        let site = self.location.as_ref().expect("reported definition");
        let mut value = with_line(json!({"file": site.file, "at": site.at}), site.line);
        if let Some(row) = self.row {
            value["row"] = json!(row);
        }
        value
    }

    fn value(&self, count: Option<usize>) -> Value {
        let mut value = self.target.as_deref().cloned().unwrap_or_else(empty_target);
        for (key, field) in self.location().as_object().expect("definition location") {
            value[key] = field.clone();
        }
        value["source"] = json!(self.origin.name());
        if let Some(count) = count {
            value["use_count"] = json!(count);
        }
        value
    }
}

struct Reference {
    site: Site,
    nth: usize,
    key: String,
    command: String,
    origin: Origin,
    active: bool,
    citation: bool,
    external_file: Option<Box<str>>,
}

#[derive(Default)]
struct KeyDefinitions {
    active: Vec<usize>,
    inactive: Vec<usize>,
    ert: Vec<usize>,
}

#[derive(Clone, Copy)]
enum Status {
    Missing,
    Unverified,
}

impl Status {
    fn name(self) -> &'static str {
        match self {
            Self::Missing => "missing",
            Self::Unverified => "unverified",
        }
    }
}

struct ScannedFile<'a, 'doc> {
    source: &'a Source<'doc>,
    path: &'a Path,
    branches: &'a HashMap<String, bool>,
    report: bool,
}

#[derive(Clone, Default)]
struct CounterContext {
    target: Option<Arc<Value>>,
    appendix: bool,
}

#[derive(Clone, Copy)]
struct CaptionOwner<'a> {
    node: NodeId,
    kind: &'a str,
    subfloat: bool,
}

pub(super) struct Audit<'a, 'doc> {
    report: Report,
    source: &'a Source<'doc>,
    file: PathBuf,
    definitions: Vec<Definition>,
    references: Vec<Reference>,
    keys: HashMap<String, KeyDefinitions>,
    uses: HashMap<String, usize>,
    next_nth: usize,
    bibliographies: Option<Vec<PathBuf>>,
    cite_keys: HashSet<String>,
    bibliography_available: bool,
    scanned: Vec<String>,
    gaps: Vec<Value>,
    labels_complete: bool,
    citations_complete: bool,
}

impl<'a, 'doc> Audit<'a, 'doc> {
    pub(super) fn new(
        source: &'a Source<'doc>,
        body: &[NodeId],
        file: &Path,
        report: Report,
    ) -> Self {
        let file = std::path::absolute(file).unwrap_or_else(|_| file.to_path_buf());
        let mut audit = Self {
            report,
            source,
            file: file.clone(),
            definitions: Vec::new(),
            references: Vec::new(),
            keys: HashMap::new(),
            uses: HashMap::new(),
            next_nth: 1,
            bibliographies: (report != Report::Labels).then(Vec::new),
            cite_keys: HashSet::new(),
            bibliography_available: false,
            scanned: Vec::new(),
            gaps: Vec::new(),
            labels_complete: true,
            citations_complete: true,
        };
        audit.scan(&file);
        if let Some(master) = declared_master(source.doc) {
            let path = resolve_document_asset(master, file.parent());
            audit.gap(&path, "master", "standalone_child");
        }
        let branches = document_branches(source.doc);
        let root = ScannedFile {
            source,
            path: &file,
            branches: &branches,
            report: true,
        };
        audit.walk(&root, body, &mut CounterContext::default(), None, true);
        audit.check_bibliographies();
        audit
    }

    fn path(&self, path: &Path) -> String {
        if let Some(directory) = self.file.parent() {
            for (levels, ancestor) in directory.ancestors().enumerate() {
                if !ancestor.as_os_str().is_empty()
                    && let Ok(suffix) = path.strip_prefix(ancestor)
                {
                    let relative: PathBuf = std::iter::repeat_n("..", levels).collect();
                    return relative.join(suffix).to_string_lossy().replace('\\', "/");
                }
            }
        }
        path.to_string_lossy().replace('\\', "/")
    }

    fn scan(&mut self, file: &Path) {
        let path = self.path(file);
        if !self.scanned.contains(&path) {
            self.scanned.push(path);
        }
    }

    fn gap(&mut self, path: &Path, kind: &str, reason: &str) {
        self.citations_complete = false;
        if kind != "bibliography" {
            self.labels_complete = false;
        }
        let gap = json!({"file": self.path(path), "kind": kind, "reason": reason});
        if !self.gaps.contains(&gap) {
            self.gaps.push(gap);
        }
    }

    fn coverage(&self, selector: Option<&str>) -> Value {
        json!({
            "file": self.path(&self.file),
            "scanned_files": self.scanned,
            "unscanned": self.gaps,
            "output_scope": selector.unwrap_or("default"),
            "ert_scanned": true,
        })
    }

    fn nth(&mut self) -> usize {
        let nth = self.next_nth;
        self.next_nth += 1;
        nth
    }

    fn define(&mut self, file: &ScannedFile<'_, '_>, mut definition: Definition) {
        if file.report {
            definition.nth = Some(self.nth());
        }
        // Only the full label report and evidence for broken targets
        // need selectors or file locations. Counting needs just the site.
        if self.report == Report::Labels
            || self.report == Report::Broken
                && (!definition.active || definition.origin == Origin::Ert)
        {
            definition.location = Some(Box::new(Location {
                file: self.path(file.path),
                at: file.source.at(definition.site.inset),
                line: file.source.line(definition.site.source_node),
            }));
        }
        let choices = self.keys.entry(definition.key.clone()).or_default();
        let index = self.definitions.len();
        if !definition.active {
            choices.inactive.push(index);
        } else if definition.origin == Origin::Ert {
            choices.ert.push(index);
        } else {
            choices.active.push(index);
        }
        self.definitions.push(definition);
    }

    fn reference(&mut self, mut reference: Reference) {
        if !reference.citation {
            reference.nth = self.nth();
            if self.report == Report::Labels
                && reference.active
                && reference.external_file.is_none()
            {
                *self.uses.entry(reference.key.clone()).or_default() += 1;
            }
        }
        self.references.push(reference);
    }

    fn walk<'f>(
        &mut self,
        file: &ScannedFile<'_, 'f>,
        nodes: &[NodeId],
        context: &mut CounterContext,
        owner: Option<CaptionOwner<'f>>,
        output: bool,
    ) {
        let source = file.source;
        let mut environment = crate::counters::Environment::default();
        for &node in nodes {
            let data = source.doc.node(node);
            let output = output && !is_non_output_inset(source.doc, node, file.branches);
            let active = output && !source.deleted(node);
            if self.report == Report::Labels
                && let NodeKind::Block { tag, args, .. } = &data.kind
                && tag == "layout"
                && active
            {
                context.appendix |= starts_appendix(source.doc, node);
                if let Some(name) = args.as_deref().map(str::trim) {
                    environment.begin(&source.layout, name, &mut context.target);
                    if source.numbers.get(&node).is_some() {
                        context.target = Some(Arc::new(layout_target(
                            source,
                            node,
                            name,
                            context.appendix,
                        )));
                    }
                }
            }
            let Some(inset) = inset_args(source.doc, node) else {
                self.walk(file, &data.children, context, owner, output);
                continue;
            };
            if active {
                self.include(file, node, context);
                self.bibliography_inset(file, node, inset);
            }
            let param = |key| inset_param(source.doc, node, key);
            let listing_include =
                inset == "CommandInset include" && include_is_listings(source.doc, node);
            if inset == "CommandInset label" || listing_include {
                let label = if listing_include {
                    listing_param(param("lstparams").unwrap_or(""), "label")
                } else {
                    param("name").unwrap_or("").to_owned()
                };
                if !label.is_empty() {
                    let target = if self.report != Report::Labels {
                        None
                    } else if listing_include {
                        let mut target = owner_target(
                            source,
                            CaptionOwner {
                                node,
                                kind: "listing",
                                subfloat: false,
                            },
                            None,
                        );
                        target["caption"] =
                            json!(listing_param(param("lstparams").unwrap_or(""), "caption"));
                        Some(Arc::new(target))
                    } else {
                        context.target.clone()
                    };
                    self.define(
                        file,
                        Definition {
                            site: Site::native(node),
                            nth: None,
                            key: label,
                            location: None,
                            origin: Origin::Native,
                            active,
                            row: None,
                            target,
                        },
                    );
                }
            } else if file.report
                && (inset == "CommandInset ref"
                    || inset == "CommandInset citation" && self.bibliographies.is_some())
            {
                let citation = inset == "CommandInset citation";
                let keys = param(if citation { "key" } else { "reference" }).unwrap_or("");
                let external = if citation {
                    HashMap::new()
                } else {
                    external_references(param("filenames").unwrap_or_default())
                };
                for key in split_keys(keys) {
                    self.reference(Reference {
                        site: Site::native(node),
                        nth: 0,
                        key: key.to_owned(),
                        command: param("LatexCommand")
                            .unwrap_or(if citation { "cite" } else { "ref" })
                            .to_owned(),
                        origin: Origin::Native,
                        active,
                        citation,
                        external_file: external.get(key).map(|&file| Box::from(file)),
                    });
                }
            } else if inset == "Formula" || inset.starts_with("Formula ") || inset == "ERT" {
                self.collect_tex(file, node, inset == "ERT", active);
                continue;
            }

            if self.report != Report::Labels {
                self.walk(file, &data.children, context, None, output);
                continue;
            }
            let longtable = inset == "Tabular" && is_longtable(source.doc, node);
            let caption_owner = float_kind(inset).or_else(|| {
                if inset == "listings" || inset.starts_with("listings ") {
                    Some("listing")
                } else if longtable {
                    Some("table")
                } else {
                    None
                }
            });
            let owner = caption_owner
                .map(|kind| CaptionOwner {
                    node,
                    kind,
                    subfloat: float_kind(inset).is_some()
                        && owner.is_some_and(|outer| outer.kind == kind),
                })
                .or(owner);
            let caption = inset == "Caption" || inset.starts_with("Caption ");
            let local_counter = (inset == "Foot" || inset.starts_with("Flex "))
                && source.numbers.get(&node).is_some();
            if longtable
                && active
                && let Some(owner) = owner
            {
                context.target = Some(Arc::new(owner_target(source, owner, None)));
            }
            if !active || caption || caption_owner.is_some() && !longtable || local_counter {
                let mut nested = context.clone();
                if caption && let Some(owner) = owner {
                    nested.target = Some(Arc::new(owner_target(source, owner, Some(node))));
                } else if local_counter {
                    let name = if inset == "Foot" {
                        "Footnote"
                    } else {
                        inset.strip_prefix("Flex ").unwrap_or(inset)
                    };
                    let mut target = json!({"target_kind": "other", "caption": ""});
                    source.add_number(node, &mut target);
                    name_target(&mut target, name);
                    nested.target = Some(Arc::new(target));
                }
                self.walk(file, &data.children, &mut nested, owner, output);
            } else {
                self.walk(file, &data.children, context, owner, output);
            }
        }
        environment.end(&mut context.target);
    }

    fn include(&mut self, file: &ScannedFile<'_, '_>, node: NodeId, context: &mut CounterContext) {
        match file.source.numbers.include_source(node) {
            Some(NumberedInclude::Numbered {
                numbers,
                source:
                    Some(IncludedDocument {
                        path,
                        source: revision,
                    }),
            }) => {
                self.scan(path);
                let doc = &revision.doc;
                let branches = &revision.branches;
                let source = Source::with_numbers(
                    doc,
                    Arc::clone(&file.source.layout),
                    Arc::clone(numbers),
                    file.source.needs_master,
                    Some(branches),
                    file.source.source_lines,
                );
                let child = ScannedFile {
                    source: &source,
                    path,
                    branches,
                    report: false,
                };
                self.walk(&child, &revision.body, context, None, true);
            }
            Some(NumberedInclude::Unscanned { path, kind, reason }) => self.gap(path, kind, reason),
            _ => {}
        }
    }

    fn collect_tex(&mut self, file: &ScannedFile<'_, '_>, node: NodeId, ert: bool, active: bool) {
        let doc = file.source.doc;
        let mut hits = Vec::new();
        if ert {
            let projection = project_ert(doc, node);
            let sources: Vec<_> = projection
                .runs
                .iter()
                .flat_map(|run| run.sources.iter())
                .collect();
            let offsets: Vec<_> = projection
                .text
                .char_indices()
                .map(|(index, _)| index)
                .collect();
            for command in literal_commands(&projection.text) {
                let character = offsets.partition_point(|offset| *offset < command.offset);
                let source_node = sources
                    .iter()
                    .find(|slice| slice.chars.contains(&character))
                    .map_or(node, |slice| slice.node);
                for key in command.keys() {
                    hits.push(TexHit {
                        site: Site {
                            inset: node,
                            source_node,
                            offset: command.offset,
                        },
                        key: key.to_owned(),
                        name: command.name.to_owned(),
                        row: None,
                        target: None,
                    });
                }
            }
        } else {
            let (text, spans) = formula_source_parts(doc, node, true);
            let plan = plan_formula_lines(&text);
            for (index, line) in plan.lines.iter().enumerate() {
                let target =
                    (self.report == Report::Labels && !line.labels.is_empty()).then(|| {
                        let mut target = file.source.equation_number(node, index, line);
                        target["target_kind"] = json!("equation");
                        target["caption"] = json!("");
                        let display = if let Some(number) =
                            target["number"].as_str().filter(|value| !value.is_empty())
                        {
                            if line.tag.as_ref().is_some_and(|tag| tag.star) {
                                number.to_owned()
                            } else {
                                format!("({number})")
                            }
                        } else {
                            String::new()
                        };
                        target["display"] = json!(display);
                        Arc::new(target)
                    });
                for command in literal_commands(line.tex)
                    .filter(|command| matches!(command.name, "label" | "ref" | "eqref"))
                {
                    let offset = line.offset + command.offset;
                    let source_node = formula_source_node_at(&spans, offset).unwrap_or(node);
                    for key in command.keys() {
                        hits.push(TexHit {
                            site: Site {
                                inset: node,
                                source_node,
                                offset,
                            },
                            key: key.to_owned(),
                            name: command.name.to_owned(),
                            row: Some(index + 1),
                            target: target.clone(),
                        });
                    }
                }
            }
        }
        hits.sort_by_key(|hit| hit.site.offset);
        let origin = if ert { Origin::Ert } else { Origin::Formula };
        for hit in hits {
            if hit.name == "label" {
                self.define(
                    file,
                    Definition {
                        site: hit.site,
                        nth: None,
                        key: hit.key,
                        location: None,
                        origin,
                        active,
                        row: hit.row,
                        target: hit.target,
                    },
                );
            } else if file.report {
                self.reference(Reference {
                    site: hit.site,
                    nth: 0,
                    key: hit.key,
                    command: hit.name,
                    origin,
                    active,
                    citation: false,
                    external_file: None,
                });
            }
        }
    }

    fn bibliography_inset(&mut self, file: &ScannedFile<'_, '_>, node: NodeId, inset: &str) {
        let Some(paths) = &mut self.bibliographies else {
            return;
        };
        let doc = file.source.doc;
        match inset {
            "CommandInset bibitem" => {
                if let Some(key) = inset_param(doc, node, "key") {
                    self.cite_keys.insert(key.to_owned());
                    self.bibliography_available = true;
                }
            }
            "CommandInset bibtex" => {
                let dirs = file.path.parent().into_iter().chain(self.file.parent());
                for name in bibliography_filenames(
                    inset_param(doc, node, "bibfiles").unwrap_or(""),
                    |name| resolve_document_asset(name, dirs.clone()).is_file(),
                ) {
                    let path = resolve_document_asset(&name, dirs.clone());
                    if !paths.contains(&path) {
                        paths.push(path);
                    }
                }
            }
            _ => {}
        }
    }

    fn check_bibliographies(&mut self) {
        for path in self.bibliographies.take().unwrap_or_default() {
            match read_text_file(&path) {
                Ok(text) => {
                    self.bibliography_available = true;
                    let complete = scan_bib_keys(&text, |key| {
                        self.cite_keys.insert(key.to_owned());
                    });
                    if complete {
                        self.scan(&path);
                    } else {
                        self.gap(&path, "bibliography", "parse_error");
                    }
                }
                Err(error) => self.gap(
                    &path,
                    "bibliography",
                    if error.is_not_found() {
                        "missing"
                    } else {
                        "unreadable"
                    },
                ),
            }
        }
    }

    fn use_count(&self, key: &str) -> usize {
        self.uses.get(key).copied().unwrap_or(0)
    }

    fn resolved(&self, key: &str) -> Option<usize> {
        self.keys.get(key)?.active.first().copied()
    }

    fn issue(&self, reference: &Reference) -> Option<Status> {
        if !reference.active {
            return None;
        }
        if reference.external_file.is_some() {
            // This document's definitions cannot confirm another file's key.
            return Some(Status::Unverified);
        }
        let complete = if reference.citation {
            if self.cite_keys.contains(&reference.key)
                || reference.command == "nocite" && reference.key == "*"
            {
                return None;
            }
            self.citations_complete && self.bibliography_available
        } else {
            if self.resolved(&reference.key).is_some() {
                return None;
            }
            self.labels_complete
                && reference.origin != Origin::Ert
                && self
                    .keys
                    .get(&reference.key)
                    .is_none_or(|key| key.ert.is_empty())
        };
        Some(if complete {
            Status::Missing
        } else {
            Status::Unverified
        })
    }

    pub(super) fn count(&self, list: &str, eligible: &impl Fn(NodeId) -> bool) -> usize {
        if list == BROKEN_REFS {
            self.references
                .iter()
                .filter(|reference| {
                    reference.site.eligible(eligible) && self.issue(reference).is_some()
                })
                .count()
        } else {
            let definitions = self
                .definitions
                .iter()
                .filter(|definition| definition.nth.is_some() && definition.site.eligible(eligible))
                .count();
            definitions
                + self
                    .references
                    .iter()
                    .filter(|reference| !reference.citation && reference.site.eligible(eligible))
                    .count()
        }
    }

    pub(super) fn labels(
        &self,
        selector: Option<&str>,
        pick: &Selection<'_>,
        eligible: &impl Fn(NodeId) -> bool,
    ) -> impl serde::Serialize {
        #[derive(serde::Serialize)]
        struct Labels<'a> {
            list: &'a str,
            name: std::borrow::Cow<'a, str>,
            labels: Vec<Value>,
            references: Vec<Value>,
            duplicates: Vec<Value>,
            missing: Vec<Value>,
            unverified: Vec<Value>,
            unused: Vec<&'a str>,
            coverage: Value,
        }
        let mut labels = Vec::new();
        let mut shown = HashMap::new();
        let mut visible_keys = Vec::new();
        let mut unused_keys = HashSet::new();
        let unused: Vec<_> = self
            .definitions
            .iter()
            .filter_map(|definition| {
                let unused = definition.nth.is_some()
                    && definition.active
                    && definition.origin != Origin::Ert
                    && self.use_count(&definition.key) == 0
                    && unused_keys.insert(definition.key.as_str());
                unused.then_some(definition.key.as_str())
            })
            .collect();
        for (index, definition) in self.definitions.iter().enumerate() {
            let Some(nth) = definition.nth else { continue };
            if !definition.site.eligible(eligible) {
                continue;
            }
            let chosen = self.resolved(&definition.key) == Some(index);
            let count = chosen.then(|| self.use_count(&definition.key));
            let mut value = definition.value(count);
            value
                .as_object_mut()
                .expect("label definition")
                .remove("file");
            value["nth"] = json!(nth);
            value["key"] = json!(definition.key);
            value["active"] = json!(definition.active);
            if pick.matches_value(nth, &value) {
                visible_keys.push(definition.key.as_str());
                value["references"] = json!([]);
                shown.insert(index, labels.len());
                labels.push(value);
            }
        }

        let mut excerpts = Excerpts::new(self.source);
        let mut references = Vec::new();
        let mut missing = Vec::new();
        let mut unverified = Vec::new();
        for reference in self
            .references
            .iter()
            .filter(|r| !r.citation && r.site.eligible(eligible))
        {
            let target = if reference.external_file.is_some() {
                None
            } else {
                self.resolved(&reference.key)
            };
            let group = target.and_then(|index| shown.get(&index).copied());
            let mut value = excerpts.reference(reference, reference.nth);
            if let Some(group) = group {
                value.as_object_mut().expect("reference").remove("key");
                labels[group]["references"]
                    .as_array_mut()
                    .expect("references array")
                    .push(value);
                continue;
            }
            if let Some(index) = target {
                value["target"] =
                    self.definitions[index].value(Some(self.use_count(&reference.key)));
            }
            if !pick.matches_value(reference.nth, &value) {
                continue;
            }
            visible_keys.push(reference.key.as_str());
            match self.issue(reference) {
                Some(status) => {
                    self.attach_evidence(reference, &mut value);
                    match status {
                        Status::Missing => missing.push(value),
                        Status::Unverified => unverified.push(value),
                    }
                }
                None => references.push(value),
            }
        }

        let mut duplicates = Vec::new();
        let mut seen = HashSet::new();
        for key in visible_keys.into_iter().filter(|&key| seen.insert(key)) {
            if let Some(choices) = self.keys.get(key)
                && choices.active.len() > 1
            {
                let definitions: Vec<_> = choices
                    .active
                    .iter()
                    .map(|&index| self.definitions[index].location())
                    .collect();
                duplicates.push(json!({"key": key, "definitions": definitions}));
            }
        }
        Labels {
            list: LABEL,
            name: self.source.list_name(LABEL),
            labels,
            references,
            duplicates,
            missing,
            unverified,
            unused,
            coverage: self.coverage(selector),
        }
    }

    pub(super) fn broken_refs(
        &self,
        selector: Option<&str>,
        pick: &Selection<'_>,
        eligible: &impl Fn(NodeId) -> bool,
    ) -> impl serde::Serialize {
        let items = Sequence(move || {
            let mut excerpts = Excerpts::new(self.source);
            self.references
                .iter()
                .filter_map(|reference| self.issue(reference).map(|status| (reference, status)))
                .enumerate()
                .filter_map(move |(index, (reference, status))| {
                    let nth = index + 1;
                    if pick.nth.is_some_and(|wanted| wanted != nth)
                        || !reference.site.eligible(eligible)
                    {
                        return None;
                    }
                    let mut value = excerpts.reference(reference, nth);
                    value["kind"] = json!(if reference.citation {
                        "citation"
                    } else {
                        "reference"
                    });
                    value["status"] = json!(status.name());
                    self.attach_evidence(reference, &mut value);
                    pick.matches_value(nth, &value).then_some(value)
                })
        });
        OutlineList {
            list: BROKEN_REFS,
            name: self.source.list_name(BROKEN_REFS),
            items,
            coverage: Some(self.coverage(selector)),
        }
    }

    fn attach_evidence(&self, reference: &Reference, value: &mut Value) {
        if reference.citation || reference.external_file.is_some() {
            return;
        }
        if let Some(choices) = self.keys.get(&reference.key) {
            for (field, definitions) in [
                ("inactive_definitions", &choices.inactive),
                ("ert_definitions", &choices.ert),
            ] {
                if !definitions.is_empty() {
                    value[field] = json!(
                        definitions
                            .iter()
                            .map(|&index| self.definitions[index].location())
                            .collect::<Vec<_>>()
                    );
                }
            }
        }
    }
}

struct TexHit {
    site: Site,
    key: String,
    name: String,
    row: Option<usize>,
    target: Option<Arc<Value>>,
}

fn empty_target() -> Value {
    json!({"target_kind": "other", "number": "", "display": "", "caption": ""})
}

fn layout_target(source: &Source<'_>, node: NodeId, name: &str, appendix: bool) -> Value {
    let (kind, label) = if let Some(&level) = source.levels.get(name) {
        let top = source
            .levels
            .values()
            .copied()
            .filter(|&level| level >= 0)
            .min();
        if appendix && Some(level) == top {
            ("appendix", "Appendix")
        } else {
            ("section", name)
        }
    } else if source.layout.is_enumeration(name) {
        ("other", "Item")
    } else {
        ("other", name)
    };
    let title = source
        .short_title(node, source.layout.styles.get(name))
        .unwrap_or(node);
    let mut target = json!({"target_kind": kind, "caption": source.title(title)});
    source.add_number(node, &mut target);
    name_target(&mut target, label);
    target
}

fn owner_target(source: &Source<'_>, owner: CaptionOwner<'_>, caption: Option<NodeId>) -> Value {
    let kind = match owner.kind {
        "figure" if owner.subfloat => "subfigure",
        "figure" | "table" | "listing" => owner.kind,
        _ => "float",
    };
    let title = caption.map_or_else(
        || source.caption(owner.node),
        |node| source.caption_title(node),
    );
    let mut target = json!({"target_kind": kind, "caption": title});
    let numbered_at = caption
        .filter(|node| source.numbers.get(node).is_some())
        .unwrap_or(owner.node);
    source.write_number(numbered_at, &mut target, true);
    let name = source
        .layout
        .floats
        .get(owner.kind)
        .and_then(|float| float.gui_name.as_deref());
    let fallback = owner
        .kind
        .chars()
        .take(1)
        .flat_map(char::to_uppercase)
        .collect::<String>()
        + owner
            .kind
            .get(
                owner
                    .kind
                    .char_indices()
                    .nth(1)
                    .map_or(owner.kind.len(), |(index, _)| index)..,
            )
            .unwrap_or("");
    name_target(&mut target, name.unwrap_or(&fallback));
    target
}

fn name_target(target: &mut Value, name: &str) {
    let display = target["number"]
        .as_str()
        .filter(|number| !number.is_empty())
        .map_or_else(String::new, |number| format!("{name} {number}"));
    target["display"] = json!(display);
}

struct Excerpts<'a, 'doc> {
    source: &'a Source<'doc>,
    prose: Prose<'doc>,
    paragraphs: HashMap<NodeId, MarkerExcerpts>,
}

impl<'a, 'doc> Excerpts<'a, 'doc> {
    fn new(source: &'a Source<'doc>) -> Self {
        Self {
            source,
            prose: Prose::new(source.doc),
            paragraphs: HashMap::new(),
        }
    }

    fn reference(&mut self, reference: &Reference, nth: usize) -> Value {
        let node = reference.site.inset;
        let mut value = with_line(
            json!({
                "nth": nth,
                "key": reference.key,
                "cmd": reference.command,
                "source": reference.origin.name(),
                "active": reference.active,
                "at": self.source.at(node),
            }),
            self.source.line(reference.site.source_node),
        );
        if let Some(file) = &reference.external_file {
            value["external_file"] = json!(file);
        }
        let Some(host) = self.source.addresses.ancestors(node).find(|&id| {
            matches!(&self.source.doc.node(id).kind, NodeKind::Block { tag, .. } if tag == "layout")
        }) else { return value };
        value["host_at"] = json!(self.source.at(host));
        let Some(state) = self.source.traversal.get(&host) else {
            return value;
        };
        let paragraph = self
            .paragraphs
            .entry(host)
            .or_insert_with(|| MarkerExcerpts::new(self.prose.project(host, state)));
        if let Some(excerpt) = paragraph.excerpt(node, 200) {
            value["excerpt"] = Value::String(excerpt.text);
            value["start"] = json!(excerpt.start);
            value["end"] = json!(excerpt.end);
        }
        value
    }
}
