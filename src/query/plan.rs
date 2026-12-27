//! Prepare nested conditions once per selector, before visiting any nodes.
//! The public syntax tree keeps raw arguments for diagnostics and callers.
use super::contains::Contains;
use super::{
    NonOutputScope, PropertyArg, PseudoName, QueryError, Selector, SelectorPart, TextRegion,
    group_non_output_scope, parse_change_arg, parse_property_arg, parse_selector_part,
    unquote_once,
};
use crate::ast::Document;
use crate::traversal::TraversalIndex;
use std::borrow::Cow;

pub(super) struct Plan<'a> {
    pub groups: Vec<Group<'a>>,
    needs: Needs,
}

pub(super) struct Group<'a> {
    pub parts: Vec<Part<'a>>,
    pub scope: NonOutputScope<'a>,
}

pub(super) struct Part<'a> {
    pub syntax: Cow<'a, SelectorPart>,
    pub tests: Vec<Test>,
    /// Positional operations retain their order in syntax.pseudos.
    pub relations: Vec<Part<'static>>,
    pub uses_state: bool,
    pub contains: bool,
}

pub(super) enum Test {
    Contains(Contains),
    Not(Box<Part<'static>>),
    Change(TextRegion),
    Property(PropertyArg),
    Note(Option<String>),
}

#[derive(Default)]
struct Needs {
    changes: bool,
    properties: Vec<String>,
}

impl<'a> Plan<'a> {
    pub fn new(groups: &'a Selector) -> Result<Self, QueryError> {
        let mut needs = Needs::default();
        let mut compiled = Vec::with_capacity(groups.len());
        for group in groups {
            let parts = group
                .iter()
                .map(|part| needs.prepare(Cow::Borrowed(part)))
                .collect::<Result<_, _>>()?;
            compiled.push(Group {
                parts,
                scope: group_non_output_scope(group),
            });
        }
        Ok(Self {
            groups: compiled,
            needs,
        })
    }

    pub fn read_states(&self, doc: &Document) -> TraversalIndex {
        if !self.needs.properties.is_empty() {
            TraversalIndex::filtered(doc, &self.needs.properties, false)
        } else if self.needs.changes {
            TraversalIndex::regions(doc)
        } else {
            TraversalIndex::default()
        }
    }

    pub fn edit_states(&self, doc: &Document, changes: bool) -> TraversalIndex {
        if !self.needs.properties.is_empty() {
            TraversalIndex::filtered(doc, &self.needs.properties, true)
        } else if self.needs.changes
            || (changes && doc.source_features().is_none_or(|f| f.change_markers))
        {
            // An explicit :change(current) still needs to distinguish
            // paragraph prose from text outside the work area.
            TraversalIndex::changes(doc)
        } else {
            TraversalIndex::default()
        }
    }
}

impl Needs {
    fn prepare<'a>(&mut self, syntax: Cow<'a, SelectorPart>) -> Result<Part<'a>, QueryError> {
        let mut tests = Vec::new();
        let mut relations = Vec::new();
        let mut uses_state = false;
        let mut contains = false;
        for pseudo in &syntax.pseudos {
            let arg = pseudo.arg_raw.as_deref().unwrap_or_default();
            tests.push(match pseudo.name {
                PseudoName::Property => {
                    let prop = parse_property_arg(arg)?;
                    if !self.properties.contains(&prop.key) {
                        self.properties.push(prop.key.clone());
                    }
                    uses_state = true;
                    Test::Property(prop)
                }
                PseudoName::Change => {
                    self.changes = true;
                    uses_state = true;
                    Test::Change(parse_change_arg(arg)?.as_region())
                }
                PseudoName::Contains => {
                    self.changes = true;
                    contains = true;
                    Test::Contains(Contains::new(unquote_once(arg)))
                }
                PseudoName::Note => Test::Note(pseudo.arg_raw.as_deref().map(unquote_once)),
                PseudoName::Not => Test::Not(Box::new(
                    self.prepare(Cow::Owned(parse_selector_part(arg, true)?))?,
                )),
                PseudoName::Until | PseudoName::Adjacent => {
                    relations.push(self.prepare(Cow::Owned(parse_selector_part(arg, true)?))?);
                    continue;
                }
                PseudoName::First | PseudoName::Last | PseudoName::NthMatch => continue,
            });
        }
        Ok(Part {
            syntax,
            tests,
            relations,
            uses_state,
            contains,
        })
    }
}
