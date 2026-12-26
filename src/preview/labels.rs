//! One destination per active LyX key. References can precede the label.
//! HTML spelling is a presentation choice, never the identity of a key.

use super::{ForeignInclude, LiveNavEntry, mapping::xml_id};
use crate::ast::NodeId;
use std::collections::{HashMap, HashSet, hash_map::Entry};
use std::rc::Rc;

#[derive(Default)]
pub(super) struct Labels {
    targets: HashMap<String, Target>,
    spellings: HashSet<Rc<str>>,
    // A raw TeX label is only a hint. Missing inputs can hide more labels.
    pub ert: HashSet<String>,
    pub incomplete: bool,
}

struct Target {
    id: Rc<str>,
    node: NodeId,
    input: Option<Rc<str>>,
    // Page references can also reach unnumbered equations and child labels.
    value: Option<Value>,
}

struct Value {
    number: String,
    title: Option<Rc<str>>,
    kind: LabelKind,
}

pub(super) enum LabelKind {
    Heading,
    Float,
    Equation,
    Other(Option<i32>),
}

impl Labels {
    pub fn new(incomplete: bool) -> Self {
        Self {
            incomplete,
            ..Self::default()
        }
    }

    pub fn define(
        &mut self,
        node: NodeId,
        name: String,
        number: String,
        kind: LabelKind,
        title: Option<Rc<str>>,
    ) {
        self.register(
            node,
            name,
            None,
            Some(Value {
                number,
                kind,
                title,
            }),
        );
    }

    pub fn page(&mut self, node: NodeId, name: String, input: Option<&ForeignInclude>) {
        self.register(node, name, input, None);
    }

    fn register(
        &mut self,
        node: NodeId,
        name: String,
        input: Option<&ForeignInclude>,
        value: Option<Value>,
    ) {
        let ordinal = self.targets.len() + 1;
        match self.targets.entry(name) {
            Entry::Vacant(entry) => {
                let preferred: Rc<str> = xml_id(entry.key()).into();
                // xml_id never contains a hyphen. Keep established IDs for
                // unambiguous keys and allocate only collisions separately.
                let id = if self.spellings.insert(preferred.clone()) {
                    preferred
                } else {
                    format!("label-{ordinal}").into()
                };
                entry.insert(Target {
                    id,
                    node,
                    input: input.map(|f| f.occurrence.clone()),
                    value,
                });
            }
            Entry::Occupied(mut entry) => {
                let target = entry.get_mut();
                if target.value.is_none() && value.is_some() {
                    target.node = node;
                    target.input = None;
                    target.value = value;
                }
            }
        }
    }

    pub fn contains(&self, key: &str) -> bool {
        self.targets.contains_key(key)
    }

    // Deleted content and private notes still have selectable tokens, but
    // cannot claim the active anchor. Node IDs are local to one document.
    pub fn at(&self, node: NodeId, key: &str, input: Option<&ForeignInclude>) -> Option<String> {
        let target = self.targets.get(key)?;
        (target.node == node && target.input.as_deref() == input.map(|f| f.occurrence.as_ref()))
            .then(|| target.id.to_string())
    }

    pub fn href(&self, key: &str) -> String {
        if let Some(target) = self.targets.get(key) {
            return target.id.to_string();
        }
        let id = xml_id(key);
        if self.spellings.contains(id.as_str()) {
            format!("missing-{id}")
        } else {
            id
        }
    }

    pub fn text<'a>(&'a self, key: &'a str, name: bool) -> &'a str {
        let Some(value) = self.targets.get(key).and_then(|t| t.value.as_ref()) else {
            return key;
        };
        if name && let Some(title) = &value.title {
            return title;
        }
        &value.number
    }

    pub fn into_rows(self) -> Vec<LiveNavEntry> {
        let mut rows: Vec<_> = self
            .targets
            .into_iter()
            .filter_map(|(name, target)| {
                let LabelKind::Other(line) = target.value?.kind else {
                    return None;
                };
                Some(LiveNavEntry {
                    kind: "label".into(),
                    number: String::new(),
                    text: String::new(),
                    id: target.id.to_string(),
                    name: Some(name),
                    line,
                    children: None,
                })
            })
            .collect();
        rows.sort_by_cached_key(|row| {
            (
                row.name.as_deref().unwrap_or_default().to_lowercase(),
                row.line,
            )
        });
        rows
    }
}
