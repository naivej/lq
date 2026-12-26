//! Resolve a document's counter names and label templates once. Every
//! occurrence of an included file advances the same series as its parent.
use super::{CounterFormats, CounterLayout, alphabetic, foot_symbol, roman};
use std::collections::HashMap;
use std::fmt::Write;
use std::sync::Arc;

type Id = usize;

pub(super) struct Series {
    ids: HashMap<String, Id>,
    counters: Vec<Counter>,
    paragraph_labels: HashMap<String, Option<Template>>,
    appendix: bool,
    appendix_counter: Option<Id>,
}

struct Counter {
    value: u32,
    parent: Option<Id>,
    children: Vec<Id>,
    linked: Option<Id>,
    label: Template,
    appendix: Option<Template>,
    formats: Option<Arc<CounterFormats>>,
}

impl Series {
    pub fn new(
        definitions: HashMap<String, CounterLayout>,
        appendix: &str,
        reference_names: bool,
    ) -> Self {
        let definitions: Vec<_> = definitions.into_iter().collect();
        let ids: HashMap<_, _> = definitions
            .iter()
            .enumerate()
            .map(|(id, (name, _))| (name.clone(), id))
            .collect();
        let mut counters = Vec::with_capacity(ids.len());
        for (id, (name, rule)) in definitions.iter().enumerate() {
            let parent = counter_name(&rule.within);
            let label = Template::counter(&ids, id, parent, rule.label.as_deref());
            let appendix = match rule.appendix_label.as_deref() {
                Some(other) if Some(other) != rule.label.as_deref() => {
                    Some(Template::counter(&ids, id, parent, Some(other)))
                }
                None if name == appendix && matches!(appendix, "section" | "chapter") => {
                    Some(Template(vec![Part::UpperAlpha(id)]))
                }
                _ => None,
            };
            counters.push(Counter {
                value: 0,
                parent: parent.and_then(|p| ids.get(p).copied()),
                children: Vec::new(),
                linked: counter_name(&rule.step_other).and_then(|n| ids.get(n).copied()),
                label,
                appendix,
                formats: if reference_names {
                    reference_templates(name, rule)
                } else {
                    None
                },
            });
        }
        for id in 0..counters.len() {
            if let Some(parent) = counters[id].parent {
                counters[parent].children.push(id);
            }
        }
        Self {
            appendix_counter: ids.get(appendix).copied(),
            ids,
            counters,
            paragraph_labels: HashMap::new(),
            appendix: false,
        }
    }

    pub fn start_appendix(&mut self) {
        if !self.appendix {
            self.appendix = true;
            if let Some(id) = self.appendix_counter {
                self.counters[id].value = 0;
                self.reset_children(id);
            }
        }
    }

    // Evaluate counter expressions while their local values are current.
    // Static templates such as "Section|Sections ##" stay shared.
    pub fn reference_formats(&mut self, name: &str) -> Option<Arc<CounterFormats>> {
        let mut formats = self.counters[*self.ids.get(name)?].formats.clone()?;
        if formats.pretty.contains('\\') || formats.by_prefix.values().any(|s| s.contains('\\')) {
            let local = Arc::make_mut(&mut formats);
            for s in std::iter::once(&mut local.pretty).chain(local.by_prefix.values_mut()) {
                if s.contains('\\') {
                    *s = self.paragraph_label(s).unwrap_or_default();
                }
            }
        }
        Some(formats)
    }

    pub fn reset(&mut self, name: &str) {
        if let Some(&id) = self.ids.get(name) {
            self.counters[id].value = 0;
        }
    }

    pub fn step_parent(&mut self, name: &str) {
        if let Some(&id) = self.ids.get(name)
            && let Some(parent) = self.counters[id].parent
        {
            let _ = self.advance(parent);
        }
    }

    pub fn next(&mut self, name: &str, advance: bool) -> Option<String> {
        let id = *self.ids.get(name)?;
        if advance {
            self.advance(id)?;
        } else {
            // A provisional number on a deleted object must not reset
            // children or change the next visible object's number.
            self.counters[id].value += 1;
        }
        let label = self.label(id).render(self);
        if !advance {
            self.counters[id].value -= 1;
        }
        label
    }

    pub fn paragraph_label(&mut self, template: &str) -> Option<String> {
        if !self.paragraph_labels.contains_key(template) {
            self.paragraph_labels
                .insert(template.to_owned(), Template::parse(&self.ids, template));
        }
        self.paragraph_labels[template].as_ref()?.render(self)
    }

    fn label(&self, id: Id) -> &Template {
        let counter = &self.counters[id];
        if self.appendix
            && let Some(label) = &counter.appendix
        {
            return label;
        }
        &counter.label
    }

    fn advance(&mut self, id: Id) -> Option<()> {
        // Counters::step increments linked counters, then resets children
        // in reverse order. Check a malformed cycle before changing values.
        let mut linked = Vec::new();
        let mut next = self.counters[id].linked;
        while let Some(other) = next {
            if other == id || linked.len() + 1 == self.counters.len() {
                return None;
            }
            linked.push(other);
            next = self.counters[other].linked;
        }
        self.counters[id].value += 1;
        for &other in &linked {
            self.counters[other].value += 1;
        }
        for other in linked.into_iter().rev() {
            self.reset_children(other);
        }
        self.reset_children(id);
        Some(())
    }

    fn reset_children(&mut self, root: Id) {
        let mut pending = self.counters[root].children.clone();
        while let Some(child) = pending.pop() {
            // With a single parent per counter, a cycle reachable from
            // this root always leads back to the root itself.
            if child != root {
                self.counters[child].value = 0;
                pending.extend_from_slice(&self.counters[child].children);
            }
        }
    }
}

// Standard class defaults also apply without installed layout files.
fn reference_templates(name: &str, rule: &CounterLayout) -> Option<Arc<CounterFormats>> {
    let mut formats = rule.formats.clone();
    if formats.pretty.is_empty() {
        formats.pretty = match name {
            "part" => "Part|Parts ##",
            "chapter" => "Chapter|Chapters ##",
            "section" | "subsection" | "subsubsection" => "Section|Sections ##",
            "paragraph" | "subparagraph" => "Paragraph|Paragraphs ##",
            "enumi" => r"Item|Items \arabic{enumi}",
            "enumii" => r"Item|Items \arabic{enumi}\alph{enumii}",
            "enumiii" => r"Item|Items \arabic{enumi}(\alph{enumii})\roman{enumiii}",
            "enumiv" => r"Item|Items \arabic{enumi}(\alph{enumii})\roman{enumiii}\Alph{enumiv}",
            "footnote" | "thanks" => r"Footnote|Footnotes \arabic{footnote}",
            _ if formats.by_prefix.is_empty() => return None,
            _ => "##",
        }
        .into();
    }
    Some(Arc::new(formats))
}

fn counter_name(value: &Option<String>) -> Option<&str> {
    value.as_deref().filter(|s| !s.is_empty() && *s != "none")
}

struct Template(Vec<Part>);

enum Part {
    Literal(String),
    Number(Id),
    Arabic(Id),
    LowerAlpha(Id),
    UpperAlpha(Id),
    Roman(Id, bool),
    Symbol(Id),
    Unknown,
}

impl Template {
    fn counter(
        ids: &HashMap<String, Id>,
        id: Id,
        parent: Option<&str>,
        format: Option<&str>,
    ) -> Self {
        if let Some(s) = format.filter(|s| !s.is_empty()) {
            return Self::parse(ids, s).unwrap_or_else(|| Self(vec![Part::Unknown]));
        }
        let mut parts = Vec::new();
        if let Some(p) = parent {
            parts.push(ids.get(p).copied().map_or(Part::Unknown, Part::Number));
            parts.push(Part::Literal(".".into()));
        }
        parts.push(Part::Arabic(id));
        Self(parts)
    }

    fn parse(ids: &HashMap<String, Id>, mut text: &str) -> Option<Self> {
        let mut parts = Vec::new();
        while let Some((literal, rest)) = text.split_once('\\') {
            if !literal.is_empty() {
                parts.push(Part::Literal(literal.to_string()));
            }
            let len = rest
                .find(|c: char| !c.is_ascii_alphabetic() && c != '@')
                .unwrap_or(rest.len());
            let (command, suffix) = rest.split_at(len);
            let (kind, name) =
                if let Some(name) = command.strip_prefix("the").filter(|n| !n.is_empty()) {
                    text = suffix;
                    ("the", name)
                } else {
                    let (name, tail) = suffix.strip_prefix('{')?.split_once('}')?;
                    text = tail;
                    (command, name)
                };
            let id = *ids.get(name)?;
            parts.push(match kind {
                "the" => Part::Number(id),
                "arabic" => Part::Arabic(id),
                "alph" => Part::LowerAlpha(id),
                "Alph" => Part::UpperAlpha(id),
                "roman" => Part::Roman(id, false),
                "Roman" => Part::Roman(id, true),
                "fnsymbol" => Part::Symbol(id),
                _ => return None,
            });
        }
        if !text.is_empty() {
            parts.push(Part::Literal(text.to_string()));
        }
        Some(Self(parts))
    }

    fn render(&self, series: &Series) -> Option<String> {
        let mut label = String::new();
        // A local layout can refer back to its own label, or expand the
        // same sub-label exponentially. Limit both depth and total work.
        self.write(series, &mut label, 64, &mut 4096)?;
        Some(label)
    }

    fn write(
        &self,
        series: &Series,
        out: &mut String,
        depth: usize,
        budget: &mut usize,
    ) -> Option<()> {
        if depth == 0 {
            return None;
        }
        let value = |id: Id| series.counters[id].value;
        for part in &self.0 {
            *budget = budget.checked_sub(1)?;
            match *part {
                Part::Unknown => return None,
                Part::Literal(ref s) => out.push_str(s),
                Part::Number(id) => series.label(id).write(series, out, depth - 1, budget)?,
                Part::Arabic(id) => write!(out, "{}", value(id)).ok()?,
                Part::LowerAlpha(id) => out.push_str(&alphabetic(value(id), false)),
                Part::UpperAlpha(id) => out.push_str(&alphabetic(value(id), true)),
                Part::Roman(id, uppercase) => {
                    let mut n = roman(value(id));
                    if !uppercase {
                        n.make_ascii_lowercase();
                    }
                    out.push_str(&n);
                }
                Part::Symbol(id) => out.push_str(foot_symbol(value(id))),
            }
            if out.len() > super::MAX_LABEL_BYTES {
                return None;
            }
        }
        Some(())
    }
}
