//! Selection and parent links in saved file order.

use super::{CliError, Entry, ParsedArgs, TOC};
use serde_json::Value;

#[derive(Default)]
pub(super) struct Selection<'a> {
    pub(super) nth: Option<usize>,
    pub(super) number: Option<&'a str>,
    pub(super) depth: Option<i32>,
    pub(super) filter: Option<String>,
}

impl<'a> Selection<'a> {
    pub(super) fn parse(flags: &'a ParsedArgs, list: &str) -> Result<Self, CliError> {
        let nth = flags.str("nth").map(|raw| {
            raw.trim().parse::<usize>().ok().filter(|&n| n > 0).ok_or_else(|| {
                CliError::new(
                    "INVALID_FLAG",
                    format!("--nth must be a positive integer. Run 'lq outline FILE {list}' to see positions."),
                )
            })
        }).transpose()?;
        let number = flags.str("number");
        if number == Some("") {
            return Err(CliError::new(
                "INVALID_FLAG",
                "--number requires a displayed number. Use --nth for unnumbered entries.",
            ));
        }
        let depth = flags
            .str("depth")
            .map(|raw| {
                if list != TOC {
                    return Err(CliError::new(
                        "INVALID_FLAG",
                        "--depth applies only to the tableofcontents list.",
                    ));
                }
                raw.trim().parse::<i32>().map_err(|error| {
                    use std::num::IntErrorKind;
                    let message = match error.kind() {
                        IntErrorKind::PosOverflow | IntErrorKind::NegOverflow => {
                            "--depth is out of range. Use a signed 32-bit integer."
                        }
                        _ => "--depth must be an integer (Part=-1, Chapter=0, Section=1, ...).",
                    };
                    CliError::new("INVALID_FLAG", message)
                })
            })
            .transpose()?;
        Ok(Self {
            nth,
            number,
            depth,
            filter: flags.str("filter").map(str::to_lowercase),
        })
    }

    pub(super) fn accepts_level(&self, entry: &Entry) -> bool {
        self.depth
            .is_none_or(|max| entry.level.is_some_and(|level| level <= max))
    }

    pub(super) fn wants_ordinal(&self, nth: usize) -> bool {
        self.nth.is_none_or(|pick| nth == pick)
    }

    pub(super) fn matches(&self, entry: &Entry) -> bool {
        self.matches_value(entry.nth, &entry.value)
    }

    fn matches_value(&self, nth: usize, value: &Value) -> bool {
        let number = value["number"]
            .as_str()
            .or_else(|| value["target"]["number"].as_str())
            .unwrap_or("");
        self.wants_ordinal(nth)
            && self.number.is_none_or(|pick| number == pick)
            && self.filter.as_ref().is_none_or(|pattern| {
                let fields = [
                    "text", "caption", "filename", "tex", "key", "cmd", "snippet", "excerpt",
                ];
                selection_text(
                    std::iter::once(number)
                        .chain(fields.iter().filter_map(|&key| value[key].as_str()))
                        .chain(value["target"]["caption"].as_str())
                        .chain(
                            value["keys"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .filter_map(Value::as_str),
                        ),
                )
                .contains(pattern)
            })
    }

    /// Propagate container matches downward and required context upward.
    /// A later pass can then use a single parent link even through any
    /// number of hidden or out-of-scope intermediates.
    pub(super) fn arrange(
        &self,
        entries: &mut [Entry],
        eligible: &[bool],
        expand_containers: bool,
        matches: impl Fn(&Entry) -> bool,
    ) -> Vec<bool> {
        let mut include = vec![false; entries.len()];
        let mut expand = vec![false; entries.len()];
        for (index, entry) in entries.iter().enumerate() {
            let inherited = entry.parent.is_some_and(|parent| expand[parent]);
            let matched = eligible[index] && matches(entry);
            include[index] = matched || (eligible[index] && inherited);
            expand[index] = inherited || (expand_containers && entry.container && matched);
        }
        if expand_containers || self.filter.is_some() {
            for (index, entry) in entries.iter().enumerate().rev() {
                if include[index]
                    && let Some(parent) = entry.parent
                {
                    include[parent] = true;
                }
            }
        }
        for index in 0..entries.len() {
            include[index] &= eligible[index];
            if let Some(parent) = entries[index].parent
                && !include[parent]
            {
                entries[index].parent = entries[parent].parent;
            }
        }
        include
    }

    pub(super) fn project(
        &self,
        entries: &mut [Entry],
        eligible: &[bool],
        expand_container: bool,
    ) -> Vec<Value> {
        let include = self.arrange(entries, eligible, expand_container, |entry| {
            self.matches(entry)
        });
        let mut children: Vec<Vec<Value>> = vec![Vec::new(); entries.len()];
        let mut roots = Vec::new();
        for index in (0..entries.len()).rev().filter(|&i| include[i]) {
            let parent = entries[index].parent;
            let mut items = std::mem::take(&mut children[index]);
            items.reverse();
            parent
                .map_or(&mut roots, |parent| &mut children[parent])
                .push(entries[index].finish(items));
        }
        roots.reverse();
        roots
    }
}

pub(super) fn selection_text<'a>(fields: impl IntoIterator<Item = &'a str>) -> String {
    fields
        .into_iter()
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::NodeId;
    use proptest::prelude::*;

    proptest! {
        #[test]
        fn filtered_parent_links_match_explicit_ancestor_paths(
            spec in prop::collection::vec(
                (0..9usize, any::<bool>(), any::<bool>(), any::<bool>()),
                0..120,
            ),
            expand in any::<bool>(),
            filter in any::<bool>(),
        ) {
            let mut entries = Vec::new();
            let mut parents = Vec::new();
            let mut visible = Vec::new();
            for (i, &(gap, container, eligible, _)) in spec.iter().enumerate() {
                let parent = i.checked_sub(1 + gap % (i + 1));
                let mut entry = Entry::leaf(NodeId::from_index(i), Value::Null);
                entry.parent = parent;
                entry.container = container;
                entries.push(entry);
                parents.push(parent);
                visible.push(eligible);
            }
            let mut wanted = vec![false; spec.len()];
            let path = |i: usize| std::iter::successors(parents[i], |&p| parents[p]);
            for i in 0..spec.len() {
                if !visible[i] || !spec[i].3 {
                    continue;
                }
                wanted[i] = true;
                if filter || expand {
                    for p in path(i) {
                        wanted[p] |= visible[p];
                    }
                }
                if expand && spec[i].1 {
                    for j in i + 1..spec.len() {
                        if visible[j] && path(j).any(|p| p == i) {
                            wanted[j] = true;
                        }
                    }
                }
            }
            let selection = Selection {
                filter: filter.then(String::new),
                ..Selection::default()
            };
            let found = selection.arrange(&mut entries, &visible, expand, |e| spec[e.node.index()].3);
            prop_assert_eq!(&found, &wanted);
            for (i, entry) in entries.iter().enumerate() {
                prop_assert_eq!(entry.parent, path(i).find(|&p| wanted[p]));
            }
        }
    }
}
