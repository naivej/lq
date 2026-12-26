//! Search each saved paragraph once, including when several selector arms
//! reach it through a surrounding block, a layout and individual text nodes.

use super::{Edit, TextParents, inset_tracking_error, replace_current_runs};
use crate::ast::{Document, NodeId, NodeKind};
use crate::cli::common::{CliError, push_warning};
use crate::cli::mutate::{
    MutationEnv, count_occurrences, hidden_prose_hint, node_label, set_prop_value, set_text,
};
use crate::query::{ScopePredicate, mutation_scopes};
use crate::text_utils::direct::TextRun;
use crate::text_utils::{
    REJECTED_TEXT_HINT, TextRegion, document_branches, prose_owners, rejected_text_contains,
    traversal_region,
};
use crate::tracked_changes::apply_cross_node_replace_in_selection;
use std::collections::{HashMap, HashSet};

#[derive(Default)]
struct Stats {
    hits: HashMap<NodeId, usize>,
    crossed: usize,
    rejected: bool,
}

impl Stats {
    fn record(&mut self, node: NodeId, count: usize) {
        if count != 0 {
            *self.hits.entry(node).or_default() += count;
        }
    }
}

#[derive(Default)]
struct Search<'a> {
    blocks: Vec<(NodeId, Option<&'a ScopePredicate>)>,
    pending: bool,
    include_deleted: bool,
}

impl Search<'_> {
    // Credit an occurrence only once. A block covering the complete match
    // takes precedence over selected text inside it, in either arm order.
    fn target(
        &self,
        doc: &Document,
        owner: NodeId,
        runs: &[TextRun<'_>],
        direct: &HashSet<NodeId>,
    ) -> Option<NodeId> {
        let children = &doc.node(owner).children;
        let first = children[runs[0].child_index];
        if runs.len() > 1
            && !matches!(&doc.node(owner).kind, NodeKind::Block { tag, .. } if tag == "layout")
        {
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
            return children[runs[0].child_index..=runs.last()?.child_index]
                .iter()
                .all(|id| {
                    direct.contains(id)
                        || !matches!(&doc.node(*id).kind, NodeKind::Text { text } if !text.is_empty())
                })
                .then_some(first);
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
        let mut target = first;
        for run in runs {
            if let Some(&(id, _)) = self.blocks.iter().find(|(_, scope)| {
                scope.map_or_else(
                    || traversal_region(run.state()) != TextRegion::Deleted,
                    |scope| scope.matches_state(run.state()),
                )
            }) {
                target = id;
            } else if !direct.contains(&children[run.child_index]) {
                return None;
            }
        }
        Some(target)
    }
}

#[derive(Default)]
struct Plan<'a> {
    order: Vec<NodeId>,
    searches: HashMap<NodeId, Search<'a>>,
    direct: HashSet<NodeId>,
}

impl<'a> Plan<'a> {
    fn at(&mut self, owner: NodeId) -> &mut Search<'a> {
        self.searches.entry(owner).or_insert_with(|| {
            self.order.push(owner);
            Search::default()
        })
    }
}

pub(super) fn replace(
    doc: &mut Document,
    nodes: &[NodeId],
    env: &MutationEnv<'_>,
    parents: &TextParents,
    needle: &str,
    edit: &Edit<'_>,
) -> Result<usize, CliError> {
    let selector = env.selector.expect("invariant: set requires a selector");
    let scopes = mutation_scopes(doc, selector, nodes, true)
        .map_err(|e| CliError::new("INVALID_SELECTOR", e.message))?;
    let branches = document_branches(doc);
    let mut plan = Plan::default();
    let mut stats = Stats::default();
    for &node in nodes {
        let scope = scopes.get(&node);
        let deleted = scope.is_some_and(ScopePredicate::includes_deleted);
        match &doc.node(node).kind {
            NodeKind::Block { tag, .. } => {
                let mut owners = prose_owners(doc, node, &branches);
                if tag == "inset" {
                    if env.track_changes && owners.is_empty() {
                        return Err(inset_tracking_error());
                    }
                    if !env.track_changes && !crate::table::is_tabular(doc, node) {
                        owners.insert(0, node);
                    }
                }
                for owner in owners {
                    let search = plan.at(owner);
                    search.blocks.push((node, scope));
                    search.include_deleted |= deleted;
                }
            }
            NodeKind::Text { text } => {
                let parent = parents.get(node).expect("selected text has a parent");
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
                plan.direct.insert(node);
                let search = plan.at(parent);
                search.pending |= region != TextRegion::Current;
                search.include_deleted |= deleted;
            }
            NodeKind::Property { .. } | NodeKind::Document => {}
        }
    }
    for owner in plan.order {
        let search = &plan.searches[&owner];
        if search.blocks.is_empty()
            && !search.pending
            && (env.track_changes || !edit.new_value.contains('\\'))
        {
            if env.track_changes {
                replace_current_runs(
                    doc,
                    owner,
                    |id| plan.direct.contains(&id),
                    Some(needle),
                    edit,
                    |id, count| stats.record(id, count),
                );
            } else {
                for index in 0..doc.node(owner).children.len() {
                    let child = doc.node(owner).children[index];
                    if plan.direct.contains(&child)
                        && let NodeKind::Text { text } = &doc.node(child).kind
                    {
                        let count = count_occurrences(text, needle);
                        if count > 0 {
                            let replaced = text.replace(needle, edit.new_value);
                            set_text(doc, child, &replaced);
                            stats.record(child, count);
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
                let Some(target) = search.target(doc, owner, runs, &plan.direct) else {
                    return false;
                };
                stats.record(target, 1);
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
    for &node in nodes {
        if let NodeKind::Property {
            key,
            value: Some(value),
        } = &doc.node(node).kind
        {
            let count = count_occurrences(value, needle);
            if count > 0 {
                let key = key.clone();
                let replaced = value.replace(needle, edit.new_value);
                set_prop_value(doc, node, &key, Some(&replaced));
                stats.record(node, count);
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
) -> Result<usize, CliError> {
    let total_find_matches: usize = stats.hits.values().sum();
    let find_nodes_with_hits = stats.hits.len();
    let mut find_per_node = Vec::new();
    for &node in nodes {
        if let Some(&count) = stats.hits.get(&node) {
            match doc.node(node).kind {
                NodeKind::Property { .. } => add_count(&mut find_per_node, "property", count),
                NodeKind::Text { .. } => add_count(&mut find_per_node, "text", count),
                _ => add_count(&mut find_per_node, &node_label(doc, node), count),
            }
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
    let plural = if total_find_matches == 1 { "" } else { "s" };
    let node_list = find_per_node
        .iter()
        .map(|(k, c)| {
            let occ = if *c == 1 { "" } else { "s" };
            format!("{k} ({c} occurrence{occ})")
        })
        .collect::<Vec<_>>()
        .join(", ");
    let find_msg = format!(
        "--find matched {total_find_matches} occurrence{plural} of '{find}' across {find_nodes_with_hits} node(s): {node_list}. To target a specific occurrence, use a longer unique substring (include surrounding words)."
    );
    push_warning(find_msg);
    Ok(find_nodes_with_hits)
}

fn add_count(find_per_node: &mut Vec<(String, usize)>, key: &str, count: usize) {
    if let Some((_, n)) = find_per_node.iter_mut().find(|(k, _)| k == key) {
        *n += count;
    } else {
        find_per_node.push((key.to_string(), count));
    }
}
