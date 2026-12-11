//! Selector parse + match (Deno `query.ts`).

use crate::ast::{Document, NodeId, NodeKind};
use crate::registry::{INLINE_PROPERTIES, is_inline_style_key};
use crate::text_utils::{
    NonOutputIndex, NonOutputScope, TextRegion, TextSegment, TraversalState,
    advance_traversal_state, args_match_selector, clone_traversal_state, create_traversal_state,
    enter_traversal_state, inset_args, invisible_inset_type, traversal_region,
};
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

pub type Selector = Vec<Vec<SelectorPart>>;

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
            if parse_selector_part(arg, true).is_err() {
                return Err(err(format!("Invalid selector inside :{p_name}(): {arg}")));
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

    if tag.as_deref() == Some("text")
        && let Some(ref arg) = raw_arg
        && !arg.is_empty()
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

fn split_respecting_delimiters(s: &str, sep: char) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut paren_depth = 0i32;
    let mut in_bracket = false;
    let mut in_double_quote = false;
    let mut in_single_quote = false;
    for ch in s.chars() {
        if in_double_quote {
            current.push(ch);
            if ch == '"' {
                in_double_quote = false;
            }
        } else if in_single_quote {
            current.push(ch);
            if ch == '\'' {
                in_single_quote = false;
            }
        } else if ch == '"' {
            current.push(ch);
            in_double_quote = true;
        } else if ch == '\'' {
            current.push(ch);
            in_single_quote = true;
        } else if ch == '[' {
            current.push(ch);
            in_bracket = true;
        } else if ch == ']' {
            current.push(ch);
            in_bracket = false;
        } else if ch == '(' && !in_bracket {
            current.push(ch);
            paren_depth += 1;
        } else if ch == ')' && !in_bracket {
            current.push(ch);
            paren_depth -= 1;
        } else if ch == sep {
            if paren_depth == 0 && !in_bracket {
                if !current.is_empty() {
                    parts.push(std::mem::take(&mut current));
                }
            } else {
                current.push(ch);
            }
        } else {
            current.push(ch);
        }
    }
    if !current.is_empty() {
        parts.push(current);
    }
    parts
}

fn split_selector_by_whitespace(sel: &str) -> Vec<String> {
    let mut result = Vec::new();
    for part in split_respecting_delimiters(sel, ' ') {
        for sub in split_respecting_delimiters(&part, '\t') {
            for sub2 in split_respecting_delimiters(&sub, '\n') {
                if !sub2.is_empty() {
                    result.push(sub2);
                }
            }
        }
    }
    result
}

fn strip_quoted(sel: &str) -> String {
    let mut out = String::new();
    let mut chars = sel.chars();
    while let Some(ch) = chars.next() {
        if ch == '"' {
            for c in chars.by_ref() {
                if c == '"' {
                    break;
                }
            }
        } else if ch == '\'' {
            for c in chars.by_ref() {
                if c == '\'' {
                    break;
                }
            }
        } else {
            out.push(ch);
        }
    }
    out
}

pub fn parse_selector(selector: &str) -> Result<Selector, QueryError> {
    split_respecting_delimiters(selector, ',')
        .into_iter()
        .map(|sel| {
            let unquoted = strip_quoted(&sel);
            let opens = unquoted.chars().filter(|&c| c == '[').count();
            let closes = unquoted.chars().filter(|&c| c == ']').count();
            if opens != closes {
                return Err(err(format!("Unclosed bracket in selector part: {sel}")));
            }
            let tilde_groups = split_respecting_delimiters(sel.trim(), '~');
            let mut all_parts: Vec<SelectorPart> = Vec::new();
            for (gi, group) in tilde_groups.iter().enumerate() {
                let group_parts = split_selector_by_whitespace(group.trim());
                for (pi, part) in group_parts.iter().enumerate() {
                    let mut parsed = parse_selector_part(part, false)?;
                    if gi > 0 && pi == 0 {
                        parsed.combinator = Some(Combinator::Sibling);
                    }
                    all_parts.push(parsed);
                }
            }
            Ok(all_parts)
        })
        .collect()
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
            NodeKind::Text { text } if traversal_region(&state) != excluded => span.push_str(text),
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

pub fn build_traversal_state_index(
    doc: &Document,
    root: NodeId,
) -> HashMap<NodeId, TraversalState> {
    let mut index = HashMap::new();
    fn walk(
        doc: &Document,
        list: &[NodeId],
        inherited: &TraversalState,
        collect_text: bool,
        index: &mut HashMap<NodeId, TraversalState>,
    ) {
        let mut state = enter_traversal_state(inherited);
        for &node in list {
            if !matches!(doc.node(node).kind, NodeKind::Text { .. }) || collect_text {
                index.insert(node, clone_traversal_state(&state));
            }
            if let NodeKind::Block { tag, .. } = &doc.node(node).kind {
                let child_collect = if tag == "layout" {
                    true
                } else if tag == "inset" {
                    false
                } else {
                    collect_text
                };
                let children = doc.node(node).children.clone();
                walk(doc, &children, &state, child_collect, index);
            }
            if let NodeKind::Property { key, value } = &doc.node(node).kind {
                crate::text_utils::advance_traversal_state(&mut state, key, value.as_deref());
            }
        }
    }
    let children = doc.node(root).children.clone();
    walk(doc, &children, &create_traversal_state(), false, &mut index);
    index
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

    pub(crate) fn matches_span(&self, segments: &[TextSegment], start: usize, end: usize) -> bool {
        let mut offset = 0;
        for segment in segments {
            let next = offset + segment.text.len();
            if next > start && offset < end {
                let region = match traversal_region(&segment.state) {
                    TextRegion::Current => ScopeState::Current,
                    TextRegion::Inserted => ScopeState::Inserted,
                    TextRegion::Deleted => ScopeState::Deleted,
                };
                if !self.matches(region, &segment.state.properties) {
                    return false;
                }
            }
            offset = next;
        }
        true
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

pub(crate) fn mutation_scopes(
    doc: &Document,
    selector: &str,
    nodes: &[NodeId],
    prose_targets: bool,
) -> Result<HashMap<NodeId, ScopePredicate>, QueryError> {
    let groups = parse_selector(selector)?;
    let predicates = groups
        .iter()
        .map(|group| group_scope(group))
        .collect::<Result<Vec<_>, _>>()?;
    let mut scopes = HashMap::new();
    if predicates.iter().all(Vec::is_empty) {
        return Ok(scopes);
    }
    let matched = if groups.len() == 1 {
        vec![nodes.to_vec()]
    } else {
        query_groups(
            doc,
            &groups,
            &NonOutputIndex::new(doc, doc.root()),
            prose_targets,
        )?
    };
    for (group, targets) in predicates.into_iter().zip(matched) {
        for target in targets {
            scopes
                .entry(target)
                .or_insert_with(|| ScopePredicate { groups: Vec::new() })
                .groups
                .push(group.clone());
        }
    }
    Ok(scopes)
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
    state_index: &HashMap<NodeId, TraversalState>,
) -> bool {
    fn walk(
        doc: &Document,
        list: &[NodeId],
        prop: &PropertyArg,
        state_index: &HashMap<NodeId, TraversalState>,
    ) -> bool {
        for &c in list {
            match &doc.node(c).kind {
                NodeKind::Text { .. } => {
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
    state_index: &HashMap<NodeId, TraversalState>,
) -> bool {
    fn walk(
        doc: &Document,
        list: &[NodeId],
        want: TextRegion,
        state_index: &HashMap<NodeId, TraversalState>,
    ) -> bool {
        for &c in list {
            match &doc.node(c).kind {
                NodeKind::Text { .. } => {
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

#[allow(clippy::too_many_arguments)] // Deno matchNode extras (indexes + note scope)
fn match_node(
    doc: &Document,
    node: NodeId,
    part: &SelectorPart,
    region: TextRegion,
    prop_state: &HashMap<String, Option<String>>,
    state_index: &HashMap<NodeId, TraversalState>,
    visibility: &NonOutputIndex,
    scope: &NonOutputScope<'_>,
) -> Result<bool, QueryError> {
    match &doc.node(node).kind {
        NodeKind::Property { key, .. } if part.tag.as_deref() == Some("property") => {
            if let Some(ref want) = part.arg_exact
                && key != want
            {
                return Ok(false);
            }
        }
        _ if part.tag.as_deref() == Some("property") => return Ok(false),
        kind => {
            let node_tag = match kind {
                NodeKind::Block { tag, .. } => tag.as_str(),
                NodeKind::Property { key, .. } => key.as_str(),
                NodeKind::Text { .. } => "text",
                NodeKind::Document => "",
            };
            if let Some(ref tag) = part.tag
                && node_tag != tag
            {
                return Ok(false);
            }
            if let Some(ref want) = part.arg_exact
                && let NodeKind::Block { args, .. } = kind
                && !args_match_selector(args.as_deref(), want)
            {
                return Ok(false);
            }
        }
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
                    let default = create_traversal_state();
                    let state = state_index.get(&node).unwrap_or(&default);
                    if ![TextRegion::Deleted, TextRegion::Inserted]
                        .into_iter()
                        .any(|excluded| {
                            node_contains_text(doc, node, &val, visibility, scope, state, excluded)
                        })
                    {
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
                let matches = find_descendants(
                    doc,
                    &doc.node(node).children.clone(),
                    &inner,
                    state_index,
                    visibility,
                    &inner_scope,
                )?;
                if !matches.is_empty() {
                    return Ok(false);
                }
                let has_contains = inner
                    .pseudos
                    .iter()
                    .any(|pp| pp.name == PseudoName::Contains);
                if has_contains
                    && match_node(
                        doc,
                        node,
                        &inner,
                        region,
                        prop_state,
                        state_index,
                        visibility,
                        &inner_scope,
                    )?
                {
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

fn find_descendants(
    doc: &Document,
    nodes: &[NodeId],
    part: &SelectorPart,
    state_index: &HashMap<NodeId, TraversalState>,
    visibility: &NonOutputIndex,
    scope: &NonOutputScope<'_>,
) -> Result<Vec<NodeId>, QueryError> {
    let mut results = Vec::new();
    find_descendants_into(
        doc,
        nodes,
        part,
        &mut results,
        state_index,
        visibility,
        scope,
    )?;
    Ok(results)
}

fn find_descendants_into(
    doc: &Document,
    nodes: &[NodeId],
    part: &SelectorPart,
    results: &mut Vec<NodeId>,
    state_index: &HashMap<NodeId, TraversalState>,
    visibility: &NonOutputIndex,
    scope: &NonOutputScope<'_>,
) -> Result<(), QueryError> {
    for &node in nodes {
        let default_state = create_traversal_state();
        let state = state_index.get(&node).unwrap_or(&default_state);
        if matches!(doc.node(node).kind, NodeKind::Text { .. })
            && !state_index.contains_key(&node)
            && part
                .pseudos
                .iter()
                .any(|p| p.name == PseudoName::Change || p.name == PseudoName::Property)
        {
            continue;
        }
        if match_node(
            doc,
            node,
            part,
            region_of(state),
            &state.properties,
            state_index,
            visibility,
            scope,
        )? {
            results.push(node);
        }
        if is_block(doc, node) {
            let children = doc.node(node).children.clone();
            find_descendants_into(
                doc,
                &children,
                part,
                results,
                state_index,
                visibility,
                scope,
            )?;
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct SiblingCtx {
    parent: NodeId,
    index: usize,
}

fn get_sibling_context(doc: &Document, node: NodeId, parent: NodeId) -> Option<SiblingCtx> {
    let children = doc.node(parent).children.clone();
    for (i, &c) in children.iter().enumerate() {
        if c == node {
            return Some(SiblingCtx { parent, index: i });
        }
        if is_block(doc, c)
            && let Some(r) = get_sibling_context(doc, node, c)
        {
            return Some(r);
        }
    }
    None
}

fn get_sibling_context_fast(
    doc: &Document,
    node: NodeId,
    root: NodeId,
    parent_index: Option<&HashMap<NodeId, SiblingCtx>>,
) -> Option<SiblingCtx> {
    if let Some(idx) = parent_index {
        return idx.get(&node).copied();
    }
    get_sibling_context(doc, node, root)
}

fn build_parent_index(doc: &Document, root: NodeId) -> HashMap<NodeId, SiblingCtx> {
    let mut map = HashMap::new();
    fn walk(doc: &Document, parent: NodeId, map: &mut HashMap<NodeId, SiblingCtx>) {
        let children = doc.node(parent).children.clone();
        for (i, &n) in children.iter().enumerate() {
            map.insert(n, SiblingCtx { parent, index: i });
            if is_block(doc, n) {
                walk(doc, n, map);
            }
        }
    }
    walk(doc, root, &mut map);
    map
}

fn build_parent_map(doc: &Document, root: NodeId) -> HashMap<NodeId, Option<NodeId>> {
    let mut map = HashMap::new();
    fn walk(
        doc: &Document,
        children: &[NodeId],
        parent: Option<NodeId>,
        map: &mut HashMap<NodeId, Option<NodeId>>,
    ) {
        for &n in children {
            map.insert(n, parent);
            if is_block(doc, n) {
                let kids = doc.node(n).children.clone();
                walk(doc, &kids, Some(n), map);
            }
        }
    }
    let children = doc.node(root).children.clone();
    walk(doc, &children, None, &mut map);
    map
}

#[allow(clippy::too_many_arguments)] // Deno :adjacent previous-sibling scan
fn adjacent_matches(
    doc: &Document,
    n: NodeId,
    root: NodeId,
    inner: &SelectorPart,
    parent_index: Option<&HashMap<NodeId, SiblingCtx>>,
    state_index: &HashMap<NodeId, TraversalState>,
    visibility: &NonOutputIndex,
    scope: &NonOutputScope<'_>,
    default_state: &TraversalState,
) -> Result<bool, QueryError> {
    let Some(ctx) = get_sibling_context_fast(doc, n, root, parent_index) else {
        return Ok(false);
    };
    if ctx.index == 0 {
        return Ok(false);
    }
    let siblings = &doc.node(ctx.parent).children;
    for si in (0..ctx.index).rev() {
        let prev = siblings[si];
        match &doc.node(prev).kind {
            NodeKind::Text { .. } | NodeKind::Property { .. } => {}
            _ => {
                let state = state_index.get(&prev).unwrap_or(default_state);
                return match_node(
                    doc,
                    prev,
                    inner,
                    region_of(state),
                    &state.properties,
                    state_index,
                    visibility,
                    scope,
                );
            }
        }
    }
    Ok(false)
}

fn find_siblings_into(
    doc: &Document,
    siblings: &[NodeId],
    part: &SelectorPart,
    results: &mut Vec<NodeId>,
    state_index: &HashMap<NodeId, TraversalState>,
    visibility: &NonOutputIndex,
    scope: &NonOutputScope<'_>,
) -> Result<Option<(usize, NodeId)>, QueryError> {
    let default_state = create_traversal_state();
    let mut last_match = None;
    for (index, &sibling) in siblings.iter().enumerate() {
        let previous_count = results.len();
        let state = state_index.get(&sibling).unwrap_or(&default_state);
        if match_node(
            doc,
            sibling,
            part,
            region_of(state),
            &state.properties,
            state_index,
            visibility,
            scope,
        )? {
            results.push(sibling);
        }
        if is_block(doc, sibling) {
            find_descendants_into(
                doc,
                &doc.node(sibling).children,
                part,
                results,
                state_index,
                visibility,
                scope,
            )?;
        }
        if results.len() > previous_count {
            last_match = Some((index, results[results.len() - 1]));
        }
    }
    Ok(last_match)
}

struct SiblingTail {
    start: usize,
    last_match: Option<(usize, NodeId)>,
}

#[derive(Clone, Copy)]
enum SpanHit {
    Match,
    Miss,
    Reached,
}

fn subtree_has_match_before_or_at(
    doc: &Document,
    block: NodeId,
    target: NodeId,
    inner: &SelectorPart,
    state_index: &HashMap<NodeId, TraversalState>,
    visibility: &NonOutputIndex,
    scope: &NonOutputScope<'_>,
) -> Result<SpanHit, QueryError> {
    let default_state = create_traversal_state();
    for &child in &doc.node(block).children.clone() {
        if child == target {
            let state = state_index.get(&child).unwrap_or(&default_state);
            return if match_node(
                doc,
                child,
                inner,
                region_of(state),
                &state.properties,
                state_index,
                visibility,
                scope,
            )? {
                Ok(SpanHit::Match)
            } else {
                Ok(SpanHit::Reached)
            };
        }
        let state = state_index.get(&child).unwrap_or(&default_state);
        if match_node(
            doc,
            child,
            inner,
            region_of(state),
            &state.properties,
            state_index,
            visibility,
            scope,
        )? {
            return Ok(SpanHit::Match);
        }
        if is_block(doc, child) {
            let sub = subtree_has_match_before_or_at(
                doc,
                child,
                target,
                inner,
                state_index,
                visibility,
                scope,
            )?;
            if !matches!(sub, SpanHit::Miss) {
                return Ok(sub);
            }
        }
    }
    Ok(SpanHit::Miss)
}

struct AnchorEntry {
    index: usize,
    first_boundary: usize,
}

pub fn query(doc: &Document, selector_str: &str) -> Result<Vec<NodeId>, QueryError> {
    query_with_prose_scope(doc, selector_str, false)
}

pub(crate) fn query_in_document_order(
    doc: &Document,
    selector_str: &str,
) -> Result<Vec<NodeId>, QueryError> {
    let groups = parse_selector(selector_str)?;
    let matches = select_groups(doc, &groups, false)?;
    // Read gives structural selections saved-file order. Text selector arms
    // still control the order of individual runs, including tracked changes.
    if groups.len() <= 1
        || groups
            .iter()
            .any(|arm| arm.last().and_then(|part| part.tag.as_deref()) == Some("text"))
    {
        return Ok(unique_in_arm_order(matches));
    }

    // Resolve every arm's positional filters before merging. Node IDs follow
    // allocation order, so use the tree when a union combines several arms.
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

pub(crate) fn query_with_prose_scope(
    doc: &Document,
    selector_str: &str,
    prose_targets: bool,
) -> Result<Vec<NodeId>, QueryError> {
    let groups = parse_selector(selector_str)?;
    Ok(unique_in_arm_order(select_groups(
        doc,
        &groups,
        prose_targets,
    )?))
}

fn select_groups(
    doc: &Document,
    groups: &Selector,
    prose_targets: bool,
) -> Result<Vec<Vec<NodeId>>, QueryError> {
    query_groups(
        doc,
        groups,
        &NonOutputIndex::new(doc, doc.root()),
        prose_targets,
    )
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
    prose_targets: bool,
) -> Result<Vec<Vec<NodeId>>, QueryError> {
    let root = doc.root();
    let root_children = doc.node(root).children.clone();
    let state_index = build_traversal_state_index(doc, root);

    let needs_index = groups.iter().any(|g| {
        g.iter().any(|p| {
            p.combinator == Some(Combinator::Sibling)
                || p.pseudos
                    .iter()
                    .any(|ps| ps.name == PseudoName::Adjacent || ps.name == PseudoName::Until)
        })
    });
    let parent_index = if needs_index {
        Some(build_parent_index(doc, root))
    } else {
        None
    };
    let parent_map = if groups.iter().any(|g| {
        g.iter()
            .any(|p| p.pseudos.iter().any(|ps| ps.name == PseudoName::Until))
    }) {
        Some(build_parent_map(doc, root))
    } else {
        None
    };

    let mut results = Vec::new();

    for group in groups {
        let mut current_nodes: Vec<NodeId> = root_children.clone();
        let mut sibling_anchors: Vec<NodeId> = Vec::new();
        let scope = &group_non_output_scope(group);

        for (i, part) in group.iter().enumerate() {
            let mut next_nodes: Vec<NodeId> = Vec::new();

            if part.combinator == Some(Combinator::Sibling) {
                let first_result_filter = part.pseudos.iter().find(|p| {
                    matches!(
                        p.name,
                        PseudoName::First
                            | PseudoName::Last
                            | PseudoName::NthMatch
                            | PseudoName::Adjacent
                            | PseudoName::Until
                    )
                });
                let last_only = first_result_filter.is_some_and(|p| p.name == PseudoName::Last);
                // Later positional filters may observe repeats. An immediate :last only
                // needs the final match from each anchor, in anchor order.
                let skip_overlaps = last_only
                    || !group[i..]
                        .iter()
                        .flat_map(|step| &step.pseudos)
                        .any(|p| matches!(p.name, PseudoName::Last | PseudoName::NthMatch));
                let mut scanned_tails = HashMap::new();
                let mut last_result = None;
                for &anchor in &current_nodes {
                    let Some(ctx) =
                        get_sibling_context_fast(doc, anchor, root, parent_index.as_ref())
                    else {
                        continue;
                    };
                    let siblings = &doc.node(ctx.parent).children;
                    let start = ctx.index + 1;
                    let tail = skip_overlaps.then(|| {
                        scanned_tails.entry(ctx.parent).or_insert(SiblingTail {
                            start: siblings.len(),
                            last_match: None,
                        })
                    });
                    let end = tail.as_ref().map_or(siblings.len(), |tail| tail.start);
                    let mut new_last = None;
                    if start < end {
                        new_last = find_siblings_into(
                            doc,
                            &siblings[start..end],
                            part,
                            &mut next_nodes,
                            &state_index,
                            visibility,
                            scope,
                        )?;
                    }
                    if let Some(tail) = tail {
                        tail.start = end.min(start);
                        if last_only {
                            // Newly scanned siblings precede the cached tail. Keep visiting
                            // them in order so candidate matching reports the same errors.
                            tail.last_match = tail
                                .last_match
                                .or(new_last.map(|(index, node)| (start + index, node)));
                            if let Some((index, node)) = tail.last_match
                                && start <= index
                            {
                                last_result = Some(node);
                            }
                            next_nodes.clear();
                        }
                    }
                }
                next_nodes.extend(last_result);
                sibling_anchors.clone_from(&current_nodes);
            } else if i == 0 {
                next_nodes =
                    find_descendants(doc, &current_nodes, part, &state_index, visibility, scope)?;
            } else {
                for &cn in &current_nodes {
                    if is_block(doc, cn) {
                        next_nodes.extend(find_descendants(
                            doc,
                            &doc.node(cn).children.clone(),
                            part,
                            &state_index,
                            visibility,
                            scope,
                        )?);
                    }
                }
            }

            for p in &part.pseudos {
                if p.name == PseudoName::First && !next_nodes.is_empty() {
                    next_nodes = vec![next_nodes[0]];
                } else if p.name == PseudoName::Last && !next_nodes.is_empty() {
                    let last = next_nodes[next_nodes.len() - 1];
                    next_nodes = vec![last];
                } else if p.name == PseudoName::NthMatch
                    && let Some(ref arg) = p.arg_raw
                {
                    if let Some((a, b)) = parse_nth_match_formula(arg) {
                        let a = i64::from(a);
                        let b = i64::from(b);
                        next_nodes = next_nodes
                            .into_iter()
                            .enumerate()
                            .filter(|(idx, _)| {
                                let n = (*idx as i64) + 1;
                                if a == 0 {
                                    n == b
                                } else {
                                    let difference = n - b;
                                    difference % a == 0 && difference / a >= 0
                                }
                            })
                            .map(|(_, id)| id)
                            .collect();
                    } else {
                        next_nodes.clear();
                    }
                } else if p.name == PseudoName::Adjacent
                    && let Some(ref arg) = p.arg_raw
                {
                    let inner = parse_selector_part(arg, true)?;
                    let inner_scope = inner_non_output_scope(scope, &inner);
                    let default_state = create_traversal_state();
                    let mut kept = Vec::new();
                    for &n in &next_nodes {
                        if adjacent_matches(
                            doc,
                            n,
                            root,
                            &inner,
                            parent_index.as_ref(),
                            &state_index,
                            visibility,
                            &inner_scope,
                            &default_state,
                        )? {
                            kept.push(n);
                        }
                    }
                    next_nodes = kept;
                } else if p.name == PseudoName::Until
                    && let Some(ref arg) = p.arg_raw
                {
                    let inner = parse_selector_part(arg, true)?;
                    if !sibling_anchors.is_empty()
                        && let Some(ref pmap) = parent_map
                    {
                        let inner_scope = inner_non_output_scope(scope, &inner);
                        let mut anchor_groups: HashMap<NodeId, Vec<AnchorEntry>> = HashMap::new();
                        for &anchor in &sibling_anchors {
                            if let Some(a_ctx) =
                                get_sibling_context_fast(doc, anchor, root, parent_index.as_ref())
                            {
                                anchor_groups
                                    .entry(a_ctx.parent)
                                    .or_default()
                                    .push(AnchorEntry {
                                        index: a_ctx.index,
                                        first_boundary: usize::MAX,
                                    });
                            }
                        }
                        for list in anchor_groups.values_mut() {
                            list.sort_by_key(|e| e.index);
                        }
                        let default_state = create_traversal_state();
                        for (parent, list) in anchor_groups.iter_mut() {
                            let pc = &doc.node(*parent).children;
                            let mut is_b = vec![false; pc.len()];
                            for (ii, &sib) in pc.iter().enumerate() {
                                let st = state_index.get(&sib).unwrap_or(&default_state);
                                if match_node(
                                    doc,
                                    sib,
                                    &inner,
                                    region_of(st),
                                    &st.properties,
                                    &state_index,
                                    visibility,
                                    &inner_scope,
                                )? {
                                    is_b[ii] = true;
                                    continue;
                                }
                                if is_block(doc, sib)
                                    && !find_descendants(
                                        doc,
                                        &doc.node(sib).children,
                                        &inner,
                                        &state_index,
                                        visibility,
                                        &inner_scope,
                                    )?
                                    .is_empty()
                                {
                                    is_b[ii] = true;
                                }
                            }
                            let mut next_b = usize::MAX;
                            let mut anchors = list.iter_mut().rev().peekable();
                            for i in (0..pc.len()).rev() {
                                while let Some(entry) = anchors.next_if(|entry| entry.index == i) {
                                    entry.first_boundary = next_b;
                                }
                                if is_b[i] {
                                    next_b = i;
                                }
                            }
                        }
                        let mut kept = Vec::new();
                        for &n in &next_nodes {
                            if until_keep(
                                doc,
                                n,
                                root,
                                &inner,
                                &anchor_groups,
                                pmap,
                                parent_index.as_ref(),
                                &state_index,
                                visibility,
                                &inner_scope,
                            )? {
                                kept.push(n);
                            }
                        }
                        next_nodes = kept;
                    }
                }
            }

            current_nodes = next_nodes;
            if current_nodes.is_empty() {
                break;
            }
        }

        if prose_targets {
            // Preserve the selector's positional result before applying edit scope.
            current_nodes.retain(|&node| scope.permits(doc, visibility, node));
        }
        results.push(current_nodes);
    }

    Ok(results)
}

#[allow(clippy::too_many_arguments)] // Deno :until nearest-anchor walk
fn until_keep(
    doc: &Document,
    n: NodeId,
    root: NodeId,
    inner: &SelectorPart,
    anchor_groups: &HashMap<NodeId, Vec<AnchorEntry>>,
    parent_map: &HashMap<NodeId, Option<NodeId>>,
    parent_index: Option<&HashMap<NodeId, SiblingCtx>>,
    state_index: &HashMap<NodeId, TraversalState>,
    visibility: &NonOutputIndex,
    scope: &NonOutputScope<'_>,
) -> Result<bool, QueryError> {
    let mut cur = n;
    let default_state = create_traversal_state();
    loop {
        let parent = parent_map.get(&cur).copied().flatten();
        let Some(parent) = parent else {
            break;
        };
        if let Some(list) = anchor_groups.get(&parent)
            && let Some(cur_ctx) = get_sibling_context_fast(doc, cur, root, parent_index)
        {
            let mut lo = 0isize;
            let mut hi = list.len() as isize - 1;
            let mut best = -1isize;
            while lo <= hi {
                let mid = (lo + hi) >> 1;
                if list[mid as usize].index < cur_ctx.index {
                    best = mid;
                    lo = mid + 1;
                } else {
                    hi = mid - 1;
                }
            }
            if best != -1 {
                let entry = &list[best as usize];
                if entry.first_boundary < cur_ctx.index {
                    return Ok(false);
                }
                let c_state = state_index.get(&cur).unwrap_or(&default_state);
                if match_node(
                    doc,
                    cur,
                    inner,
                    region_of(c_state),
                    &c_state.properties,
                    state_index,
                    visibility,
                    scope,
                )? {
                    return Ok(false);
                }
                if cur != n
                    && matches!(
                        subtree_has_match_before_or_at(
                            doc,
                            cur,
                            n,
                            inner,
                            state_index,
                            visibility,
                            scope,
                        )?,
                        SpanHit::Match
                    )
                {
                    return Ok(false);
                }
                return Ok(true);
            }
        }
        cur = parent;
    }
    Ok(true)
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
