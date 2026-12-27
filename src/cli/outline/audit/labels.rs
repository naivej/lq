//! Keep the saved order and grouping as references into the inventory.
//! Even a label with thousands of uses needs just one JSON row at a time.

use super::{Audit, Definition, Excerpts, Reference, Selection, Status};
use crate::ast::NodeId;
use crate::cli::common::{Sequence, print_json};
use crate::cli::outline::{LABEL, WithItems};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

#[derive(Serialize)]
struct Labels<'a, L, R> {
    list: &'static str,
    name: std::borrow::Cow<'a, str>,
    labels: L,
    references: R,
    duplicates: Vec<Value>,
    missing: R,
    unverified: R,
    unused: Vec<&'a str>,
    coverage: Value,
}

/// Labels search the displayed number, caption and key in that order.
/// Reuse the shared part for consecutive labels of one counter. Only a
/// pattern containing a space can span the boundary before the key.
fn definition_filter<'d>(pick: &Selection<'_>) -> impl FnMut(&'d Definition) -> bool {
    let mut previous: Option<&'d Value> = None;
    let mut prefix_matches = false;
    let mut tail = String::new();
    move |definition| {
        let target = definition.target.as_deref().unwrap_or(&Value::Null);
        let number = target["number"].as_str().unwrap_or("");
        if pick.number.is_some_and(|wanted| wanted != number) {
            return false;
        }
        let Some(pattern) = pick.filter.as_deref() else {
            return true;
        };
        if !previous.is_some_and(|last| std::ptr::eq(last, target)) {
            previous = Some(target);
            let caption = target["caption"].as_str().unwrap_or("");
            let prefix = [number, caption]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" ")
                .to_lowercase();
            prefix_matches = prefix.contains(pattern);
            tail.clear();
            if !prefix_matches && !prefix.is_empty() && pattern.contains(' ') {
                let start = prefix.ceil_char_boundary(prefix.len().saturating_sub(pattern.len()));
                tail.push_str(&prefix[start..]);
                tail.push(' ');
            }
        }
        if prefix_matches {
            return true;
        }
        let key = definition.key.to_lowercase();
        if tail.is_empty() {
            return key.contains(pattern);
        }
        let length = tail.len();
        tail.push_str(&key);
        let found = tail.contains(pattern);
        tail.truncate(length);
        found
    }
}

struct Group<'a> {
    definition: &'a Definition,
    nth: usize,
    count: Option<usize>,
    uses: Vec<&'a Reference>,
}

impl Group<'_> {
    fn fields(&self) -> Value {
        let mut value = self.definition.value(self.count);
        value
            .as_object_mut()
            .expect("label definition")
            .remove("file");
        value["nth"] = json!(self.nth);
        value["key"] = json!(self.definition.key);
        value["active"] = json!(self.definition.active);
        value
    }
}

struct Standalone<'a> {
    reference: &'a Reference,
    target: Option<&'a Definition>,
    issue: Option<Status>,
}

fn rows<'a>(
    rows: &'a [Standalone<'_>],
    audit: &'a Audit<'_, '_>,
    excerpts: &'a Excerpts<'_, '_>,
) -> impl Serialize + 'a {
    Sequence(move || {
        rows.iter().map(|row| {
            let reference = row.reference;
            let mut value = excerpts.reference(reference, reference.nth);
            if let Some(target) = row.target {
                value.target = Some(target.value(Some(audit.use_count(&reference.key))));
            }
            if row.issue.is_some() {
                audit.attach_evidence(reference, &mut value);
            }
            value
        })
    })
}

impl Audit<'_, '_> {
    pub(in crate::cli::outline) fn print_labels(
        &self,
        selector: Option<&str>,
        pick: &Selection<'_>,
        eligible: &impl Fn(NodeId) -> bool,
    ) {
        let mut groups = Vec::new();
        let mut shown = HashMap::new();
        let mut unused_keys = HashSet::new();
        let unused = self
            .definitions
            .iter()
            .filter_map(|definition| {
                let unused = definition.nth.is_some()
                    && definition.active
                    && definition.origin != super::Origin::Ert
                    && self.use_count(&definition.key) == 0
                    && unused_keys.insert(definition.key.as_str());
                unused.then_some(definition.key.as_str())
            })
            .collect();
        let mut duplicates = Vec::new();
        let mut seen = HashSet::new();
        let mut note_key = |key: &str| {
            if let Some(choices) = self.keys.get(key)
                && choices.active.len() > 1
                && seen.insert(key.to_owned())
            {
                let definitions: Vec<_> = choices
                    .active
                    .iter()
                    .map(|&index| self.definitions[index].location())
                    .collect();
                duplicates.push(json!({"key": key, "definitions": definitions}));
            }
        };

        let filtered = pick.number.is_some() || pick.filter.is_some();
        let mut matches_definition = definition_filter(pick);
        for (index, definition) in self.definitions.iter().enumerate() {
            let Some(nth) = definition.nth else { continue };
            if !pick.wants_ordinal(nth) || !definition.site.eligible(eligible) {
                continue;
            }
            let chosen = self.resolved(&definition.key) == Some(index);
            let group = Group {
                definition,
                nth,
                count: chosen.then(|| self.use_count(&definition.key)),
                uses: Vec::new(),
            };
            if !filtered || matches_definition(definition) {
                note_key(&definition.key);
                shown.insert(index, groups.len());
                groups.push(group);
            }
        }

        let excerpts = Excerpts::new(self.source);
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
            // A picked label includes all its visible references. A picked
            // reference stands on its own, with the resolved target attached.
            if let Some(group) = target.and_then(|index| shown.get(&index).copied()) {
                groups[group].uses.push(reference);
                continue;
            }
            if !pick.wants_ordinal(reference.nth) {
                continue;
            }
            let row = Standalone {
                reference,
                target: target.map(|index| &self.definitions[index]),
                issue: self.issue(reference),
            };
            if filtered
                && !excerpts
                    .reference(reference, reference.nth)
                    .matches(pick, row.target)
            {
                continue;
            }
            note_key(&reference.key);
            match row.issue {
                Some(Status::Missing) => missing.push(row),
                Some(Status::Unverified) => unverified.push(row),
                None => references.push(row),
            }
        }

        let labels = Sequence(|| {
            groups.iter().map(|group| WithItems {
                fields: group.fields(),
                name: "references",
                items: Sequence(|| {
                    group.uses.iter().map(|reference| {
                        let mut value = excerpts.reference(reference, reference.nth);
                        value.key = None;
                        value
                    })
                }),
            })
        });
        print_json(Labels {
            list: LABEL,
            name: self.source.list_name(LABEL),
            labels,
            references: rows(&references, self, &excerpts),
            duplicates,
            missing: rows(&missing, self, &excerpts),
            unverified: rows(&unverified, self, &excerpts),
            unused,
            coverage: self.coverage(selector),
        });
    }
}
