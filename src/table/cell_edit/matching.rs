//! Resolve the identities of the insets in an edited cell. A position
//! can be used once. Group equal values across the entire cell, even
//! when the edit moves them between paragraphs.

use super::{Position, Target, old_atom, old_inset};
use crate::ast::Document;
use crate::query::query;
use crate::table::{
    TableError,
    cell::{self, CellSource, Inline, SourceKind},
};
use serde_json::{Map, Value};
use std::collections::{BTreeSet, HashMap, HashSet};

type Fields = Map<String, Value>;
type Groups<'a> = HashMap<&'a Fields, Group>;

#[derive(Default)]
struct Group {
    saved: usize,
    wanted: usize,
    available: BTreeSet<Position>,
    interchangeable: bool,
}

fn inline(source: &CellSource, position: Position) -> &Inline {
    old_inset(source, position).inline.as_ref().unwrap()
}

fn requests(targets: &mut [Target]) -> impl Iterator<Item = (&Inline, &mut Option<Position>)> {
    targets.iter_mut().filter_map(|item| match item {
        Target::Inset {
            value: Some(value),
            original,
        } => Some((&*value, original)),
        _ => None,
    })
}

pub(super) fn match_insets(
    doc: &Document,
    source: &CellSource,
    targets: &mut [Vec<Target>],
) -> Result<(), TableError> {
    let mut groups = Groups::new();
    let mut saved = Vec::new();
    for (paragraph, body) in source.paragraphs.iter().enumerate() {
        let mut positions = Vec::new();
        for (atom, part) in body.atoms.iter().enumerate() {
            if let SourceKind::Inset(inset) = &part.kind
                && !part.state.is_deleted()
                && let Some(value) = &inset.inline
            {
                let position = Position { paragraph, atom };
                positions.push(position);
                let group = groups.entry(&value.fields).or_default();
                group.saved += 1;
                group.available.insert(position);
            }
        }
        saved.push(positions);
    }
    explicit(doc, source, &saved, &mut groups, targets)?;
    for (positions, items) in saved.iter().zip(&mut *targets) {
        reserve_unique_slots(source, positions, &mut groups, items);
    }

    match_values(doc, source, &mut groups, targets)?;
    match_edits(doc, source, &saved, &groups, targets)
}

fn match_values(
    doc: &Document,
    source: &CellSource,
    groups: &mut Groups<'_>,
    targets: &mut [Vec<Target>],
) -> Result<(), TableError> {
    // Count the remaining requests before assigning any identical values.
    let mut by_kind = HashMap::new();
    for group in groups.values() {
        if let Some(&first) = group.available.first() {
            *by_kind.entry(inline(source, first).key).or_insert(0) += group.available.len();
        }
    }
    for (value, original) in targets.iter_mut().flat_map(|items| requests(items)) {
        if original.is_none()
            && let Some(group) = groups.get_mut(&value.fields)
        {
            group.wanted += 1;
        }
    }
    for (paragraph, items) in targets.iter_mut().enumerate() {
        for (value, original) in requests(items) {
            if original.is_some() {
                continue;
            }
            let Some(group) = groups.get_mut(&value.fields) else {
                continue;
            };
            let Some(&first) = group.available.first() else {
                continue;
            };
            if group.wanted < group.available.len() && !group.interchangeable {
                check_settings(doc, source, group.available.iter().copied())?;
                group.interchangeable = true;
            }
            let remaining = by_kind.get_mut(value.key).unwrap();
            if group.wanted > group.available.len() && *remaining > group.available.len() {
                return Err(TableError::new(
                    "INVALID_CONTEXT",
                    "More than one requested run could reuse this inset. Include the reported at on the run that should keep its LyX settings.",
                ).with_at(old_inset(source, first).at.clone()));
            }
            let chosen = group
                .available
                .range(Position::paragraph(paragraph))
                .next()
                .copied()
                .unwrap_or(first);
            group.available.remove(&chosen);
            group.wanted -= 1;
            *remaining -= 1;
            *original = Some(chosen);
        }
    }

    Ok(())
}

fn match_edits(
    doc: &Document,
    source: &CellSource,
    saved: &[Vec<Position>],
    groups: &Groups<'_>,
    targets: &mut [Vec<Target>],
) -> Result<(), TableError> {
    // A changed value can inherit settings from an unclaimed inset of
    // its kind in this paragraph, in source order.
    for (paragraph, items) in targets.iter_mut().enumerate() {
        let mut slots: HashMap<_, Vec<_>> = HashMap::new();
        for &position in saved.get(paragraph).into_iter().flatten().rev() {
            let value = inline(source, position);
            if groups[&value.fields].available.contains(&position) {
                slots.entry(value.key).or_default().push(position);
            }
        }
        let mut checked = HashSet::new();
        for (value, original) in requests(items) {
            if original.is_none()
                && let Some(chosen) = slots.get_mut(value.key).and_then(Vec::pop)
            {
                let fields = &inline(source, chosen).fields;
                if checked.insert(fields) {
                    let candidates = groups[fields]
                        .available
                        .range(Position::paragraph(paragraph));
                    check_settings(doc, source, candidates.copied())?;
                }
                *original = Some(chosen);
            }
            if original.is_none_or(|position| inline(source, position).fields != value.fields) {
                value.validate_edit()?;
            }
        }
    }
    Ok(())
}

impl Position {
    fn paragraph(paragraph: usize) -> std::ops::Range<Self> {
        Self { paragraph, atom: 0 }..Self {
            paragraph: paragraph + 1,
            atom: 0,
        }
    }
}

// Several SpecialChar fragments can share a text node and therefore
// the same address. Opaque runs must match both that address and value.
fn explicit(
    doc: &Document,
    source: &CellSource,
    saved: &[Vec<Position>],
    groups: &mut Groups<'_>,
    targets: &mut [Vec<Target>],
) -> Result<(), TableError> {
    let mut addresses = None;
    for (value, original) in targets.iter_mut().flat_map(|items| requests(items)) {
        let Some(at) = value.at.as_deref() else {
            if value.opaque() {
                return Err(TableError::new(
                    "INVALID_CONTEXT",
                    "Pass an existing inset back with its at selector.",
                ));
            }
            continue;
        };
        let by_address = addresses.get_or_insert_with(|| {
            let mut entries: HashMap<_, Vec<_>> = HashMap::new();
            for &position in saved.iter().flatten().rev() {
                let item = old_inset(source, position);
                let old = inline(source, position);
                entries
                    .entry((item.at.as_str(), old.opaque().then_some(&old.fields)))
                    .or_default()
                    .push(position);
            }
            entries
        });
        let mut claim = |position| {
            groups
                .get_mut(&inline(source, position).fields)
                .unwrap()
                .available
                .remove(&position)
        };
        let mut found = None;
        if let Some(slots) = by_address.get_mut(&(at, value.opaque().then_some(&value.fields))) {
            while let Some(position) = slots.pop() {
                if claim(position) {
                    found = Some(position);
                    break;
                }
            }
        }
        // A caller can also provide a different selector resolving to
        // exactly one editable inset.
        if found.is_none()
            && !value.opaque()
            && let Ok(hits) = query(doc, at)
            && let [node] = hits.as_slice()
        {
            found = saved.iter().flatten().copied().find(|&position| {
                old_inset(source, position).node == *node
                    && !inline(source, position).opaque()
                    && claim(position)
            });
        }
        *original = Some(found.ok_or_else(|| {
            TableError::new(
                "INVALID_CONTEXT",
                "Use each inset's current at selector from this cell's data once.",
            )
            .with_at(at.to_owned())
        })?);
    }
    Ok(())
}

// Inserting a Formula need not shift the identities of adjacent Graphics.
fn reserve_unique_slots(
    source: &CellSource,
    positions: &[Position],
    groups: &mut Groups<'_>,
    items: &mut [Target],
) {
    for &key in cell::INSET_KEYS {
        let saved: Vec<_> = positions
            .iter()
            .copied()
            .filter(|&p| inline(source, p).key == key)
            .collect();
        let desired: Vec<_> = requests(items)
            .filter(|(value, _)| value.key == key)
            .collect();
        if saved.len() == desired.len() {
            for ((value, original), position) in desired.into_iter().zip(saved) {
                let old = inline(source, position);
                if original.is_none()
                    && old.fields == value.fields
                    && let Some(group) = groups.get_mut(&old.fields)
                    && group.saved == 1
                    && group.available.remove(&position)
                {
                    *original = Some(position);
                }
            }
        }
    }
}

fn check_settings(
    doc: &Document,
    source: &CellSource,
    mut positions: impl Iterator<Item = Position>,
) -> Result<(), TableError> {
    if let Some(first) = positions.next()
        && positions.any(|position| {
            old_atom(source, first).state != old_atom(source, position).state
                || !cell::same_subtree(
                    doc,
                    old_inset(source, first).node,
                    old_inset(source, position).node,
                )
        })
    {
        return Err(TableError::new(
            "INVALID_CONTEXT",
            "Matching insets have different LyX settings or changes. Read this grid again and pass the desired inset's at selector.",
        ));
    }
    Ok(())
}
