//! `lq insert` (Deno `cli.ts` insert branch).

use super::common::{
    CliError, UserConfig, push_warning, read_payload, read_utf8_file, resolve_document_layout_roots,
};
use super::mutate::{
    MutationEnv, OpenRegion, alloc_block, alloc_prop, alloc_text, block_args, block_tag,
    commit_and_refresh, hidden_prose_hint, no_mutation_match, open_region_info, report_edit,
    set_prop_value,
};
use crate::ast::{Document, NodeId, NodeKind};
use crate::inline_inset::{
    CITE_CMDS, DEFAULT_CITE_CMD, DEFAULT_REF_CMD, REF_CMDS, build_citation, build_formula,
    build_label, build_ref, valid_inset_key, validate_formula,
};
use crate::parser::parse;
use crate::query::{ScopePredicate, mutation_scopes};
use crate::registry::validate_inset_type;
use crate::schema::{LyxSchema, extract_document_layout_context, get_schema_for_class};
use crate::text_utils::{
    ConcatOpts, REJECTED_TEXT_HINT, TextRegion, advance_change_depths, concatenate_text_nodes,
    direct_text_matches, document_branches, prose_owners, rejected_text_contains, traversal_region,
};
use crate::tracked_changes::{
    ChangeKind, ensure_tracking_changes_in_header, is_change_closer, is_change_opener,
    paragraph_break_change, restore_paragraph_break, wrap_in_change_markers, wrap_with_tracking,
};
use crate::undo::{SnapshotMode, begin_snapshots};
use serde_json::json;
use std::collections::{HashMap, HashSet};

pub fn run_insert(
    doc: &mut Document,
    nodes: &[NodeId],
    env: &MutationEnv<'_>,
    config: &UserConfig,
) -> Result<(), CliError> {
    if nodes.is_empty() {
        let phrase = match env.rest {
            [position, phrase, ..] if position == "split-after" => Some(phrase.as_str()),
            _ => None,
        };
        return Err(no_mutation_match(doc, env, "insert around", phrase));
    }
    let selector = env.selector.expect("invariant: insert requires a selector");

    let position = env.rest.first().map(String::as_str).unwrap_or("");
    let mut split_match: Option<String> = None;
    if position == "split-after" {
        let m = env.rest.get(1).map(String::as_str).unwrap_or("");
        if m.is_empty() {
            return Err(CliError::new(
                "MISSING_ARGS",
                "split-after requires a non-empty match string, e.g. split-after monetary policy",
            ));
        }
        split_match = Some(m.to_string());
    }
    if !matches!(
        position,
        "before" | "after" | "prepend" | "append" | "split-after"
    ) {
        return Err(CliError::new(
            "INVALID_POSITION",
            "Position must be 'before', 'after', 'prepend', 'append', or 'split-after' (followed by the match string as the next argument).",
        ));
    }
    let flags = env.flags;

    let flag_count = [
        "raw-file",
        "layout",
        "cite",
        "ref",
        "label",
        "footnote",
        "table",
        "table-file",
        "formula",
    ]
    .into_iter()
    .filter(|flag| flags.str(flag).is_some())
    .count();
    if flag_count > 1 {
        return Err(CliError::new(
            "FLAG_CONFLICT",
            "Choose one of --raw-file, --layout, --cite, --ref, --label, --footnote, --table, --table-file, or --formula.",
        ));
    }
    for (option, payload) in [("cite-cmd", "cite"), ("ref-cmd", "ref")] {
        if flags.str(option).is_some() && flags.str(payload).is_none() {
            return Err(CliError::new(
                "INVALID_FLAG",
                format!(
                    "--{option} requires --{payload}. Remove --{option} or select the --{payload} payload."
                ),
            ));
        }
    }
    if flag_count > 0 && flags.str("text").is_some() && flags.str("layout").is_none() {
        return Err(CliError::new(
            "FLAG_CONFLICT",
            "Use --text with --layout, or by itself with split-after. Remove the other payload to insert this text.",
        ));
    }
    for option in ["label", "ref", "cite"] {
        if flags.str(option).is_some_and(|key| !valid_inset_key(key)) {
            return Err(CliError::new(
                "INVALID_DATA",
                format!("Supply a non-empty, single-line key for --{option}."),
            ));
        }
    }

    if flags.str("layout").is_some() && position == "split-after" {
        return Err(CliError::new(
            "INVALID_FLAG",
            "Position cannot be 'split-after' with --layout. Use before, after, prepend, or append.",
        ));
    }
    let table = flags.str("table").is_some() || flags.str("table-file").is_some();
    if table && !matches!(position, "before" | "after") {
        return Err(CliError::new(
            "INVALID_POSITION",
            "Use 'before' or 'after' with --table or --table-file.",
        ));
    }

    let layout_ctx = extract_document_layout_context(doc);
    let schema = layout_ctx.textclass.as_ref().and_then(|tc| {
        let roots = resolve_document_layout_roots(config);
        let modules: Vec<_> = layout_ctx.modules.iter().map(String::as_str).collect();
        get_schema_for_class(tc, &roots.search_paths, &modules, Some(&layout_ctx.local)).ok()
    });
    let mut templates: Vec<NodeId> = Vec::new();
    if let Some(raw_path) = flags.str("raw-file") {
        let raw = read_utf8_file(raw_path, &format!("Could not read --raw-file '{raw_path}'"))?;
        let temp = match parse(&raw, true) {
            Ok(d) => d,
            Err(e) => {
                return Err(CliError::new(
                    "PARSE_ERROR",
                    format!("Failed to parse raw LyX string: {e}"),
                ));
            }
        };
        let valid = snippet_blocks(&temp);
        if valid.is_empty() {
            return Err(CliError::new(
                "INVALID_RAW",
                "The --raw-file content did not parse into any valid LyX blocks or properties. Expected content like: \\begin_layout Standard\nYour text\n\\end_layout",
            ));
        }
        if temp.node(temp.root()).children.iter().any(
            |&id| matches!(&temp.node(id).kind, NodeKind::Text { text } if !text.trim().is_empty()),
        ) {
            return Err(CliError::new(
                "INVALID_RAW",
                "The --raw-file contains text outside a LyX block. Wrap the text and its inline formatting in a layout, or use split-after with --text to insert prose into a paragraph.",
            ));
        }
        for &n in &valid {
            templates.push(copy_snippet(doc, &temp, n)?);
        }
    } else if let Some(layout) = flags.str("layout") {
        if let Some(ref textclass) = layout_ctx.textclass
            && let Some(ref schema) = schema
            && !schema.document_layouts.iter().any(|s| s == layout)
            && !schema.inset_layouts.iter().any(|s| s == layout)
        {
            return Err(CliError::new(
                "INVALID_LAYOUT",
                format!(
                    "The layout '{layout}' is not permitted in textclass '{textclass}'. Allowed document layouts: {}",
                    schema.document_layouts.join(", ")
                ),
            ));
        }
        let text = flags.str("text").unwrap_or("");
        if text.trim().is_empty() {
            return Err(CliError::new(
                "MISSING_ARGS",
                "A non-empty --text argument is required when inserting a new --layout to prevent empty blocks.",
            ));
        }
        let block = alloc_block(doc, "layout", Some(layout));
        let t = alloc_text(doc, text);
        doc.set_children(block, vec![t]);
        templates.push(block);
    } else if let Some(cite) = flags.str("cite") {
        let cite_cmd = flags.str("cite-cmd").unwrap_or(DEFAULT_CITE_CMD);
        if !CITE_CMDS.contains(&cite_cmd) {
            return Err(CliError::new(
                "INVALID_FLAG",
                format!(
                    "Invalid --cite-cmd '{cite_cmd}'. Valid values: {}",
                    CITE_CMDS.join(", ")
                ),
            ));
        }
        templates.push(build_citation(doc, cite_cmd, cite, None, None));
    } else if let Some(r) = flags.str("ref") {
        let ref_cmd = flags.str("ref-cmd").unwrap_or(DEFAULT_REF_CMD);
        if !REF_CMDS.contains(&ref_cmd) {
            return Err(CliError::new(
                "INVALID_FLAG",
                format!(
                    "Invalid --ref-cmd '{ref_cmd}'. Valid values: {}",
                    REF_CMDS.join(", ")
                ),
            ));
        }
        templates.push(build_ref(doc, ref_cmd, r));
    } else if let Some(label) = flags.str("label") {
        templates.push(build_label(doc, label));
    } else if let Some(fn_text) = flags.str("footnote") {
        templates.push(build_footnote(doc, fn_text));
    } else if let Some(formula) = flags.str("formula") {
        let tex =
            validate_formula(formula).map_err(|message| CliError::new("INVALID_DATA", message))?;
        templates.push(build_formula(doc, tex));
    } else if let Some(data) = read_payload(flags, "table", "table-file")? {
        let rect = crate::table::parse_new_grid(&data).map_err(super::table::map_error)?;
        templates.push(crate::table::build_create_layout(doc, rect));
    } else if let Some(text) = flags.str("text") {
        if position == "split-after" {
            templates.push(alloc_text(doc, text));
        } else {
            return Err(CliError::new(
                "TEXT_ONLY_INSERT",
                "Cannot insert bare text. You must wrap text in a layout using the --layout flag (e.g., --layout 'Standard' --text 'foo').",
            ));
        }
    }
    if templates.is_empty() {
        return Err(CliError::new(
            "MISSING_CONTENT",
            "Supply --layout, --raw-file, --cite, --ref, --label, --footnote, --table, --table-file, or --formula.",
        ));
    }
    let contexts = insertion_contexts(doc);
    if table {
        for &target in nodes {
            if block_tag(doc, target) != Some("layout") || contexts[target.index()].inside_inset {
                return Err(CliError::new(
                    "INVALID_CONTEXT",
                    "A table must be inserted as a sibling of a body paragraph (before or after a document layout). It cannot go inside a note, cell, or caption.",
                ));
            }
        }
    }

    let snap_mode = if position == "before" || position == "after" {
        SnapshotMode::OnParent
    } else {
        SnapshotMode::OnNode
    };
    let pre = begin_snapshots(doc, nodes, snap_mode);
    let tracking = env.content_tracking(doc, &templates)?;
    if tracking.is_some() {
        ensure_tracking_changes_in_header(doc);
    }
    let (insert_aid, insert_ts) = tracking.unwrap_or_default();

    let branches = if position == "split-after" {
        document_branches(doc)
    } else {
        HashMap::new()
    };
    let split_scopes = if position == "split-after" {
        mutation_scopes(doc, selector, nodes, true)
            .map_err(|e| CliError::new("INVALID_SELECTOR", e.message))?
    } else {
        HashMap::new()
    };
    if position == "split-after"
        && nodes.len() > 1
        && nodes
            .iter()
            .all(|&n| matches!(doc.node(n).kind, NodeKind::Block { .. }))
    {
        pre_scan_split(
            doc,
            nodes,
            env,
            split_match
                .as_deref()
                .expect("invariant: split-after match string is set"),
            &split_scopes,
            &branches,
        )?;
    }

    let count = templates.len();
    let payload = prepare_payload(
        doc,
        templates,
        position,
        env.track_changes,
        insert_aid,
        &insert_ts,
    )?;
    let plan = InsertPlan {
        position,
        schema: schema.as_ref(),
        textclass: layout_ctx.textclass.as_deref(),
        payload,
    };
    let mut siblings = HashMap::<NodeId, HashSet<NodeId>>::new();
    for &target in nodes {
        let context = contexts[target.index()];
        let parent = if matches!(position, "before" | "after") {
            context.parent
        } else {
            if !matches!(doc.node(target).kind, NodeKind::Block { .. }) {
                if position == "split-after" {
                    return Err(CliError::new(
                        "INVALID_TARGET",
                        "Cannot split-after to a non-block node. Select a layout or inset block and apply :change(...) or :property(...) to that block; text selectors cannot be split directly.",
                    ));
                } else {
                    return Err(CliError::new(
                        "INVALID_TARGET",
                        format!("Cannot use position '{position}' on a non-block node."),
                    ));
                }
            }

            target
        };

        let split = if let Some(needle) = split_match.as_deref() {
            Some(split_paragraph(
                doc,
                target,
                env,
                needle,
                split_scopes.get(&target),
                &branches,
            )?)
        } else {
            None
        };
        // A split on a footnote, table or script inserts inside the
        // paragraph containing the match, not directly in the target.
        let destination = split.as_ref().map_or(parent, |point| point.owner);
        plan.validate(
            doc,
            destination,
            context.inside_inset || block_tag(doc, parent) == Some("inset"),
        )?;
        if let Some(split) = split {
            let owner = split.owner;
            let paragraph_break = paragraph_break_change(doc, owner);
            split.insert(
                doc,
                &plan.payload,
                env.track_changes,
                insert_aid,
                &insert_ts,
            );
            if let Some(change) = paragraph_break {
                let mut kids = std::mem::take(&mut doc.node_mut(owner).children);
                restore_paragraph_break(doc, &mut kids, &change);
                doc.set_children(owner, kids);
            }
        } else if matches!(position, "before" | "after") {
            siblings.entry(parent).or_default().insert(target);
        } else {
            plan.insert_children(doc, parent, None);
        }
    }

    // Rebuild each sibling list once, in source order. The edit report keeps selector order.
    for (parent, anchors) in siblings {
        plan.insert_children(doc, parent, Some(&anchors));
    }

    let lines = commit_and_refresh(doc, &pre, env)?;
    report_edit(
        doc,
        nodes,
        Some(&lines),
        Some(position),
        json!({
            "matched_nodes": nodes.len(),
            "inserted_blocks": count * nodes.len(),
        }),
    );
    Ok(())
}

#[derive(Clone, Copy)]
struct InsertContext {
    parent: NodeId,
    inside_inset: bool,
}

fn insertion_contexts(doc: &Document) -> Vec<InsertContext> {
    fn visit(doc: &Document, parent: NodeId, inside_inset: bool, index: &mut [InsertContext]) {
        let inside_inset = inside_inset || block_tag(doc, parent) == Some("inset");
        for &child in &doc.node(parent).children {
            index[child.index()] = InsertContext {
                parent,
                inside_inset,
            };
            if !doc.node(child).children.is_empty() {
                visit(doc, child, inside_inset, index);
            }
        }
    }
    let mut index = vec![
        InsertContext {
            parent: doc.root(),
            inside_inset: false
        };
        doc.node_count()
    ];
    visit(doc, doc.root(), false, &mut index);
    index
}

fn prepare_payload(
    doc: &mut Document,
    payload: Vec<NodeId>,
    position: &str,
    tracked: bool,
    author: i32,
    timestamp: &str,
) -> Result<Vec<NodeId>, CliError> {
    if !tracked {
        return Ok(payload);
    }
    let mut prepared = Vec::new();
    for id in payload {
        match &doc.node(id).kind {
            NodeKind::Block { tag, .. } if tag != "inset" => {
                let inner = std::mem::take(&mut doc.node_mut(id).children);
                let wrapped =
                    wrap_with_tracking(doc, &inner, ChangeKind::Inserted, author, Some(timestamp));
                doc.set_children(id, wrapped);
            }
            NodeKind::Block { .. } if position != "split-after" => {
                prepared.extend(wrap_with_tracking(
                    doc,
                    &[id],
                    ChangeKind::Inserted,
                    author,
                    Some(timestamp),
                ));
                continue;
            }
            NodeKind::Property { .. } | NodeKind::Block { .. } => {}
            NodeKind::Text { .. } if position == "split-after" => {}
            _ => {
                return Err(CliError::new(
                    "TRACKING_ERROR",
                    "Cannot track bare text nodes. Wrap in a layout block.",
                ));
            }
        }
        prepared.push(id);
    }
    Ok(prepared)
}

struct InsertPlan<'a> {
    position: &'a str,
    schema: Option<&'a LyxSchema>,
    textclass: Option<&'a str>,
    payload: Vec<NodeId>,
}

impl InsertPlan<'_> {
    fn validate(&self, doc: &Document, parent: NodeId, inside_inset: bool) -> Result<(), CliError> {
        let Self {
            schema, textclass, ..
        } = *self;
        for &node_to_insert in &self.payload {
            check_placement(doc, parent, node_to_insert, "INVALID_CONTEXT")?;
            if let Some(schema) = schema
                && let NodeKind::Block { tag, args, .. } = &doc.node(node_to_insert).kind
                && tag == "layout"
                && let Some(layout_name) = args
            {
                if inside_inset {
                    if !schema.inset_layouts.iter().any(|s| s == layout_name) {
                        return Err(CliError::new(
                            "INVALID_CONTEXT",
                            format!(
                                "Cannot insert document layout '{layout_name}' inside an Inset. Valid inset layouts are: {}",
                                schema.inset_layouts.join(", ")
                            ),
                        ));
                    }
                } else {
                    if schema.inset_layouts.iter().any(|s| s == layout_name)
                        && !schema.document_layouts.iter().any(|s| s == layout_name)
                    {
                        let context_name = block_tag(doc, parent)
                            .map(|tag| format!("{tag}[{}]", block_args(doc, parent).unwrap_or("")))
                            .unwrap_or_else(|| "document body".into());
                        return Err(CliError::new(
                            "INVALID_CONTEXT",
                            format!(
                                "Cannot insert inset layout '{layout_name}' into {context_name}."
                            ),
                        ));
                    }
                    if !schema.document_layouts.iter().any(|s| s == layout_name) {
                        return Err(CliError::new(
                            "INVALID_LAYOUT",
                            format!(
                                "The layout '{layout_name}' is not recognized in textclass '{}'. Valid layouts: {}",
                                textclass.unwrap_or(""),
                                schema.document_layouts.join(", ")
                            ),
                        ));
                    }
                }
            } else if let Some(schema) = schema
                && let NodeKind::Property { key, .. } = &doc.node(node_to_insert).kind
                && !schema.inline_properties.iter().any(|s| s == key)
            {
                return Err(CliError::new(
                    "INVALID_PROPERTY",
                    format!(
                        "Property '{key}' is not permitted. Valid inline properties are: {}",
                        schema.inline_properties.join(", ")
                    ),
                ));
            }
        }
        Ok(())
    }

    fn insert_children(
        &self,
        doc: &mut Document,
        parent: NodeId,
        anchors: Option<&HashSet<NodeId>>,
    ) {
        let change = paragraph_break_change(doc, parent);
        let old = std::mem::take(&mut doc.node_mut(parent).children);
        let mut children =
            Vec::with_capacity(old.len() + self.payload.len() * anchors.map_or(1, HashSet::len));
        let before = matches!(self.position, "prepend" | "before");
        let mut place = |children: &mut Vec<NodeId>| {
            for &template in &self.payload {
                let layout = block_tag(doc, template) == Some("layout");
                if layout && !before {
                    children.push(alloc_text(doc, ""));
                }
                children.push(doc.clone_subtree(template));
                if layout && before {
                    children.push(alloc_text(doc, ""));
                }
            }
        };
        if let Some(anchors) = anchors {
            for id in old {
                let selected = anchors.contains(&id);
                if before && selected {
                    place(&mut children);
                }
                children.push(id);
                if !before && selected {
                    place(&mut children);
                }
            }
        } else {
            if before {
                place(&mut children);
            }
            children.extend(old);
            if !before {
                place(&mut children);
            }
        }
        if let Some(change) = change {
            restore_paragraph_break(doc, &mut children, &change);
        }
        doc.set_children(parent, children);
    }
}

struct ParagraphSplit {
    owner: NodeId,
    index: usize,
    region: TextRegion,
    info: Option<OpenRegion>,
    continues: bool,
}

fn split_paragraph(
    doc: &mut Document,
    target: NodeId,
    env: &MutationEnv<'_>,
    needle: &str,
    scope: Option<&ScopePredicate>,
    branches: &HashMap<String, bool>,
) -> Result<ParagraphSplit, CliError> {
    let matches = find_split_matches(doc, target, env, needle, scope, branches);
    let Some(point) = matches.first else {
        let mut msg = format!(
            "split-after: substring '{needle}' not found within a single paragraph or cell in the matched block. To edit inside a footnote or other collapsible inset, select it or its paragraph directly."
        );
        if let Some(hint) = hidden_prose_hint(doc, env, needle) {
            msg.push_str(hint);
        }
        if matches.rejected_text_match {
            msg.push_str(REJECTED_TEXT_HINT);
        }
        return Err(CliError::new("SPLIT_NO_MATCH", msg));
    };
    let total_matches = matches.count;
    if total_matches > 1 {
        return Err(CliError::new(
            "SPLIT_AMBIGUOUS",
            format!(
                "split-after: substring '{needle}' appears {total_matches} times in the matched block. Scope with :change(current|inserted|deleted), or use a more specific selector or a longer match string."
            ),
        ));
    }
    let owner = point.owner;
    let split_text_idx = point.child_index;
    let text_id = doc.node(owner).children[split_text_idx];
    let NodeKind::Text { text } = &mut doc.node_mut(text_id).kind else {
        unreachable!("split points refer to a prose segment");
    };
    let after = text.split_off(point.offset);
    let mut split_region_continues = !after.is_empty();
    if split_region_continues {
        let right = doc.alloc(NodeKind::Text { text: after });
        doc.node_mut(owner)
            .children
            .insert(split_text_idx + 1, right);
    }
    let split_region = point.region;
    let split_region_info = if split_region != TextRegion::Current {
        open_region_info(doc, owner, split_text_idx)
    } else {
        None
    };
    if !split_region_continues && split_region != TextRegion::Current {
        let mut d_depth = if split_region == TextRegion::Deleted {
            1
        } else {
            0
        };
        let mut i_depth = if split_region == TextRegion::Inserted {
            1
        } else {
            0
        };
        for &c in doc.node(owner).children.iter().skip(split_text_idx + 1) {
            match &doc.node(c).kind {
                NodeKind::Text { .. } => {
                    split_region_continues = true;
                    break;
                }
                NodeKind::Property { key, .. }
                    if is_change_opener(key) || is_change_closer(key) =>
                {
                    let d = advance_change_depths(key, d_depth, i_depth);
                    d_depth = d.0;
                    i_depth = d.1;
                    if d_depth == 0 && i_depth == 0 {
                        break;
                    }
                }
                _ => {}
            }
        }
    }

    Ok(ParagraphSplit {
        owner,
        index: split_text_idx + 1,
        region: split_region,
        info: split_region_info,
        continues: split_region_continues,
    })
}

impl ParagraphSplit {
    fn insert(
        self,
        doc: &mut Document,
        payload: &[NodeId],
        track_changes: bool,
        insert_aid: i32,
        insert_ts: &str,
    ) {
        let Self {
            owner,
            index,
            region,
            info,
            continues,
        } = self;
        let share_closer = doc.node(owner).children.get(index).is_some_and(|&id| {
            matches!(&doc.node(id).kind, NodeKind::Property {key, ..} if key == "change_unchanged")
        });
        let mut added = Vec::new();
        for &template in payload {
            let copy = doc.clone_subtree(template);
            if !track_changes || matches!(doc.node(copy).kind, NodeKind::Property { .. }) {
                added.push(copy);
                continue;
            }
            let Some(ref info) = info else {
                added.extend(wrap_in_change_markers(
                    doc,
                    &[copy],
                    ChangeKind::Inserted,
                    insert_aid,
                    insert_ts,
                ));
                continue;
            };
            if region == TextRegion::Inserted && info.author == insert_aid {
                added.push(copy);
                if insert_ts.parse::<i64>().unwrap_or(0) > info.ts.parse::<i64>().unwrap_or(0) {
                    set_prop_value(
                        doc,
                        info.opener,
                        &info.key,
                        Some(&format!("{insert_aid} {insert_ts}")),
                    );
                }
            } else {
                added.push(alloc_prop(
                    doc,
                    "change_inserted",
                    Some(&format!("{insert_aid} {insert_ts}")),
                ));
                added.push(copy);
                if continues {
                    added.push(alloc_prop(
                        doc,
                        &info.key,
                        Some(&format!("{} {}", info.author, info.ts)),
                    ));
                } else if !share_closer {
                    added.push(alloc_prop(doc, "change_unchanged", None));
                }
            }
        }
        doc.node_mut(owner).children.splice(index..index, added);
    }
}

struct SplitPoint {
    owner: NodeId,
    child_index: usize,
    offset: usize,
    region: TextRegion,
}

struct SplitMatches {
    count: usize,
    first: Option<SplitPoint>,
    rejected_text_match: bool,
}

fn find_split_matches(
    doc: &Document,
    target: NodeId,
    env: &MutationEnv<'_>,
    needle: &str,
    scope: Option<&ScopePredicate>,
    branches: &HashMap<String, bool>,
) -> SplitMatches {
    let mut matches = SplitMatches {
        count: 0,
        first: None,
        rejected_text_match: false,
    };
    let include_deleted = scope.is_some_and(ScopePredicate::includes_deleted);
    for owner in prose_owners(doc, target, branches) {
        let inherited = env.traversal.get(&owner);
        let opts = ConcatOpts {
            include_deleted,
            inherited_state: inherited.cloned(),
            ..ConcatOpts::default()
        };
        let (segments, text) = concatenate_text_nodes(doc, owner, &opts);
        for hit in direct_text_matches(doc, owner, &segments, &text, needle, |runs| {
            scope.is_none_or(|scope| scope.matches_span(runs))
        }) {
            if hit.crossed_block {
                continue;
            }
            matches.count += 1;
            matches.first.get_or_insert_with(|| {
                let (segment, offset) = hit.locate(hit.bytes.end - 1);
                SplitPoint {
                    owner,
                    child_index: segment.child_index,
                    offset: offset + 1,
                    region: traversal_region(&segment.state),
                }
            });
        }
        if matches.count == 0 && !include_deleted {
            matches.rejected_text_match |= rejected_text_contains(doc, owner, needle, inherited);
        }
    }
    matches
}

fn pre_scan_split(
    doc: &Document,
    nodes: &[NodeId],
    env: &MutationEnv<'_>,
    needle: &str,
    scopes: &HashMap<NodeId, ScopePredicate>,
    branches: &HashMap<String, bool>,
) -> Result<(), CliError> {
    let mut k = 0usize;
    let mut m = 0usize;
    let mut z = 0usize;
    let mut rejected_text_match = false;
    for &target in nodes {
        let matches = find_split_matches(doc, target, env, needle, scopes.get(&target), branches);
        let total = matches.count;
        if total == 0 {
            z += 1;
            rejected_text_match |= matches.rejected_text_match;
        } else if total == 1 {
            k += 1;
        } else {
            m += 1;
        }
    }
    if z == 0 && m == 0 {
        return Ok(());
    }
    let occurrence = if k == 0 && m == 0 {
        "appears in none of them".to_string()
    } else {
        let mut parts = Vec::new();
        if k > 0 {
            parts.push(format!("appears exactly once in {k} of them"));
        }
        if m > 0 {
            parts.push(format!("multiple times in {m}"));
        }
        if z > 0 {
            parts.push("in none of the others".into());
        }
        parts.join(" and ")
    };
    let mut msg = format!(
        "split-after: the selector matched {} blocks. The substring '{needle}' {occurrence} in the selected text. split-after only proceeds when the substring appears exactly once in every matched block.",
        nodes.len()
    );
    if z > 0
        && let Some(hint) = hidden_prose_hint(doc, env, needle)
    {
        msg.push_str(hint);
    }
    if rejected_text_match {
        msg.push_str(REJECTED_TEXT_HINT);
    }
    Err(CliError::new(
        if z > 0 {
            "SPLIT_NO_MATCH"
        } else {
            "SPLIT_AMBIGUOUS"
        },
        msg,
    ))
}

fn snippet_blocks(snippet: &Document) -> Vec<NodeId> {
    snippet
        .node(snippet.root())
        .children
        .iter()
        .copied()
        .filter(|&id| {
            matches!(
                snippet.node(id).kind,
                NodeKind::Block { .. } | NodeKind::Property { .. }
            )
        })
        .collect()
}

/// A paragraph inside another paragraph makes LyX drop the text after
/// the inner end marker. Check the parent-child pair both at an insertion
/// point and inside a supplied snippet, independent of the position flag.
fn check_placement(
    doc: &Document,
    parent: NodeId,
    child: NodeId,
    code: &str,
) -> Result<(), CliError> {
    match (block_tag(doc, parent), block_tag(doc, child)) {
        (Some("layout"), Some("layout")) => Err(CliError::new(
            code,
            "Cannot insert a layout inside another layout. Select the enclosing layout and use 'before' or 'after' to add a paragraph beside it.",
        )),
        (Some("body"), Some("inset")) => Err(CliError::new(
            code,
            "Cannot insert inset directly into the document body. Insets must be inside a layout (e.g. Standard).",
        )),
        _ => Ok(()),
    }
}

fn copy_snippet(dest: &mut Document, src: &Document, id: NodeId) -> Result<NodeId, CliError> {
    let node = src.node(id);
    if let NodeKind::Block {
        tag,
        args,
        is_begin_variant: true,
    } = &node.kind
        && tag == "inset"
        && let Some(warning) = validate_inset_type(args.as_deref())
    {
        push_warning(warning);
    }
    let new_id = dest.alloc(node.kind.clone());
    for &child in &node.children {
        check_placement(src, id, child, "INVALID_RAW")?;
        let copied = copy_snippet(dest, src, child)?;
        dest.push_child(new_id, copied);
    }
    Ok(new_id)
}

fn build_footnote(doc: &mut Document, text: &str) -> NodeId {
    let inset = alloc_block(doc, "inset", Some("Foot"));
    let layout = alloc_block(doc, "layout", Some("Plain Layout"));
    let t = alloc_text(doc, text);
    doc.set_children(layout, vec![t]);
    let kids = vec![
        alloc_text(doc, "status collapsed"),
        alloc_text(doc, ""),
        layout,
        alloc_text(doc, ""),
    ];
    doc.set_children(inset, kids);
    inset
}
