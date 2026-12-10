//! Prepare cell edits against the accepted view, then emit LyX change regions.

use super::TableError;
use super::cell::{
    self, Cell, CellSource, Inline, Paragraph, Run, SeenInset, SourceAtom, SourceKind,
};
use crate::ast::{Document, NodeId, alloc_block, alloc_prop};
use crate::inline_inset::prose_nodes;
use crate::query::query;
use crate::tracked_changes::{
    RegionState, has_tracked_changes, place_inset_in_rewrite, trim_common_affixes,
};
use std::collections::HashSet;
use std::ops::Range;

pub(super) type Tracking<'a> = Option<(i32, &'a str)>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Position {
    paragraph: usize,
    atom: usize,
}

enum Target {
    Text(String),
    Inset {
        value: Option<Inline>,
        original: Option<Position>,
    },
}

impl Target {
    fn original(&self) -> Option<Position> {
        match self {
            Self::Inset { original, .. } => *original,
            Self::Text(_) => None,
        }
    }
}

struct Piece {
    state: RegionState,
    kind: PieceKind,
}

enum PieceKind {
    Text(String),
    Node(NodeId),
    Property(NodeId),
    CloneInset(NodeId),
    SpecialChar(String),
    NewInset(Inline, Option<NodeId>),
    Break(Option<NodeId>),
}

pub(super) struct CellEdit {
    layouts: Vec<NodeId>,
    pieces: Vec<Piece>,
    end: RegionState,
    pub(super) moved: Vec<String>,
}

pub(super) fn prepare(
    doc: &Document,
    cell_id: NodeId,
    source: &CellSource,
    runs: Cell,
    allows_paragraphs: bool,
    tracking: Tracking<'_>,
) -> Result<Option<CellEdit>, TableError> {
    if unchanged(doc, source, &runs) {
        return Ok(None);
    }
    let mut targets: Vec<Vec<Target>> = cell::paragraphs(runs)
        .into_iter()
        .map(|runs| runs.into_iter().map(target).collect())
        .collect();
    let old_count = source.paragraphs.len();
    let new_count = targets.len();
    if new_count != old_count {
        let plain = source.layouts.iter().all(|node| {
            doc.node(cell_id).children.contains(node)
                && matches!(&doc.node(*node).kind,
                    crate::ast::NodeKind::Block { args, .. } if args.as_deref() == Some("Plain Layout"))
        });
        if !plain || (new_count > old_count && !allows_paragraphs) {
            return Err(TableError::new(
                "INVALID_CONTEXT",
                "This cell cannot change its paragraph count. Use Plain Layout paragraphs in a cell that supports multiple paragraphs in LyX.",
            ));
        }
        if let Some(inset) = source
            .paragraphs
            .iter()
            .skip(new_count)
            .flat_map(|paragraph| paragraph.atoms.iter())
            .find_map(|atom| match &atom.kind {
                SourceKind::Inset(inset)
                    if inset.inline.is_none()
                        && (!atom.state.is_deleted() || tracking.is_none()) =>
                {
                    Some(inset)
                }
                _ => None,
            })
        {
            return Err(TableError::new(
                "INVALID_CONTEXT",
                format!("This paragraph holds an inset with status ({}). Move the inset in LyX before removing the paragraph.", inset.kind),
            ).with_at(inset.at.clone()));
        }
    }
    match_insets(doc, source, &mut targets)?;
    let mut moved = Vec::new();
    for (index, target) in targets.iter_mut().enumerate() {
        if let Some(paragraph) = source.paragraphs.get(index) {
            place_omitted(index, paragraph, target, &mut moved);
        }
    }

    let empty = Paragraph::default();
    let mut pieces = Vec::new();
    for index in 0..old_count.max(new_count) {
        let paragraph = source.paragraphs.get(index).unwrap_or(&empty);
        let target = targets.get(index).map(Vec::as_slice).unwrap_or(&[]);
        edit_paragraph(doc, source, index, paragraph, target, tracking, &mut pieces)?;
        if let Some(split) = &paragraph.next {
            if index + 1 < new_count {
                pieces.push(keep(split));
            } else if let Some(state) = remove(&split.state, tracking) {
                pieces.push(Piece {
                    state,
                    ..keep(split)
                });
            }
        } else if index + 1 < new_count {
            pieces.push(Piece {
                state: inserted(tracking),
                kind: PieceKind::Break(None),
            });
        }
    }
    Ok(Some(CellEdit {
        layouts: source.layouts.clone(),
        pieces,
        end: source.last_state.clone(),
        moved,
    }))
}

fn unchanged(doc: &Document, source: &CellSource, requested: &Cell) -> bool {
    let current = source.runs(doc);
    let mut insets = source
        .insets()
        .filter(|(atom, inset)| !atom.state.is_deleted() && inset.inline.is_some());
    current.len() == requested.len()
        && current
            .iter()
            .zip(requested)
            .all(|(old, new)| match (old, new) {
                (Run::Text(old), Run::Text(new)) => old == new,
                (Run::Inline(old), Run::Inline(new)) => {
                    let at = &insets
                        .next()
                        .expect("one source inset per projected run")
                        .1
                        .at;
                    old.fields == new.fields
                        && new.at.as_ref().is_none_or(|expected| expected == at)
                }
                _ => false,
            })
}

fn target(run: Run) -> Target {
    match run {
        Run::Text(text) => Target::Text(text),
        Run::Inline(value) => Target::Inset {
            value: Some(value),
            original: None,
        },
    }
}

fn old_atom(source: &CellSource, position: Position) -> &SourceAtom {
    &source.paragraphs[position.paragraph].atoms[position.atom]
}

fn old_inset(source: &CellSource, position: Position) -> &SeenInset {
    let SourceKind::Inset(inset) = &old_atom(source, position).kind else {
        unreachable!("inset position points at an inset")
    };
    inset
}

fn match_insets(
    doc: &Document,
    source: &CellSource,
    targets: &mut [Vec<Target>],
) -> Result<(), TableError> {
    let mut available: Vec<_> = source
        .paragraphs
        .iter()
        .enumerate()
        .flat_map(|(paragraph, body)| {
            body.atoms
                .iter()
                .enumerate()
                .filter_map(move |(atom, part)| match &part.kind {
                    SourceKind::Inset(inset)
                        if !part.state.is_deleted() && inset.inline.is_some() =>
                    {
                        Some(Position { paragraph, atom })
                    }
                    _ => None,
                })
        })
        .collect();
    let saved_positions = available.clone();

    // Honor supplied identities before matching similar-looking runs.
    for item in targets.iter_mut().flatten() {
        let Target::Inset {
            value: Some(value),
            original,
        } = item
        else {
            continue;
        };
        if let Some(at) = &value.at {
            let slot = available
                .iter()
                .position(|&position| {
                    let inset = old_inset(source, position);
                    let old = inset.inline.as_ref().unwrap();
                    &inset.at == at
                        && old.opaque() == value.opaque()
                        && (!value.opaque() || old.fields == value.fields)
                })
                .or_else(|| {
                    if value.opaque() {
                        return None;
                    }
                    let hits = query(doc, at).ok()?;
                    let [node] = hits.as_slice() else { return None };
                    available.iter().position(|&position| {
                        let inset = old_inset(source, position);
                        inset.node == *node && !inset.inline.as_ref().unwrap().opaque()
                    })
                })
                .ok_or_else(|| {
                    TableError::new(
                        "INVALID_CONTEXT",
                        "Use each inset's current at selector from this cell's data once.",
                    )
                    .with_at(at.clone())
                })?;
            *original = Some(available.remove(slot));
        } else if value.opaque() {
            return Err(TableError::new(
                "INVALID_CONTEXT",
                "Pass an existing inset back with its at selector.",
            ));
        }
    }

    // Reserve unchanged slots within each inset kind. Adding or removing a
    // Formula must not shift the identities of the Graphics runs beside it.
    for (paragraph, items) in targets.iter_mut().enumerate() {
        for &key in cell::INSET_KEYS {
            let saved: Vec<_> = saved_positions
                .iter()
                .copied()
                .filter(|&position| {
                    position.paragraph == paragraph
                        && old_inset(source, position).inline.as_ref().unwrap().key == key
                })
                .collect();
            let desired: Vec<_> = items
                .iter_mut()
                .filter_map(|item| match item {
                    Target::Inset {
                        value: Some(value),
                        original,
                    } if value.key == key => Some((value, original)),
                    _ => None,
                })
                .collect();
            if saved.len() != desired.len() {
                continue;
            }
            for ((value, original), position) in desired.into_iter().zip(saved) {
                if original.is_none()
                    && old_inset(source, position).inline.as_ref().unwrap().fields == value.fields
                    && !saved_positions.iter().any(|&other| {
                        other != position
                            && old_inset(source, other).inline.as_ref().unwrap().fields
                                == value.fields
                    })
                    && let Some(slot) = available.iter().position(|&old| old == position)
                {
                    *original = Some(available.remove(slot));
                }
            }
        }
    }

    // Prefer an unchanged value even if another run of its kind is edited nearby.
    for paragraph in 0..targets.len() {
        for index in 0..targets[paragraph].len() {
            let Target::Inset {
                value: Some(value),
                original: None,
            } = &targets[paragraph][index]
            else {
                continue;
            };
            let candidates: Vec<_> = available
                .iter()
                .copied()
                .filter(|&position| {
                    old_inset(source, position).inline.as_ref().unwrap().fields == value.fields
                })
                .collect();
            if candidates.is_empty() {
                continue;
            }
            let remaining = targets.iter().flatten().filter(|item| {
                matches!(item, Target::Inset { value: Some(other), original: None } if other.fields == value.fields)
            }).count();
            if remaining < candidates.len() && distinct(doc, source, &candidates) {
                return Err(ambiguous_inset());
            }
            if remaining > candidates.len()
                && available.iter().any(|&position| {
                    let other = old_inset(source, position).inline.as_ref().unwrap();
                    other.key == value.key && other.fields != value.fields
                })
            {
                return Err(TableError::new(
                    "INVALID_CONTEXT",
                    "More than one requested run could reuse this inset. Include the reported at on the run that should keep its LyX settings.",
                ).with_at(old_inset(source, candidates[0]).at.clone()));
            }
            let chosen = candidates
                .iter()
                .copied()
                .find(|position| position.paragraph == paragraph)
                .unwrap_or(candidates[0]);
            available.retain(|&position| position != chosen);
            if let Target::Inset { original, .. } = &mut targets[paragraph][index] {
                *original = Some(chosen);
            }
        }
    }

    for (paragraph, items) in targets.iter_mut().enumerate() {
        for item in items {
            let Target::Inset {
                value: Some(value),
                original,
            } = item
            else {
                continue;
            };
            if original.is_none() {
                let candidates: Vec<_> = available
                    .iter()
                    .copied()
                    .filter(|&position| {
                        position.paragraph == paragraph
                            && old_inset(source, position).inline.as_ref().unwrap().key == value.key
                    })
                    .collect();
                if let Some(&chosen) = candidates.first() {
                    let fields = &old_inset(source, chosen).inline.as_ref().unwrap().fields;
                    let matching: Vec<_> = candidates
                        .into_iter()
                        .filter(|&position| {
                            &old_inset(source, position).inline.as_ref().unwrap().fields == fields
                        })
                        .collect();
                    if distinct(doc, source, &matching) {
                        return Err(ambiguous_inset());
                    }
                    available.retain(|&position| position != chosen);
                    *original = Some(chosen);
                }
            }
            if original.is_none_or(|position| {
                old_inset(source, position).inline.as_ref().unwrap().fields != value.fields
            }) {
                value.validate_edit()?;
            }
        }
    }
    Ok(())
}

fn distinct(doc: &Document, source: &CellSource, candidates: &[Position]) -> bool {
    let Some((&first, rest)) = candidates.split_first() else {
        return false;
    };
    rest.iter().any(|&position| {
        old_atom(source, first).state != old_atom(source, position).state
            || !cell::same_subtree(
                doc,
                old_inset(source, first).node,
                old_inset(source, position).node,
            )
    })
}

fn ambiguous_inset() -> TableError {
    TableError::new(
        "INVALID_CONTEXT",
        "Matching insets have different LyX settings or changes. Read this grid again and pass the desired inset's at selector.",
    )
}

fn place_omitted(
    paragraph: usize,
    source: &Paragraph,
    targets: &mut Vec<Target>,
    moved: &mut Vec<String>,
) {
    let anchor_pairs: Vec<_> = targets
        .iter()
        .enumerate()
        .filter_map(|(index, item)| {
            item.original()
                .filter(|position| position.paragraph == paragraph)
                .map(|position| (position.atom, index))
        })
        .collect();
    let mut placements = Vec::new();
    for (index, atom) in source.atoms.iter().enumerate() {
        let SourceKind::Inset(inset) = &atom.kind else {
            continue;
        };
        if atom.state.is_deleted() || inset.inline.is_some() {
            continue;
        }
        let before = anchor_pairs
            .iter()
            .filter(|(atom, _)| *atom < index)
            .max_by_key(|(atom, _)| atom);
        let after = anchor_pairs
            .iter()
            .filter(|(atom, _)| *atom > index)
            .min_by_key(|(atom, _)| atom);
        let old_start = before.map_or(0, |(atom, _)| atom + 1);
        let old_end = after.map_or(source.atoms.len(), |(atom, _)| *atom);
        let start = before.map_or(0, |(_, target)| target + 1);
        let end = after.map_or(targets.len(), |(_, target)| *target);
        let mut placement = None;
        if start <= end {
            let old = old_prose(&source.atoms[old_start..old_end]);
            let offset = old_prose(&source.atoms[old_start..index]).len();
            let new = target_prose(&targets[start..end]);
            let mapped = place_inset_in_rewrite(&trim_common_affixes(&old, &new), offset);
            if !mapped.ambiguous {
                placement = Some(target_offset(targets, start..end, mapped.offset));
            }
        }
        let (slot, byte) = placement.unwrap_or_else(|| {
            moved.push(inset.kind.clone());
            (targets.len(), 0)
        });
        placements.push((
            slot,
            byte,
            Position {
                paragraph,
                atom: index,
            },
        ));
    }
    if placements.is_empty() {
        return;
    }
    placements.sort_by_key(|&(slot, byte, _)| (slot, byte));
    let mut places = placements.into_iter().peekable();
    let mut result = Vec::new();
    for (index, item) in std::mem::take(targets).into_iter().enumerate() {
        let mut cursor = 0;
        while places.peek().is_some_and(|(slot, _, _)| *slot == index) {
            let (_, byte, original) = places.next().unwrap();
            if let Target::Text(text) = &item
                && byte > cursor
            {
                result.push(Target::Text(text[cursor..byte].to_owned()));
            }
            result.push(Target::Inset {
                value: None,
                original: Some(original),
            });
            cursor = byte;
        }
        match item {
            Target::Text(text) => {
                if cursor < text.len() {
                    result.push(Target::Text(text[cursor..].to_owned()));
                }
            }
            item => result.push(item),
        }
    }
    result.extend(places.map(|(_, _, original)| Target::Inset {
        value: None,
        original: Some(original),
    }));
    *targets = result;
}

fn target_offset(targets: &[Target], range: Range<usize>, mut offset: usize) -> (usize, usize) {
    if offset == 0 {
        return (range.start, 0);
    }
    let end = range.end;
    for index in range {
        if let Target::Text(text) = &targets[index] {
            if offset < text.len() {
                return (index, offset);
            }
            offset -= text.len();
            if offset == 0 {
                return (index + 1, 0);
            }
        }
    }
    (end, 0)
}

fn live_text(atom: &SourceAtom) -> Option<&str> {
    match &atom.kind {
        SourceKind::Text { text, .. } if !atom.state.is_deleted() => Some(text),
        _ => None,
    }
}

fn old_prose(atoms: &[SourceAtom]) -> String {
    atoms.iter().filter_map(live_text).collect()
}

fn target_prose(atoms: &[Target]) -> String {
    atoms
        .iter()
        .filter_map(|atom| match atom {
            Target::Text(text) => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

/// Keep as many anchors as possible in saved-file order within the chosen span.
fn ordered(pairs: &[(usize, usize)]) -> Vec<(usize, usize)> {
    let mut tails: Vec<usize> = Vec::new();
    let mut previous = vec![None; pairs.len()];
    for (index, &(_, old)) in pairs.iter().enumerate() {
        let rank = tails.partition_point(|&tail| pairs[tail].1 < old);
        if rank > 0 {
            previous[index] = Some(tails[rank - 1]);
        }
        if rank == tails.len() {
            tails.push(index);
        } else {
            tails[rank] = index;
        }
    }
    let mut result = Vec::new();
    let mut index = tails.last().copied();
    while let Some(i) = index {
        result.push(pairs[i]);
        index = previous[i];
    }
    result.reverse();
    result
}

fn edit_paragraph(
    doc: &Document,
    source: &CellSource,
    index: usize,
    paragraph: &Paragraph,
    target: &[Target],
    tracking: Tracking<'_>,
    pieces: &mut Vec<Piece>,
) -> Result<(), TableError> {
    let matches = target.iter().enumerate().filter_map(|(i, item)| {
        item.original()
            .filter(|position| position.paragraph == index)
            .map(|position| (i, position.atom))
    });
    let (inline, omitted): (Vec<_>, Vec<_>) =
        matches.partition(|&(i, _)| matches!(&target[i], Target::Inset { value: Some(_), .. }));
    let mut anchors = Vec::new();
    let mut starts = (0, 0);
    let mut omitted = omitted.into_iter().peekable();
    for anchor in ordered(&inline)
        .into_iter()
        .chain([(target.len(), paragraph.atoms.len())])
    {
        let candidates: Vec<_> = std::iter::from_fn(|| omitted.next_if(|&(new, _)| new < anchor.0))
            .filter(|&(_, old)| old >= starts.1 && old < anchor.1)
            .collect();
        anchors.extend(ordered(&candidates));
        anchors.push(anchor);
        starts = (anchor.0 + 1, anchor.1 + 1);
    }
    let kept: HashSet<_> = anchors.iter().map(|&(_, old)| old).collect();
    if let Some((author, _)) = tracking {
        for item in target {
            if let Target::Inset {
                value: None,
                original: Some(position),
            } = item
                && !kept.contains(&position.atom)
            {
                let inset = old_inset(source, *position);
                let cannot_move = match old_atom(source, *position).state {
                    RegionState::Inserted { author: other, .. } => other != author,
                    // LyX restores a deleted inset without rejecting changes inside it.
                    RegionState::Current => {
                        has_tracked_changes(doc, &doc.node(inset.node).children)
                    }
                    RegionState::Deleted { .. } => {
                        unreachable!("omitted anchors are in the accepted view")
                    }
                };
                if cannot_move {
                    return Err(TableError::new(
                        "INVALID_CONTEXT",
                        format!("Moving this {} would alter pending changes on Reject All. Edit one side of the inset at a time.", inset.kind),
                    ).with_at(inset.at.clone()));
                }
            }
        }
    }

    starts = (0, 0);
    for (new, old) in anchors {
        edit_span(
            source,
            &paragraph.atoms[starts.1..old],
            &target[starts.0..new],
            tracking,
            pieces,
        );
        if old < paragraph.atoms.len() {
            let atom = &paragraph.atoms[old];
            let item = &target[new];
            if changed(source, item) {
                if let Some(state) = remove(&atom.state, tracking) {
                    pieces.push(Piece {
                        state,
                        ..keep(atom)
                    });
                }
                pieces.push(insert_inset(source, item, tracking));
            } else {
                pieces.push(keep(atom));
            }
        }
        starts = (new + 1, old + 1);
    }
    Ok(())
}

fn changed(source: &CellSource, item: &Target) -> bool {
    matches!(item, Target::Inset { value: Some(value), original: Some(position) }
        if value.fields != old_inset(source, *position).inline.as_ref().unwrap().fields)
}

fn edit_span(
    source: &CellSource,
    old: &[SourceAtom],
    new: &[Target],
    tracking: Tracking<'_>,
    pieces: &mut Vec<Piece>,
) {
    let before = old_prose(old);
    let after = target_prose(new);
    let edge_old = |reverse: bool| {
        let eligible = |part: &&SourceAtom| {
            part.state.is_deleted() || !matches!(part.kind, SourceKind::Inset(_))
        };
        if reverse {
            old.iter()
                .rev()
                .take_while(eligible)
                .filter_map(live_text)
                .map(str::len)
                .sum::<usize>()
        } else {
            old.iter()
                .take_while(eligible)
                .filter_map(live_text)
                .map(str::len)
                .sum::<usize>()
        }
    };
    let edge_new = |reverse| {
        let item = if reverse { new.last() } else { new.first() };
        match item {
            Some(Target::Text(text)) => text.len(),
            _ => 0,
        }
    };
    let prefix = trim_common_affixes(&before, &after)
        .prefix_bytes
        .min(edge_old(false))
        .min(edge_new(false));
    let suffix = before[prefix..]
        .chars()
        .rev()
        .zip(after[prefix..].chars().rev())
        .take_while(|(left, right)| left == right)
        .map(|(c, _)| c.len_utf8())
        .sum::<usize>()
        .min(edge_old(true))
        .min(edge_new(true));
    let old_end = before.len() - suffix;
    let new_end = after.len() - suffix;
    let mut middle = Vec::new();
    let mut offset = 0;
    for item in new {
        match item {
            Target::Text(text) => {
                let next = offset + text.len();
                let start = prefix.max(offset);
                let end = new_end.min(next);
                if start < end {
                    middle.push(Piece {
                        state: inserted(tracking),
                        kind: PieceKind::Text(text[start - offset..end - offset].into()),
                    });
                }
                offset = next;
            }
            Target::Inset { .. } => middle.push(insert_inset(source, item, tracking)),
        }
    }

    offset = 0;
    for atom in old {
        if let Some(text) = live_text(atom) {
            let next = offset + text.len();
            if text.is_empty() {
                pieces.push(keep(atom));
            }
            let kept_prefix = prefix.clamp(offset, next);
            let kept_suffix = old_end.clamp(offset, next);
            push_text_slice(pieces, atom, text, 0..kept_prefix - offset, &atom.state);
            if let Some(state) = remove(&atom.state, tracking) {
                push_text_slice(
                    pieces,
                    atom,
                    text,
                    kept_prefix - offset..kept_suffix - offset,
                    &state,
                );
            }
            if kept_suffix < next {
                pieces.append(&mut middle);
                push_text_slice(
                    pieces,
                    atom,
                    text,
                    kept_suffix - offset..text.len(),
                    &atom.state,
                );
            }
            offset = next;
        } else if matches!(&atom.kind, SourceKind::Inset(_)) {
            if let Some(state) = remove(&atom.state, tracking) {
                pieces.push(Piece {
                    state,
                    ..keep(atom)
                });
            }
        } else {
            pieces.push(keep(atom));
        }
    }
    pieces.append(&mut middle);
}

fn push_text_slice(
    pieces: &mut Vec<Piece>,
    atom: &SourceAtom,
    text: &str,
    range: Range<usize>,
    state: &RegionState,
) {
    if !range.is_empty() {
        let kind = if range.len() == text.len() {
            keep(atom).kind
        } else {
            PieceKind::Text(text[range].into())
        };
        pieces.push(Piece {
            state: state.clone(),
            kind,
        });
    }
}

fn keep(atom: &SourceAtom) -> Piece {
    let kind = match &atom.kind {
        SourceKind::Text { text, node } => {
            node.map_or_else(|| PieceKind::Text(text.clone()), PieceKind::Node)
        }
        SourceKind::Inset(inset) => inset
            .fragment
            .as_ref()
            .map_or(PieceKind::Node(inset.node), |value| {
                PieceKind::SpecialChar(value.clone())
            }),
        SourceKind::Property(node) => PieceKind::Property(*node),
        SourceKind::Break(next) => PieceKind::Break(Some(*next)),
    };
    Piece {
        state: atom.state.clone(),
        kind,
    }
}

fn remove(state: &RegionState, tracking: Tracking<'_>) -> Option<RegionState> {
    if state.is_deleted() {
        return Some(state.clone());
    }
    let (author, ts) = tracking?;
    if matches!(state, RegionState::Inserted { author: owner, .. } if *owner == author) {
        return None;
    }
    Some(RegionState::Deleted {
        author,
        ts: ts.into(),
    })
}

fn inserted(tracking: Tracking<'_>) -> RegionState {
    tracking.map_or(RegionState::Current, |(author, ts)| RegionState::Inserted {
        author,
        ts: ts.into(),
    })
}

fn insert_inset(source: &CellSource, item: &Target, tracking: Tracking<'_>) -> Piece {
    let Target::Inset { value, original } = item else {
        unreachable!()
    };
    if let Some(position) = original {
        let atom = old_atom(source, *position);
        let retained_state = if tracking.is_none()
            || matches!((tracking, &atom.state),
            (Some((author, _)), RegionState::Inserted { author: owner, .. }) if author == *owner)
        {
            atom.state.clone()
        } else {
            inserted(tracking)
        };
        if changed(source, item) {
            return Piece {
                state: retained_state,
                kind: PieceKind::NewInset(
                    value.as_ref().unwrap().clone(),
                    Some(old_inset(source, *position).node),
                ),
            };
        }
        let original = keep(atom);
        let kind = match original.kind {
            PieceKind::Node(node)
                if tracking.is_some() && remove(&atom.state, tracking).is_some() =>
            {
                PieceKind::CloneInset(node)
            }
            kind => kind,
        };
        return Piece {
            state: retained_state,
            kind,
        };
    }
    Piece {
        state: inserted(tracking),
        kind: PieceKind::NewInset(
            value
                .as_ref()
                .expect("a new inline inset has a value")
                .clone(),
            None,
        ),
    }
}

pub(super) fn new_cell(doc: &mut Document, runs: Cell, tracking: Tracking<'_>) -> NodeId {
    let cell = alloc_block(doc, "inset", Some("Text"));
    let mut pieces = Vec::new();
    for (index, paragraph) in cell::paragraphs(runs).into_iter().enumerate() {
        if index != 0 {
            pieces.push(Piece {
                state: inserted(tracking),
                kind: PieceKind::Break(None),
            });
        }
        pieces.extend(paragraph.into_iter().map(|run| Piece {
            state: inserted(tracking),
            kind: match run {
                Run::Text(text) => PieceKind::Text(text),
                Run::Inline(value) => PieceKind::NewInset(value, None),
            },
        }));
    }
    CellEdit {
        layouts: Vec::new(),
        pieces,
        end: RegionState::Current,
        moved: Vec::new(),
    }
    .apply(doc, cell);
    cell
}

impl CellEdit {
    pub(super) fn apply(self, doc: &mut Document, cell: NodeId) {
        let mut layout = self
            .layouts
            .first()
            .copied()
            .unwrap_or_else(|| alloc_block(doc, "layout", Some("Plain Layout")));
        let mut layouts = vec![layout];
        let mut children = Vec::new();
        let mut state = RegionState::Current;
        for piece in self.pieces {
            if let PieceKind::Property(node) = piece.kind {
                children.push(node);
                continue;
            }
            if state != piece.state {
                children.push(piece.state.marker(doc));
                state = piece.state;
            }
            match piece.kind {
                PieceKind::Text(text) => children.extend(prose_nodes(doc, &text)),
                PieceKind::Node(node) => children.push(node),
                PieceKind::CloneInset(node) => children.push(doc.clone_subtree(node)),
                PieceKind::SpecialChar(value) => {
                    children.push(alloc_prop(doc, "SpecialChar", Some(&value)))
                }
                PieceKind::NewInset(value, previous) => children.push(value.build(doc, previous)),
                PieceKind::Break(next) => {
                    doc.set_children(layout, std::mem::take(&mut children));
                    layout =
                        next.unwrap_or_else(|| alloc_block(doc, "layout", Some("Plain Layout")));
                    layouts.push(layout);
                    state = RegionState::Current;
                }
                PieceKind::Property(_) => unreachable!(),
            }
        }
        if self.end != state {
            children.push(self.end.marker(doc));
        }
        doc.set_children(layout, children);
        if self.layouts != layouts {
            let previous = doc.node(cell).children.clone();
            let offset = previous
                .iter()
                .position(|id| self.layouts.contains(id))
                .unwrap_or(previous.len());
            let mut children: Vec<_> = previous
                .into_iter()
                .filter(|id| !self.layouts.contains(id))
                .collect();
            children.splice(offset..offset, layouts);
            doc.set_children(cell, children);
        }
    }
}
