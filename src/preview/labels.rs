//! One destination per active LyX key. References can precede the label.
//! HTML spelling is a presentation choice, never the identity of a key.

use super::{ForeignInclude, LiveNavEntry, mapping::xml_id};
use crate::ast::NodeId;
use std::borrow::Cow;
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
    counter: Option<NodeId>,
    number: String,
    title: Option<Rc<str>>,
    kind: LabelKind,
}

#[derive(Clone, Copy)]
pub(super) enum Style {
    Number,
    Name,
    Formatted { caps: bool, plural: bool },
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
        counter: Option<NodeId>,
    ) {
        self.register(
            node,
            name,
            None,
            Some(Value {
                counter,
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

    pub fn text<'a>(
        &'a self,
        key: &'a str,
        style: Style,
        numbers: &crate::counters::DocumentNumbers,
    ) -> Cow<'a, str> {
        let Some(value) = self.targets.get(key).and_then(|t| t.value.as_ref()) else {
            return key.into();
        };
        let (caps, plural) = match style {
            Style::Number => return value.number.as_str().into(),
            Style::Name => {
                if let Some(title) = &value.title {
                    return title.as_ref().into();
                }
                (true, false)
            }
            Style::Formatted { caps, plural } => (caps, plural),
        };
        let Some(formats) = value
            .counter
            .and_then(|id| numbers.get(&id))
            .and_then(|n| n.reference_formats())
        else {
            return value.number.as_str().into();
        };
        let mut pattern = formats.pretty.as_str();
        if matches!(style, Style::Formatted { .. })
            && let Some((prefix, _)) = key.split_once(':')
            && let Some(specific) = formats.by_prefix.get(prefix)
        {
            pattern = specific;
        }
        if pattern.is_empty() {
            return value.number.as_str().into();
        }
        let rendered = if let Some((names, suffix)) = pattern.rsplit_once(' ')
            && let Some((one, many)) = names.split_once('|')
        {
            let word = if plural { many } else { one };
            if caps {
                format!("{word} {suffix}")
            } else {
                format!("{} {suffix}", word.to_lowercase())
            }
        } else {
            pattern.to_owned()
        };
        // Local templates can repeat the entire counter. Keep the same
        // expansion bound as the document's counter formatter.
        let slots = rendered.matches("##").count();
        let bytes = rendered.len() - 2 * slots;
        if bytes.saturating_add(slots.saturating_mul(value.number.len()))
            > crate::counters::MAX_LABEL_BYTES
        {
            return value.number.as_str().into();
        }
        rendered.replace("##", &value.number).into()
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
