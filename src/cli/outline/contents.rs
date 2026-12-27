//! Keep heading links until all matches are known. A heading may be
//! promoted when its parent is outside the requested scope. Its text,
//! selectors and labels can be emitted once we know where it belongs.

use super::{
    CliError, Entry, OutlineList, Selection, Source, TOC, WithItems, print_json, selection_text,
};
use crate::ast::{NodeId, Syntax};
use serde::Serialize;
use serde::ser::SerializeSeq;
use serde_json::json;
use std::collections::HashMap;

#[derive(Serialize)]
struct Heading<'a, T> {
    at: String,
    children: T,
    #[serde(skip_serializing_if = "Option::is_none")]
    label: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    labels: Option<&'a [&'a str]>,
    layout: &'a str,
    level: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    line: Option<u32>,
    nth: usize,
    number: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    number_reason: Option<&'static str>,
    text: String,
}

#[derive(Clone, Copy, Default)]
struct Links {
    child: Option<usize>,
    next: Option<usize>,
}

#[derive(Clone, Copy)]
struct Rows<'a, 'doc> {
    source: &'a Source<'doc>,
    entries: &'a [Entry],
    links: &'a [Links],
    head: Option<usize>,
}

impl Serialize for Rows<'_, '_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut rows = serializer.serialize_seq(None)?;
        for index in std::iter::successors(self.head, |&i| self.links[i].next) {
            let entry = &self.entries[index];
            let children = Self {
                head: self.links[index].child,
                ..*self
            };
            if let Some(level) = entry.level {
                let source = self.source;
                let node = entry.node;
                let labels: Vec<_> = source
                    .doc
                    .children(node)
                    .iter()
                    .filter_map(|&child| source.label(node, child))
                    .collect();
                let number = source.displayed_number(node, false);
                let layout = source.heading_name(node);
                rows.serialize_element(&Heading {
                    at: source.at(node),
                    children,
                    label: (labels.len() == 1).then(|| labels[0]),
                    labels: (labels.len() > 1).then_some(labels.as_slice()),
                    layout,
                    level,
                    line: source.line(node),
                    nth: entry.nth,
                    number: number.ok(),
                    number_reason: number.err(),
                    text: source.heading_title(node, layout),
                })?;
            } else if entry.container {
                rows.serialize_element(&WithItems {
                    fields: entry.value.clone(),
                    name: "children",
                    items: children,
                })?;
            } else {
                rows.serialize_element(&entry.value)?;
            }
        }
        rows.end()
    }
}

impl Source<'_> {
    fn heading_name(&self, node: NodeId) -> &str {
        let Syntax::Block {
            args: Some(name), ..
        } = self.doc.kind(node)
        else {
            unreachable!("heading layout")
        };
        name.trim()
    }

    fn heading_title(&self, node: NodeId, name: &str) -> String {
        let owner = self
            .short_title(node, self.layout.styles.get(name))
            .unwrap_or(node);
        self.title(owner)
    }

    fn matches_heading(&self, pick: &Selection<'_>, entry: &Entry) -> bool {
        if entry.level.is_none() {
            return pick.matches(entry);
        }
        if !pick.wants_ordinal(entry.nth) {
            return false;
        }
        if pick.number.is_none() && pick.filter.is_none() {
            return true;
        }
        let number = self.displayed_number(entry.node, false).unwrap_or("");
        pick.number.is_none_or(|n| n == number)
            && pick.filter.as_ref().is_none_or(|pattern| {
                let text = self.heading_title(entry.node, self.heading_name(entry.node));
                selection_text([number, &text]).contains(pattern)
            })
    }

    pub(super) fn print_contents(
        &self,
        pick: &Selection<'_>,
        entries: &mut [Entry],
        eligible: &[bool],
    ) -> Result<(), CliError> {
        let levels = set_heading_parents(entries, &self.addresses.visibility);
        let included = pick.arrange(entries, eligible, false, |entry| {
            self.matches_heading(pick, entry)
        });
        let mut links = vec![Links::default(); entries.len()];
        let mut head = None;
        for (index, entry) in entries.iter_mut().enumerate().rev() {
            if !included[index] {
                continue;
            }
            if entry.level.is_none() {
                // A local AddToToc can contribute an ordinary inset here.
                entry.value["nth"] = json!(entry.nth);
            }
            let siblings = entry
                .parent
                .map_or(&mut head, |parent| &mut links[parent].child);
            links[index].next = siblings.replace(index);
        }
        let result = OutlineList {
            list: TOC,
            name: self.list_name(TOC),
            items: Rows {
                source: self,
                entries,
                links: &links,
                head,
            },
            coverage: None,
        };
        // A local layout can declare arbitrarily many distinct TocLevels
        // even in a flat source. Serde nests one struct and sequence per
        // level. Reserve stack for unusual outlines before writing stdout.
        let depth = levels.max(self.doc.source_depth).min(entries.len());
        if depth <= 64 {
            print_json(result);
            return Ok(());
        }
        std::thread::scope(|scope| {
            let stack = 2 * 1024 * 1024 + depth * 16 * 1024;
            let worker=std::thread::Builder::new()
                .stack_size(stack)
                .spawn_scoped(scope,move||print_json(result))
                .map_err(|err|CliError::new("OUTLINE_ERROR",
                 format!("Could not start a writer for the nested table of contents ({err}). Close unused applications and try again.")))?;
            worker
                .join()
                .unwrap_or_else(|err| std::panic::resume_unwind(err));
            Ok(())
        })
    }
}

fn set_heading_parents(
    entries: &mut [Entry],
    visibility: &crate::text_utils::NonOutputIndex,
) -> usize {
    let mut depth = 0;
    let mut stacks = HashMap::<Option<NodeId>, Vec<(usize, i32)>>::new();
    for (index, entry) in entries.iter_mut().enumerate() {
        let stack = stacks
            .entry(visibility.enclosing(entry.node).next())
            .or_default();
        let Some(level) = entry.level else { continue };
        while stack
            .last()
            .is_some_and(|&(_, parent_level)| parent_level >= level)
        {
            stack.pop();
        }
        entry.parent = stack.last().map(|&(parent, _)| parent);
        stack.push((index, level));
        depth = depth.max(stack.len());
    }
    depth
}
