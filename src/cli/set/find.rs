//! Search each saved paragraph once, including when several selector arms
//! reach it through a surrounding block, a layout and individual text nodes.

use super::{Edit, Locations, inset_tracking_error, replace_current_runs};
use crate::ast::{Document, NodeId, NodeLabel, Syntax};
use crate::cli::common::{CliError, push_warning};
use crate::cli::mutate::{
    MutationEnv, count_occurrences, hidden_prose_hint, set_prop_value, set_text,
};
use crate::query::ScopePredicate;
use crate::text_utils::direct::TextRun;
use crate::text_utils::{
    REJECTED_TEXT_HINT, TextRegion, document_branches, rejected_text_contains, traversal_region,
    visit_prose_owners,
};
use crate::tracked_changes::apply_cross_node_replace_in_selection;
use std::collections::HashMap;
use std::fmt::Write as _;

struct Stats {
    // Indices in the deduplicated selector result, including zero-hit targets.
    hits: Vec<usize>,
    crossed: usize,
    rejected: bool,
}

#[derive(Clone, Copy)]
enum Selection<'a> {
    Block {
        index: usize,
        scope: Option<&'a ScopePredicate>,
    },
    Text {
        pending: bool,
        include_deleted: bool,
    },
}

#[derive(Default)]
struct Search<'a> {
    blocks: Vec<(usize, Option<&'a ScopePredicate>)>,
    pending: bool,
    include_deleted: bool,
}

impl<'a> Search<'a> {
    fn prepare(&mut self, group: &[(NodeId, Selection<'a>)]) {
        self.blocks.clear();
        self.pending = false;
        self.include_deleted = false;
        for &(_, selection) in group {
            match selection {
                Selection::Block { index, scope } => {
                    self.blocks.push((index, scope));
                    self.include_deleted |= scope.is_some_and(ScopePredicate::includes_deleted);
                }
                Selection::Text {
                    pending,
                    include_deleted,
                } => {
                    self.pending |= pending;
                    self.include_deleted |= include_deleted;
                }
            }
        }
    }

    // Credit an occurrence only once. A block covering the complete match
    // takes precedence over selected text inside it, in either arm order.
    fn target(
        &self,
        doc: &Document,
        owner: NodeId,
        runs: &[TextRun<'_>],
        direct: &HashMap<NodeId, usize>,
    ) -> Option<usize> {
        let children = doc.children(owner);
        let first = children[runs[0].child_index];
        if runs.len() > 1 && !matches!(doc.kind(owner), Syntax::Block { tag: "layout", .. }) {
            // Raw TeX and parameters are physical lines, never joined prose.
            return None;
        }
        if self.blocks.is_empty() {
            // A direct text selection cannot bridge an unselected line. A
            // change marker may split a word across several selected runs.
            if runs.len() > 1
                && runs
                    .iter()
                    .all(|run| traversal_region(run.state()) == TextRegion::Current)
            {
                return None;
            }
            let index = *direct.get(&first)?;
            return children[runs[0].child_index..=runs.last()?.child_index]
                .iter()
                .all(|id| {
                    // A literal backslash is stored as a property, yet
                    // contributes its own character to the search offsets.
                    direct.contains_key(id) || doc.kind(*id).prose_text().is_none_or(str::is_empty)
                })
                .then_some(index);
        }
        for &(block, scope) in &self.blocks {
            let matches = match scope {
                Some(scope) => scope.matches_span(runs),
                None => {
                    !self.include_deleted
                        || runs
                            .iter()
                            .all(|run| traversal_region(run.state()) != TextRegion::Deleted)
                }
            };
            if matches {
                return Some(block);
            }
        }
        // A phrase can straddle two scopes in the union. Require coverage
        // for every run, including explicit permission for rejected text.
        let mut target = direct.get(&first).copied();
        for run in runs {
            if let Some(&(id, _)) = self.blocks.iter().find(|(_, scope)| {
                scope.map_or_else(
                    || traversal_region(run.state()) != TextRegion::Deleted,
                    |scope| scope.matches_state(run.state()),
                )
            }) {
                target = Some(id);
            } else if !direct.contains_key(&children[run.child_index]) {
                return None;
            }
        }
        target
    }
}

pub(super) fn replace(
    doc: &mut Document,
    nodes: &[NodeId],
    env: &MutationEnv<'_>,
    parents: &Locations,
    needle: &str,
    edit: &Edit<'_>,
) -> Result<Vec<NodeId>, CliError> {
    let selector = env.selector.expect("invariant: set requires a selector");
    let branches = document_branches(doc);
    let mut direct = HashMap::new();
    let mut requests = Vec::new();
    let mut stats = Stats {
        hits: vec![0; nodes.len()],
        crossed: 0,
        rejected: false,
    };
    for (index, &node) in nodes.iter().enumerate() {
        let scope = env.scopes.get(&node);
        match doc.kind(node) {
            Syntax::Block { tag, .. } => {
                let start = requests.len();
                let mut add = |owner| requests.push((owner, Selection::Block { index, scope }));
                if tag == "inset" && !env.track_changes && !crate::table::is_tabular(doc, node) {
                    add(node);
                }
                visit_prose_owners(doc, node, &branches, add);
                if tag == "inset" && env.track_changes && requests.len() == start {
                    return Err(inset_tracking_error());
                }
            }
            Syntax::Text(text) => {
                let deleted = scope.is_some_and(ScopePredicate::includes_deleted);
                let parent = parents
                    .text_parent(node)
                    .expect("selected text has a parent");
                let state = env.traversal.get(&node);
                let region = state.map_or(TextRegion::Current, traversal_region);
                if region == TextRegion::Deleted && !deleted {
                    stats.rejected |= text.contains(needle);
                    continue;
                }
                if let (Some(scope), Some(state)) = (scope, state)
                    && !scope.matches_state(state)
                {
                    continue;
                }
                direct.insert(node, index);
                let pending = region != TextRegion::Current;
                if let Some((
                    previous,
                    Selection::Text {
                        pending: any_pending,
                        include_deleted,
                    },
                )) = requests.last_mut()
                    && *previous == parent
                {
                    *any_pending |= pending;
                    *include_deleted |= deleted;
                } else {
                    requests.push((
                        parent,
                        Selection::Text {
                            pending,
                            include_deleted: deleted,
                        },
                    ));
                }
            }
            Syntax::Property { .. } | Syntax::Document => {}
        }
    }
    // Most selectors already visit owners in document order. Group the
    // exceptions stably so overlapping blocks keep selector priority.
    requests.sort_by_key(|(node, _)| node.index());
    let mut search = Search::default();
    for group in requests.chunk_by(|a, b| a.0 == b.0) {
        let owner = group[0].0;
        search.prepare(group);
        if search.blocks.is_empty()
            && !search.pending
            && (env.track_changes || !edit.new_value.contains('\\'))
        {
            if env.track_changes {
                replace_current_runs(
                    doc,
                    owner,
                    |id| direct.contains_key(&id),
                    Some(needle),
                    edit,
                    |id, count| stats.hits[direct[&id]] += count,
                );
            } else {
                for index in 0..doc.children(owner).len() {
                    let child = doc.children(owner)[index];
                    if let Some(&selected) = direct.get(&child)
                        && let Syntax::Text(text) = doc.kind(child)
                    {
                        let count = count_occurrences(text, needle);
                        if count > 0 {
                            let replaced = text.replace(needle, edit.new_value);
                            set_text(doc, child, &replaced);
                            stats.hits[selected] += count;
                        }
                    }
                }
            }
            continue;
        }
        let inherited = env.traversal.get(&owner);
        let result = apply_cross_node_replace_in_selection(
            doc,
            owner,
            needle,
            edit.new_value,
            env.track_changes,
            edit.author,
            edit.ts,
            search.include_deleted,
            inherited,
            Some(env.traversal),
            |doc, runs| {
                let Some(target) = search.target(doc, owner, runs, &direct) else {
                    return false;
                };
                stats.hits[target] += 1;
                true
            },
        );
        stats.crossed += result.crossed_inset_count;
        if result.match_count > 0 {
            doc.set_children(owner, result.new_children);
        } else if !search.include_deleted {
            stats.rejected |= rejected_text_contains(doc, owner, needle, inherited);
        }
    }

    // Changing a selected property first would alter the scope of the same search.
    for (index, &node) in nodes.iter().enumerate() {
        if let Syntax::Property {
            key,
            value: Some(value),
        } = doc.kind(node)
        {
            let count = count_occurrences(value, needle);
            if count > 0 {
                let key = key.to_owned();
                let replaced = value.replace(needle, edit.new_value);
                set_prop_value(doc, node, &key, Some(&replaced));
                stats.hits[index] += count;
            }
        }
    }
    report(doc, env, nodes, selector, needle, stats)
}

fn report(
    doc: &Document,
    env: &MutationEnv<'_>,
    nodes: &[NodeId],
    selector: &str,
    find: &str,
    stats: Stats,
) -> Result<Vec<NodeId>, CliError> {
    let mut total_find_matches = 0;
    let mut changed = Vec::new();
    // The warning follows the first successful selection of each label,
    // independently of the order in which paragraphs were rewritten.
    let mut indices = HashMap::new();
    let mut groups = Vec::new();
    for (&node, count) in nodes.iter().zip(stats.hits) {
        if count > 0 {
            total_find_matches += count;
            changed.push(node);
            let label = match doc.kind(node) {
                Syntax::Property { .. } => NodeLabel::Bare("property"),
                kind => kind.label(),
            };
            let index = *indices.entry(label).or_insert_with(|| {
                groups.push((label, 0));
                groups.len() - 1
            });
            groups[index].1 += count;
        }
    }
    if total_find_matches == 0 {
        let mut msg = format!(
            "--find '{find}' matched no occurrences within the targeted nodes. Run 'lq read {} \"{selector}\" --text-only' to inspect their text. Select a footnote or other collapsible inset directly to search its prose.",
            env.file_path
        );
        if stats.crossed > 0 {
            msg.push_str(
                    " The phrase spans an inset (citation/footnote) — matches cannot cross an inset; split the phrase or use full 'set' to replace the whole text.",
                );
        }
        if let Some(hint) = hidden_prose_hint(doc, env, find) {
            msg.push_str(hint);
        }
        if stats.rejected {
            msg.push_str(REJECTED_TEXT_HINT);
        }
        return Err(CliError::new("NO_MATCH", msg));
    }
    let find_nodes_with_hits = changed.len();
    let plural = if total_find_matches == 1 { "" } else { "s" };
    let mut message = format!(
        "--find matched {total_find_matches} occurrence{plural} of '{find}' across {find_nodes_with_hits} node(s): "
    );
    for (index, (label, count)) in groups.iter().enumerate() {
        if index != 0 {
            message.push_str(", ");
        }
        let suffix = if *count == 1 { "" } else { "s" };
        write!(message, "{label} ({count} occurrence{suffix})").unwrap();
    }
    message.push_str(". To target a specific occurrence, use a longer unique substring (include surrounding words).");
    push_warning(message);
    Ok(changed)
}
