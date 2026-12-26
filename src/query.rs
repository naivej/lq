//! Selector parse + match (Deno `query.ts`).

mod paths;
mod positions;
mod relations;
use self::relations::{is_ordinal, is_relation};

use self::positions::Positions;
use crate::ast::{Document, NodeId, NodeKind, Syntax};
use crate::registry::{INLINE_PROPERTIES, is_inline_style_key};
use crate::text_utils::direct::TextRun;
use crate::text_utils::{
    NonOutputIndex, NonOutputScope, TextRegion, TraversalState, advance_traversal_state,
    args_match_selector, create_traversal_state, enter_traversal_state, inset_args,
    invisible_inset_type, traversal_region,
};
use crate::traversal::TraversalIndex;
use std::collections::{HashMap, HashSet};
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryError {
    pub message: String,
}

impl fmt::Display for QueryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for QueryError {}

fn err(message: impl Into<String>) -> QueryError {
    QueryError {
        message: message.into(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PseudoName {
    First,
    Last,
    Contains,
    NthMatch,
    Not,
    Adjacent,
    Until,
    Change,
    Property,
    Note,
}

impl PseudoName {
    fn parse(name: &str) -> Option<Self> {
        match name {
            "first" => Some(Self::First),
            "last" => Some(Self::Last),
            "contains" => Some(Self::Contains),
            "nth-match" => Some(Self::NthMatch),
            "not" => Some(Self::Not),
            "adjacent" => Some(Self::Adjacent),
            "until" => Some(Self::Until),
            "change" => Some(Self::Change),
            "property" => Some(Self::Property),
            "note" => Some(Self::Note),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PseudoClass {
    pub name: PseudoName,
    pub arg_raw: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Combinator {
    Descendant,
    Sibling,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectorPart {
    pub tag: Option<String>,
    pub arg_exact: Option<String>,
    pub pseudos: Vec<PseudoClass>,
    pub combinator: Option<Combinator>,
}

impl SelectorPart {
    fn matches_syntax(&self, kind: Syntax<'_>) -> bool {
        let tag = self.tag.as_deref();
        let want = self.arg_exact.as_deref();
        if tag == Some("property") {
            return matches!(kind, Syntax::Property { key,.. } if want.is_none_or(|name| key == name));
        }
        let name = match kind {
            Syntax::Block {
                tag: name, args, ..
            } => {
                return tag.is_none_or(|tag| tag == name)
                    && want.is_none_or(|arg| args_match_selector(args, arg));
            }
            Syntax::Property { key, .. } => key,
            Syntax::Text(_) => "text",
            Syntax::Document => "",
        };
        tag.is_none_or(|tag| tag == name)
    }
}

pub type Selector = Vec<Vec<SelectorPart>>;

/// An unordered union of individual tags has no context, visibility or
/// positional dependencies. Visiting once per node preserves read order and
/// deduplicates overlapping arms without building a match set.
pub(crate) struct StructuralSelector(Vec<SelectorPart>);

impl StructuralSelector {
    pub(crate) fn parse(raw: &str) -> Option<Self> {
        let groups = parse_selector(raw).ok()?;
        if groups.is_empty()
            || !groups.iter().all(|arm| {
                let [part] = arm.as_slice() else { return false };
                part.tag.as_deref().is_some_and(|tag| tag != "text")
                    && part.combinator.is_none()
                    && part.pseudos.is_empty()
            })
        {
            return None;
        }
        Some(Self(groups.into_iter().flatten().collect()))
    }

    pub(crate) fn matches(&self, node: Syntax<'_>) -> bool {
        self.0.iter().any(|arm| arm.matches_syntax(node))
    }
}

fn parse_pseudo_classes(suffix: &str) -> Result<Vec<PseudoClass>, QueryError> {
    let mut pseudos = Vec::new();
    if suffix.is_empty() {
        return Ok(pseudos);
    }
    let mut i = 0;
    let bytes = suffix.as_bytes();
    while i < suffix.len() {
        if bytes[i] != b':' {
            return Err(err(format!("Invalid pseudo-class syntax: {suffix}")));
        }
        i += 1;
        let name_start = i;
        while i < suffix.len()
            && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'-')
        {
            i += 1;
        }
        if i == name_start {
            return Err(err(format!("Invalid pseudo-class syntax: {suffix}")));
        }
        let p_name = &suffix[name_start..i];
        let Some(name) = PseudoName::parse(p_name) else {
            return Err(err(format!("Unsupported pseudo-class: :{p_name}")));
        };
        let takes_selector = matches!(
            name,
            PseudoName::Not | PseudoName::Adjacent | PseudoName::Until
        );
        let mut p_arg: Option<String> = None;
        if i < suffix.len() && bytes[i] == b'(' {
            i += 1;
            let arg_start = i;
            i = consume_pseudo_arg_body(suffix, i, takes_selector)?;
            if i >= suffix.len() || suffix.as_bytes()[i] != b')' {
                return Err(err(format!("Invalid pseudo-class syntax: {suffix}")));
            }
            let raw = suffix[arg_start..i].trim().to_string();
            p_arg = if raw.is_empty() { None } else { Some(raw) };
            i += 1;
        }

        if name == PseudoName::Contains && p_arg.is_none() {
            return Err(err(
                ":contains() requires text to search for. Use :contains('some text').",
            ));
        }
        if matches!(name, PseudoName::First | PseudoName::Last) && p_arg.is_some() {
            return Err(err(format!(
                ":{p_name} does not take an argument. Use :{p_name} or :nth-match(2)."
            )));
        }
        if name == PseudoName::Change && p_arg.is_none() {
            return Err(err(
                ":change() requires an argument, e.g. :change(current|inserted|deleted)",
            ));
        }
        if name == PseudoName::Property && p_arg.is_none() {
            return Err(err(
                ":property() requires an argument, e.g. :property(emph) or :property(family=roman)",
            ));
        }
        // Validate arguments before the document has a chance to short-circuit
        // a predicate. A missing inset must never hide a malformed exclusion.
        match (name, p_arg.as_deref()) {
            (PseudoName::Change, Some(arg)) => {
                parse_change_arg(arg)?;
            }
            (PseudoName::Property, Some(arg)) => {
                parse_property_arg(arg)?;
            }
            (PseudoName::Contains, Some(arg)) if unquote_once(arg).is_empty() => {
                return Err(err("Empty string not allowed in :contains()"));
            }
            _ => {}
        }
        if name == PseudoName::NthMatch {
            let Some(arg) = &p_arg else {
                return Err(err(
                    ":nth-match() requires an argument, e.g. :nth-match(2n+1)",
                ));
            };
            if !is_valid_nth_match_formula(arg) {
                return Err(err(format!(
                    ":nth-match({arg}) has an invalid formula — it would match nothing. \
Use an integer, 'odd', 'even', or a formula like '2n+1'."
                )));
            }
        }
        if name == PseudoName::Note
            && let Some(ref arg) = p_arg
        {
            let note_type = unquote_once(arg);
            if note_type != "Note" && note_type != "Comment" {
                return Err(err(format!(
                    "Invalid :note() argument: '{note_type}'. Valid private note types: Note, Comment. Greyedout is visible output and is not excluded."
                )));
            }
        }
        if takes_selector {
            let Some(ref arg) = p_arg else {
                return Err(err(format!(
                    ":{p_name}() requires a selector argument, e.g. :{p_name}(layout[Section])"
                )));
            };
            let inner = parse_selector_part(arg, true)
                .map_err(|e| err(format!("Invalid selector inside :{p_name}(): {arg}. {e}")))?;
            if inner
                .pseudos
                .iter()
                .any(|p| is_ordinal(p) || is_relation(p))
            {
                return Err(err(format!(
                    "A positional filter inside :{p_name}() has no sequence to filter. Apply it to the outer selector."
                )));
            }
            if inner.tag.as_deref() == Some("text")
                && inner.pseudos.iter().any(|p| p.name == PseudoName::Contains)
            {
                return Err(err(format!(
                    "text:contains() cannot match inside :{p_name}(). Use a block such as layout:contains(needle)."
                )));
            }
        }

        pseudos.push(PseudoClass {
            name,
            arg_raw: p_arg,
        });
    }
    Ok(pseudos)
}

/// Inner of `:name(…)` — one nesting level of parens, quotes (Deno pseudo regex).
fn consume_pseudo_arg_body(
    s: &str,
    mut i: usize,
    takes_selector: bool,
) -> Result<usize, QueryError> {
    let bytes = s.as_bytes();
    while i < s.len() {
        let ch = bytes[i];
        if ch == b')' {
            return Ok(i);
        }
        if takes_selector
            && ch == b'['
            && let Some(end) = s[i + 1..].find(']')
        {
            i += end + 2;
            continue;
        }
        if ch == b'"' {
            i += 1;
            while i < s.len() && bytes[i] != b'"' {
                i += 1;
            }
            if i >= s.len() {
                return Err(err(format!("Invalid pseudo-class syntax: {s}")));
            }
            i += 1;
            continue;
        }
        if ch == b'\'' {
            i += 1;
            while i < s.len() && bytes[i] != b'\'' {
                i += 1;
            }
            if i >= s.len() {
                return Err(err(format!("Invalid pseudo-class syntax: {s}")));
            }
            i += 1;
            continue;
        }
        if ch == b'(' {
            i += 1;
            while i < s.len() {
                let c = bytes[i];
                if c == b')' {
                    i += 1;
                    break;
                }
                if c == b'"' {
                    i += 1;
                    while i < s.len() && bytes[i] != b'"' {
                        i += 1;
                    }
                    if i >= s.len() {
                        return Err(err(format!("Invalid pseudo-class syntax: {s}")));
                    }
                    i += 1;
                    continue;
                }
                if c == b'\'' {
                    i += 1;
                    while i < s.len() && bytes[i] != b'\'' {
                        i += 1;
                    }
                    if i >= s.len() {
                        return Err(err(format!("Invalid pseudo-class syntax: {s}")));
                    }
                    i += 1;
                    continue;
                }
                if c == b'(' {
                    return Err(err(format!("Invalid pseudo-class syntax: {s}")));
                }
                i += 1;
            }
            continue;
        }
        i += 1;
    }
    Err(err(format!("Invalid pseudo-class syntax: {s}")))
}

fn parse_selector_part(raw: &str, allow_bare_pseudo: bool) -> Result<SelectorPart, QueryError> {
    let bytes = raw.as_bytes();
    let mut i = 0;
    while i < raw.len()
        && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'-')
    {
        i += 1;
    }
    let tag = if i > 0 {
        Some(raw[..i].to_string())
    } else {
        None
    };

    let mut raw_arg: Option<String> = None;
    if i < raw.len()
        && bytes[i] == b'['
        && let Some(rel) = raw[i + 1..].find(']')
    {
        raw_arg = Some(raw[i + 1..i + 1 + rel].to_string());
        i = i + 1 + rel + 1;
    }

    if tag.is_none() && raw_arg.is_some() {
        return Err(err(
            "A selector argument must follow a tag. Use layout[Standard] or inset[Foot].",
        ));
    }
    if tag.as_deref() == Some("text")
        && let Some(ref arg) = raw_arg
    {
        return Err(err(format!(
            "Invalid selector: text nodes have no [args] ('{arg}' selects layout/inset/property identity). Select text by content (layout:contains('...')) or by tracked-change region (text:change(current|inserted|deleted))."
        )));
    }

    let arg_exact = raw_arg.as_ref().map(|a| parse_arg_exact(a));
    let pseudo_string = &raw[i..];
    let pseudos = parse_pseudo_classes(pseudo_string)?;

    if !pseudos.is_empty() && tag.is_none() && !allow_bare_pseudo {
        return Err(err(
            "Pseudo-classes must follow a tag. Use layout, inset, or property before pseudo-classes.",
        ));
    }

    Ok(SelectorPart {
        tag,
        arg_exact,
        pseudos,
        combinator: None,
    })
}

fn parse_arg_exact(raw_arg: &str) -> String {
    let bytes = raw_arg.as_bytes();
    let mut i = 0;
    while i < raw_arg.len()
        && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'-')
    {
        i += 1;
    }
    if i > 0 && i < raw_arg.len() && bytes[i] == b'=' {
        let mut rest = &raw_arg[i + 1..];
        if rest.starts_with(['\'', '"']) {
            rest = &rest[1..];
        }
        let mut val = rest;
        if val.ends_with(['\'', '"']) && !val.is_empty() {
            val = &val[..val.len() - 1];
        }
        if !val.contains(['\'', '"']) && !val.is_empty() {
            return val.to_string();
        }
    }
    let mut s = raw_arg;
    if s.starts_with(['\'', '"']) {
        s = &s[1..];
    }
    if s.ends_with(['\'', '"']) && !s.is_empty() {
        s = &s[..s.len() - 1];
    }
    if !s.contains(['\'', '"']) && !s.is_empty() {
        return s.to_string();
    }
    raw_arg.to_string()
}

/// Split only at top-level separators. Keeping empty arms and pending
/// combinators visible is important: dropping either can broaden an edit.
pub fn parse_selector(selector: &str) -> Result<Selector, QueryError> {
    let mut groups = Vec::new();
    let mut group = Vec::new();
    let mut start = 0;
    let mut bracket = false;
    let mut quote = None;
    let mut depth = 0usize;
    let mut sibling = false;
    let range_error =
        || err("A ~ range needs selectors on both sides. Use layout[Section] ~ layout[Standard].");

    for (i, ch) in selector
        .char_indices()
        .chain(std::iter::once((selector.len(), ',')))
    {
        if i == selector.len() && (bracket || quote.is_some() || depth != 0) {
            return Err(err(format!(
                "Unclosed bracket, quote or parenthesis in selector part: {}",
                &selector[start..]
            )));
        }
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '[' => bracket = true,
            ']' => bracket = false,
            '(' if !bracket => depth += 1,
            ')' if !bracket => depth = depth.saturating_sub(1),
            ',' | '~' | ' ' | '\t' | '\r' | '\n' if !bracket && depth == 0 => {
                if start < i {
                    let mut part = parse_selector_part(&selector[start..i], false)?;
                    if sibling {
                        part.combinator = Some(Combinator::Sibling);
                        sibling = false;
                    }
                    group.push(part);
                }
                if ch == '~' {
                    if sibling || group.is_empty() {
                        return Err(range_error());
                    }
                    sibling = true;
                } else if ch == ',' {
                    if sibling {
                        return Err(range_error());
                    }
                    if group.is_empty() {
                        return Err(err(
                            "A selector is missing. Provide a tag such as layout on each side of a comma.",
                        ));
                    }
                    groups.push(std::mem::take(&mut group));
                }
                start = i + ch.len_utf8();
            }
            _ => {}
        }
    }
    Ok(groups)
}

fn unquote_once(s: &str) -> String {
    let t = s.trim();
    if t.len() >= 2
        && ((t.starts_with('"') && t.ends_with('"')) || (t.starts_with('\'') && t.ends_with('\'')))
    {
        t[1..t.len() - 1].to_string()
    } else {
        t.to_string()
    }
}

fn is_block(doc: &Document, id: NodeId) -> bool {
    matches!(doc.node(id).kind, NodeKind::Block { .. })
}

fn node_contains_text(
    doc: &Document,
    node: NodeId,
    search: &str,
    visibility: &NonOutputIndex,
    scope: &NonOutputScope<'_>,
    inherited: &TraversalState,
    excluded: TextRegion,
) -> bool {
    if traversal_region(inherited) == excluded {
        return false;
    }
    let mut state = enter_traversal_state(inherited);
    let mut span = String::new();
    for &child in &doc.node(node).children {
        match &doc.node(child).kind {
            kind if let Some(text) = kind.prose_text()
                && traversal_region(&state) != excluded =>
            {
                span.push_str(text)
            }
            NodeKind::Property { key, value } => {
                advance_traversal_state(&mut state, key, value.as_deref());
            }
            NodeKind::Block { .. } => {
                if span.contains(search)
                    || (scope.permits(doc, visibility, child)
                        && node_contains_text(
                            doc, child, search, visibility, scope, &state, excluded,
                        ))
                {
                    return true;
                }
                span.clear();
            }
            _ => {}
        }
    }
    span.contains(search)
}

/// Structural selectors never inspect formatting or change history. Nested
/// tests can contain arbitrary predicates, so give those full style state.
fn selector_states(
    doc: &Document,
    groups: &Selector,
    mut changes: bool,
    editing: bool,
) -> TraversalIndex {
    for p in groups.iter().flatten().flat_map(|part| &part.pseudos) {
        match p.name {
            PseudoName::Property | PseudoName::Not | PseudoName::Until | PseudoName::Adjacent => {
                return TraversalIndex::styles(doc);
            }
            PseudoName::Change | PseudoName::Contains => changes = true,
            _ => {}
        }
    }
    if changes && editing {
        TraversalIndex::changes(doc)
    } else if changes {
        TraversalIndex::regions(doc)
    } else {
        TraversalIndex::default()
    }
}

const INACTIVE_PROPERTY_VALUES: &[&str] = &["default", "off", "no", "inherit"];

#[derive(Clone)]
struct PropertyArg {
    key: String,
    value: Option<String>,
}

fn parse_property_arg(raw: &str) -> Result<PropertyArg, QueryError> {
    let arg = unquote_once(raw);
    let (key_raw, value) = arg.find('=').map_or_else(
        || (arg.trim().to_string(), None),
        |i| {
            (
                arg[..i].trim().to_string(),
                Some(arg[i + 1..].trim().to_string()),
            )
        },
    );
    if key_raw.is_empty() {
        return Err(err(
            ":property() requires a key, e.g. :property(emph) or :property(family=roman)",
        ));
    }
    if !is_inline_style_key(&key_raw) {
        let valid = INLINE_PROPERTIES
            .iter()
            .copied()
            .filter(|k| is_inline_style_key(k))
            .collect::<Vec<_>>()
            .join(", ");
        return Err(err(format!(
            "Invalid :property() key: '{key_raw}'. Valid inline style keys are: {valid}. Tracked-change regions are selected with :change(current|inserted|deleted)."
        )));
    }
    Ok(PropertyArg {
        key: key_raw,
        value,
    })
}

fn matches_property(active: Option<&str>, prop: &PropertyArg) -> bool {
    let Some(a) = active else {
        return false;
    };
    let a = a.to_lowercase();
    if let Some(ref want) = prop.value {
        return a == want.to_lowercase();
    }
    !INACTIVE_PROPERTY_VALUES.contains(&a.as_str())
}

pub fn property_state_at(
    doc: &Document,
    parent: NodeId,
    index: usize,
) -> HashMap<String, Option<String>> {
    let mut state = HashMap::new();
    let children = &doc.node(parent).children;
    for &id in children.iter().take(index) {
        if let NodeKind::Property { key, value } = &doc.node(id).kind
            && is_inline_style_key(key)
        {
            state.insert(key.clone(), value.clone());
        }
    }
    state
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScopeState {
    Current,
    Inserted,
    Deleted,
}

impl ScopeState {
    fn as_region(self) -> TextRegion {
        match self {
            Self::Current => TextRegion::Current,
            Self::Inserted => TextRegion::Inserted,
            Self::Deleted => TextRegion::Deleted,
        }
    }
}

pub fn parse_change_arg(raw: &str) -> Result<ScopeState, QueryError> {
    let want = unquote_once(raw);
    match want.as_str() {
        "current" => Ok(ScopeState::Current),
        "inserted" => Ok(ScopeState::Inserted),
        "deleted" => Ok(ScopeState::Deleted),
        _ => Err(err(format!(
            "Invalid :change() argument: {want}. Expected current, inserted, or deleted."
        ))),
    }
}

fn parse_nth_match_formula(raw: &str) -> Option<(i32, i32)> {
    let formula = raw.trim();
    if formula == "odd" {
        return Some((2, 1));
    }
    if formula == "even" {
        return Some((2, 0));
    }
    let Some((coefficient, offset)) = formula.split_once('n') else {
        return Some((0, formula.parse().ok()?));
    };
    let a = match coefficient {
        "" | "+" => 1,
        "-" => -1,
        _ => coefficient.parse().ok()?,
    };
    let offset = offset.trim_start();
    if offset.is_empty() {
        return Some((a, 0));
    }
    let (sign, digits) = offset.split_at_checked(1)?;
    let digits = digits.trim_start();
    if !digits.bytes().all(|digit| digit.is_ascii_digit()) {
        return None;
    }
    let magnitude: i64 = digits.parse().ok()?;
    let b = match sign {
        "+" => magnitude,
        "-" => -magnitude,
        _ => return None,
    };
    Some((a, b.try_into().ok()?))
}

pub fn is_valid_nth_match_formula(raw: &str) -> bool {
    parse_nth_match_formula(raw).is_some()
}

#[derive(Clone)]
enum StatePred {
    Change(ScopeState),
    Property(PropertyArg),
}

pub struct ScopePredicate {
    groups: Vec<Vec<StatePred>>,
}

impl ScopePredicate {
    pub fn matches(&self, region: ScopeState, props: &HashMap<String, Option<String>>) -> bool {
        self.groups.iter().any(|g| {
            (region != ScopeState::Deleted || requests_deleted(g))
                && g.iter().all(|p| match p {
                    StatePred::Change(want) => region == *want,
                    StatePred::Property(prop) => {
                        let active = props.get(&prop.key).and_then(|v| v.as_deref());
                        matches_property(active, prop)
                    }
                })
        })
    }

    pub(crate) fn includes_deleted(&self) -> bool {
        self.groups.iter().any(|group| requests_deleted(group))
    }

    pub(crate) fn matches_state(&self, state: &TraversalState) -> bool {
        let region = match traversal_region(state) {
            TextRegion::Current => ScopeState::Current,
            TextRegion::Inserted => ScopeState::Inserted,
            TextRegion::Deleted => ScopeState::Deleted,
        };
        self.matches(region, &state.properties)
    }

    pub(crate) fn matches_span(&self, runs: &[TextRun<'_>]) -> bool {
        runs.iter().all(|run| self.matches_state(run.state()))
    }
}

fn requests_deleted(group: &[StatePred]) -> bool {
    group
        .iter()
        .any(|p| matches!(p, StatePred::Change(ScopeState::Deleted)))
}

fn group_scope(group: &[SelectorPart]) -> Result<Vec<StatePred>, QueryError> {
    let mut predicates = Vec::new();
    for part in group {
        for p in &part.pseudos {
            if p.name == PseudoName::Change
                && let Some(ref arg) = p.arg_raw
            {
                predicates.push(StatePred::Change(parse_change_arg(arg)?));
            } else if p.name == PseudoName::Property
                && let Some(ref arg) = p.arg_raw
            {
                predicates.push(StatePred::Property(parse_property_arg(arg)?));
            }
        }
    }
    Ok(predicates)
}

pub fn build_scope_predicate(selector_str: &str) -> Result<Option<ScopePredicate>, QueryError> {
    let groups = parse_selector(selector_str)?
        .iter()
        .map(|group| group_scope(group))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(groups
        .iter()
        .any(|group| !group.is_empty())
        .then_some(ScopePredicate { groups }))
}

/// Keep the predicates of the arms that selected each target, before any
/// mutation can change the matches. Single-arm queries share one predicate.
#[derive(Default)]
pub(crate) enum EditScopes {
    #[default]
    None,
    Shared(ScopePredicate),
    ByNode(HashMap<NodeId, ScopePredicate>),
}

impl EditScopes {
    fn new(groups: &Selector, matches: &[Vec<NodeId>]) -> Result<Self, QueryError> {
        let predicates = groups
            .iter()
            .map(|group| group_scope(group))
            .collect::<Result<Vec<_>, _>>()?;
        if predicates.iter().all(Vec::is_empty) {
            return Ok(Self::None);
        }
        if predicates.len() == 1 {
            return Ok(Self::Shared(ScopePredicate { groups: predicates }));
        }
        let mut scopes = HashMap::new();
        for (group, targets) in predicates.into_iter().zip(matches) {
            for &target in targets {
                scopes
                    .entry(target)
                    .or_insert_with(|| ScopePredicate { groups: Vec::new() })
                    .groups
                    .push(group.clone());
            }
        }
        Ok(Self::ByNode(scopes))
    }

    pub(crate) fn get(&self, target: &NodeId) -> Option<&ScopePredicate> {
        match self {
            Self::None => None,
            Self::Shared(scope) => Some(scope),
            Self::ByNode(scopes) => scopes.get(target),
        }
    }
}

pub fn selector_note_scope(selector_str: &str) -> Result<bool, QueryError> {
    let groups = parse_selector(selector_str)?;
    Ok(groups.iter().any(|group| {
        group
            .iter()
            .flat_map(part_non_output_insets)
            .any(|kind| args_match_selector(Some(kind), "Note"))
    }))
}

fn part_non_output_insets(part: &SelectorPart) -> impl Iterator<Item = &str> {
    let inset = part.arg_exact.as_deref().filter(|arg| {
        part.tag.as_deref() == Some("inset")
            && matches!(arg.split(' ').next(), Some("Note" | "Branch"))
    });
    inset.into_iter().chain(part.pseudos.iter().filter_map(|p| {
        if p.name != PseudoName::Note {
            return None;
        }
        Some(
            match p
                .arg_raw
                .as_deref()
                .map(|arg| arg.trim().trim_matches(['\'', '"']))
            {
                Some("Note") => "Note Note",
                Some("Comment") => "Note Comment",
                _ => "Note",
            },
        )
    }))
}

pub(crate) fn group_non_output_scope(group: &[SelectorPart]) -> NonOutputScope<'_> {
    NonOutputScope {
        insets: group.iter().flat_map(part_non_output_insets).collect(),
    }
}

fn inner_non_output_scope<'a>(
    scope: &NonOutputScope<'a>,
    inner: &'a SelectorPart,
) -> NonOutputScope<'a> {
    NonOutputScope {
        insets: scope
            .insets
            .iter()
            .copied()
            .chain(part_non_output_insets(inner))
            .collect(),
    }
}

fn prop_from_state<'a>(state: &'a TraversalState, key: &str) -> Option<&'a str> {
    state.properties.get(key).and_then(|v| v.as_deref())
}

fn block_contains_property(
    doc: &Document,
    node: NodeId,
    prop: &PropertyArg,
    state_index: &TraversalIndex,
) -> bool {
    fn walk(
        doc: &Document,
        list: &[NodeId],
        prop: &PropertyArg,
        state_index: &TraversalIndex,
    ) -> bool {
        for &c in list {
            match &doc.node(c).kind {
                kind if kind.prose_text().is_some() => {
                    if let Some(state) = state_index.get(&c)
                        && matches_property(prop_from_state(state, &prop.key), prop)
                    {
                        return true;
                    }
                }
                NodeKind::Block { .. } if walk(doc, &doc.node(c).children, prop, state_index) => {
                    return true;
                }
                _ => {}
            }
        }
        false
    }
    walk(doc, &doc.node(node).children, prop, state_index)
}

fn block_contains_region(
    doc: &Document,
    node: NodeId,
    want: TextRegion,
    state_index: &TraversalIndex,
) -> bool {
    fn walk(
        doc: &Document,
        list: &[NodeId],
        want: TextRegion,
        state_index: &TraversalIndex,
    ) -> bool {
        for &c in list {
            match &doc.node(c).kind {
                kind if kind.prose_text().is_some() => {
                    if let Some(state) = state_index.get(&c)
                        && traversal_region(state) == want
                    {
                        return true;
                    }
                }
                NodeKind::Block { .. } if walk(doc, &doc.node(c).children, want, state_index) => {
                    return true;
                }
                _ => {}
            }
        }
        false
    }
    walk(doc, &doc.node(node).children, want, state_index)
}

fn region_of(state: &TraversalState) -> TextRegion {
    traversal_region(state)
}

struct Matcher<'a> {
    doc: &'a Document,
    states: &'a TraversalIndex,
    visibility: &'a NonOutputIndex,
    default_state: TraversalState,
}

impl Matcher<'_> {
    fn matches(
        &self,
        node: NodeId,
        part: &SelectorPart,
        scope: &NonOutputScope<'_>,
    ) -> Result<bool, QueryError> {
        let doc = self.doc;
        let visibility = self.visibility;
        let state_index = self.states;
        let state = state_index.get(&node).unwrap_or(&self.default_state);
        let region = region_of(state);
        let prop_state = &state.properties;
        if !part.matches_syntax(doc.node(node).kind.syntax()) {
            return Ok(false);
        }

        if part.tag.as_deref() == Some("text")
            && matches!(doc.node(node).kind, NodeKind::Text { .. })
            && !part
                .pseudos
                .iter()
                .any(|p| matches!(p.name, PseudoName::Change | PseudoName::Property))
            && !scope.permits(doc, visibility, node)
        {
            return Ok(false);
        }

        for p in &part.pseudos {
            if p.name == PseudoName::Contains
                && let Some(ref arg) = p.arg_raw
            {
                let val = unquote_once(arg);
                if val.is_empty() {
                    return Err(err("Empty string not allowed in :contains()"));
                }
                match &doc.node(node).kind {
                    NodeKind::Text { .. } => return Ok(false),
                    NodeKind::Block { .. } if scope.permits(doc, visibility, node) => {
                        if ![TextRegion::Deleted, TextRegion::Inserted].into_iter().any(
                            |excluded| {
                                node_contains_text(
                                    doc, node, &val, visibility, scope, state, excluded,
                                )
                            },
                        ) {
                            return Ok(false);
                        }
                    }
                    _ => return Ok(false),
                }
            }

            if p.name == PseudoName::Not
                && let Some(ref arg) = p.arg_raw
            {
                let inner = parse_selector_part(arg, true)?;
                if is_block(doc, node) {
                    let inner_scope = inner_non_output_scope(scope, &inner);
                    if self.any_descendant(node, &inner, &inner_scope)? {
                        return Ok(false);
                    }
                    let has_contains = inner
                        .pseudos
                        .iter()
                        .any(|pp| pp.name == PseudoName::Contains);
                    if has_contains && self.matches(node, &inner, &inner_scope)? {
                        return Ok(false);
                    }
                }
            }

            if p.name == PseudoName::Change
                && let Some(ref arg) = p.arg_raw
            {
                let want = parse_change_arg(arg)?.as_region();
                match &doc.node(node).kind {
                    NodeKind::Text { .. } => {
                        if region != want {
                            return Ok(false);
                        }
                    }
                    NodeKind::Block { .. } => {
                        let sits = region == want;
                        if !sits && !block_contains_region(doc, node, want, state_index) {
                            return Ok(false);
                        }
                    }
                    _ => return Ok(false),
                }
            }

            if p.name == PseudoName::Property
                && let Some(ref arg) = p.arg_raw
            {
                let prop = parse_property_arg(arg)?;
                match &doc.node(node).kind {
                    NodeKind::Text { .. } => {
                        let active = prop_state.get(&prop.key).and_then(|v| v.as_deref());
                        if !matches_property(active, &prop) {
                            return Ok(false);
                        }
                    }
                    NodeKind::Block { .. } => {
                        let sits = matches_property(
                            prop_state.get(&prop.key).and_then(|v| v.as_deref()),
                            &prop,
                        );
                        if !sits && !block_contains_property(doc, node, &prop, state_index) {
                            return Ok(false);
                        }
                    }
                    _ => return Ok(false),
                }
            }

            if p.name == PseudoName::Note {
                let note_type = visibility
                    .enclosing(node)
                    .find_map(|inset| invisible_inset_type("inset", inset_args(doc, inset)));
                let Some(note_type) = note_type else {
                    return Ok(false);
                };
                if let Some(ref arg) = p.arg_raw {
                    let want = unquote_once(arg);
                    if note_type != want {
                        return Ok(false);
                    }
                }
            }
        }

        Ok(true)
    }

    fn eligible(&self, node: NodeId, part: &SelectorPart) -> bool {
        // Text outside paragraphs has no change or formatting state.
        !matches!(self.doc.node(node).kind, NodeKind::Text { .. })
            || self.states.get(&node).is_some()
            || !part
                .pseudos
                .iter()
                .any(|p| matches!(p.name, PseudoName::Change | PseudoName::Property))
    }

    fn any_descendant(
        &self,
        parent: NodeId,
        part: &SelectorPart,
        scope: &NonOutputScope<'_>,
    ) -> Result<bool, QueryError> {
        for &child in &self.doc.node(parent).children {
            if self.eligible(child, part) && self.matches(child, part, scope)?
                || is_block(self.doc, child) && self.any_descendant(child, part, scope)?
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn collect(
        &self,
        nodes: &[NodeId],
        part: &SelectorPart,
        scope: &NonOutputScope<'_>,
        results: &mut Vec<NodeId>,
    ) -> Result<(), QueryError> {
        for &node in nodes {
            if self.eligible(node, part) && self.matches(node, part, scope)? {
                results.push(node);
            }
            if is_block(self.doc, node) {
                self.collect(&self.doc.node(node).children, part, scope, results)?;
            }
        }
        Ok(())
    }
}

pub fn query(doc: &Document, selector_str: &str) -> Result<Vec<NodeId>, QueryError> {
    let groups = parse_selector(selector_str)?;
    Ok(unique_in_arm_order(select_groups(doc, &groups)?))
}

pub(crate) fn query_in_document_order(
    doc: &Document,
    selector_str: &str,
) -> Result<Vec<NodeId>, QueryError> {
    let groups = parse_selector(selector_str)?;
    let matches = select_groups(doc, &groups)?;
    // Read gives structural selections saved-file order. Text selector arms
    // still control the order of individual runs, including tracked changes.
    if groups
        .iter()
        .any(|arm| arm.last().and_then(|part| part.tag.as_deref()) == Some("text"))
    {
        return Ok(unique_in_arm_order(matches));
    }

    // Resolve every arm's positional filters before merging. Node IDs follow
    // allocation order, so walk the tree to order matches from nested ranges too.
    fn append_matches(
        doc: &Document,
        children: &[NodeId],
        pending: &mut HashSet<NodeId>,
        result: &mut Vec<NodeId>,
    ) {
        for &child in children {
            if pending.remove(&child) {
                result.push(child);
            }
            if pending.is_empty() {
                break;
            }
            append_matches(doc, &doc.node(child).children, pending, result);
        }
    }

    let mut pending: HashSet<_> = matches.into_iter().flatten().collect();
    if pending.len() <= 1 {
        return Ok(pending.into_iter().collect());
    }
    let mut result = Vec::with_capacity(pending.len());
    append_matches(
        doc,
        &doc.node(doc.root()).children,
        &mut pending,
        &mut result,
    );
    Ok(result)
}

#[derive(Default)]
pub(crate) struct EditSelection {
    pub nodes: Vec<NodeId>,
    pub traversal: TraversalIndex,
    pub scopes: EditScopes,
}

pub(crate) fn select_edits(
    doc: &Document,
    selector_str: &str,
    prose_targets: bool,
    need_changes: bool,
) -> Result<EditSelection, QueryError> {
    let groups = parse_selector(selector_str)?;
    let traversal = selector_states(doc, &groups, need_changes || prose_targets, true);
    let matches = match_groups(
        doc,
        &groups,
        &NonOutputIndex::new(doc, doc.root()),
        &traversal,
        prose_targets,
    )?;
    let scopes = if prose_targets {
        EditScopes::new(&groups, &matches)?
    } else {
        EditScopes::None
    };
    Ok(EditSelection {
        nodes: unique_in_arm_order(matches),
        traversal,
        scopes,
    })
}

fn select_groups(doc: &Document, groups: &Selector) -> Result<Vec<Vec<NodeId>>, QueryError> {
    query_groups(doc, groups, &NonOutputIndex::new(doc, doc.root()))
}

fn unique_in_arm_order(matches: Vec<Vec<NodeId>>) -> Vec<NodeId> {
    let mut seen = HashSet::new();
    matches
        .into_iter()
        .flatten()
        .filter(|id| seen.insert(*id))
        .collect()
}

pub(crate) fn query_groups(
    doc: &Document,
    groups: &Selector,
    visibility: &NonOutputIndex,
) -> Result<Vec<Vec<NodeId>>, QueryError> {
    match_groups(
        doc,
        groups,
        visibility,
        &selector_states(doc, groups, false, false),
        false,
    )
}

fn match_groups(
    doc: &Document,
    groups: &Selector,
    visibility: &NonOutputIndex,
    states: &TraversalIndex,
    prose_targets: bool,
) -> Result<Vec<Vec<NodeId>>, QueryError> {
    let root = doc.root();
    let matcher = Matcher {
        doc,
        visibility,
        states,
        default_state: create_traversal_state(),
    };
    let mut results = Vec::new();
    for group in groups {
        let scope = &group_non_output_scope(group);
        let mut current_nodes = if let [part] = &group[..]
            && !part.pseudos.iter().any(is_relation)
        {
            let mut nodes = Vec::new();
            matcher.collect(&doc.node(root).children, part, scope, &mut nodes)?;
            if part.pseudos.iter().any(is_ordinal) {
                let positions = Positions::select(nodes.len() as u128, &part.pseudos)?;
                nodes = positions
                    .indices(0..nodes.len())
                    .map(|i| nodes[i])
                    .collect();
            }
            nodes
        } else {
            paths::select(&matcher, group, scope)?
        };

        if prose_targets {
            // Preserve the selector's positional result before applying edit scope.
            current_nodes.retain(|&node| scope.permits(doc, visibility, node));
        }
        results.push(current_nodes);
    }

    Ok(results)
}

#[cfg(test)]
mod document_order_tests {
    use super::*;
    use crate::ast::alloc_block;

    #[test]
    fn union_follows_nested_tree_order_after_inserting_nodes() {
        let mut doc = Document::new();
        let first = alloc_block(&mut doc, "layout", Some("Standard"));
        let section = alloc_block(&mut doc, "layout", Some("Section"));
        doc.set_children(doc.root(), vec![first, section]);
        let foot = alloc_block(&mut doc, "inset", Some("Foot"));
        let nested = alloc_block(&mut doc, "layout", Some("Plain Layout"));
        doc.push_child(foot, nested);
        doc.push_child(first, foot);

        assert!(nested.index() > section.index());
        let selector = "layout[Section], layout[Plain Layout]:first, layout[Standard]:first, layout[Section]:last";
        assert_eq!(query(&doc, selector).unwrap(), [section, nested, first]);
        assert_eq!(
            query_in_document_order(&doc, selector).unwrap(),
            [first, nested, section]
        );
    }
}
