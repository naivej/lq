//! Determine branch visibility before reading a branch's own parameters.
//! Files without Branch insets need no preliminary scan.
use super::{is_invisible_inset, lyx_bool, text_parameter};
use crate::ast::Syntax;
use crate::parser::{DocumentSection, ParseError, visit_document};
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub(crate) struct HiddenInsets {
    branches: HashSet<u32>,
}

impl HiddenInsets {
    /// A header declaration can precede the first occurrence by many
    /// windows. Switch to the indexed reader as soon as the header tells us.
    pub fn needs_index(text: &str) -> bool {
        text.contains("\\branch ") || Self::needs_scan(text)
    }

    fn needs_scan(text: &str) -> bool {
        text.contains("Branch ")
    }

    pub fn scan(text: &str) -> Result<Self, ParseError> {
        if !Self::needs_scan(text) {
            return Ok(Self::default());
        }
        let mut declarations = HashMap::new();
        let mut occurrences = Vec::new();
        let mut header = DocumentSection::default();
        let mut declaring = None;
        let mut parameters = None;
        visit_document(text, |depth, line, kind| {
            let in_header = header.visit(depth, kind, "header");
            if depth <= 2 {
                declaring = None;
            }
            if let Some(parent_depth) = parameters {
                let value = match kind {
                    Syntax::Property {
                        key: "inverted",
                        value,
                    } => Some(value.unwrap_or("")),
                    Syntax::Text(text) => text_parameter(text, "inverted"),
                    _ => None,
                };
                if depth != parent_depth || matches!(kind, Syntax::Block { .. }) {
                    parameters = None;
                } else if let Some(value) = value {
                    let (_, _, inverted) = occurrences.last_mut().unwrap();
                    *inverted = lyx_bool(value);
                    parameters = None;
                }
            }
            match kind {
                Syntax::Block {
                    tag: "branch",
                    args: Some(name),
                    ..
                } if depth == 2 && in_header => {
                    declaring = Some(name.trim());
                    declarations.insert(name.trim(), false);
                }
                Syntax::Property {
                    key: "selected",
                    value: Some(value),
                } if depth == 3
                    && let Some(name) = declaring
                    && lyx_bool(value) =>
                {
                    declarations.insert(name, true);
                }
                Syntax::Block {
                    tag: "inset",
                    args: Some(kind),
                    ..
                } if let Some(name) = kind.trim().strip_prefix("Branch ") => {
                    occurrences.push((line, name.trim(), false));
                    parameters = Some(depth + 1);
                }
                _ => {}
            }
        })?;
        let branches = occurrences
            .into_iter()
            .filter_map(|(line, name, inverted)| {
                let selected = declarations.get(name).copied().unwrap_or(false);
                (selected == inverted).then_some(line)
            })
            .collect();
        Ok(Self { branches })
    }

    pub fn hidden(&self, line: u32, tag: &str, args: Option<&str>) -> bool {
        tag == "inset" && (is_invisible_inset(tag, args) || self.branches.contains(&line))
    }
}
