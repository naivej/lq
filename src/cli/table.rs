//! Select one Outline grid and dispatch its read or edit.

use super::common::{
    CliError, ParsedArgs, UserConfig, assert_no_selector_mistakes, load_lyx_full, print_json,
    push_warning, read_payload, scoped_nodes, with_line,
};
use super::mutate::{MutationEnv, commit_and_refresh, handle_refresh_pre, now_ts};
use super::outline::{Entry, table_entries};
use crate::address::QueryIndex;
use crate::ast::{Document, NodeId};
use crate::lyxserver::RefreshMode;
use crate::query::{group_non_output_scope, parse_selector, query_groups};
use crate::table::{self, TableError, is_op, parse_index_token};
use crate::text_utils::{TextRegion, traversal_region};
use crate::tracked_changes::{
    ensure_tracking_changes_in_header, prepare_author_id, register_author,
};
use crate::undo::{SnapshotEntry, SnapshotMode, begin_snapshots};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::Path;

#[derive(Clone, Copy)]
enum Picker<'a> {
    OnlyGrid,
    Nth(usize),
    Number(&'a str),
    Selector(&'a str),
}

struct Request<'a> {
    picker: Picker<'a>,
    scope: Option<&'a str>,
    operation: Option<&'a str>,
    index: Option<usize>,
    data: Option<&'a str>,
}

#[derive(Serialize)]
struct TableOutput {
    #[serde(flatten)]
    summary: Value,
    #[serde(flatten)]
    contents: Option<table::GridRead>,
}

struct ResultEnvelope {
    output: Value,
    contents: Option<table::GridRead>,
    grid: NodeId,
    snapshots: Option<Vec<SnapshotEntry>>,
    warnings: Vec<String>,
}

pub fn run_table(
    doc: &mut Document,
    mut env: MutationEnv<'_>,
    config: &UserConfig,
) -> Result<(), CliError> {
    let (selector, operation) = parse_positionals(env.rest)?;
    let picker = parse_picker(selector, env.flags)?;
    let use_data = matches!(operation, Some("set" | "add-row" | "add-column"));
    let use_index = matches!(
        operation,
        Some("add-row" | "add-column" | "delete-row" | "delete-column")
    );
    if !use_data && (env.flags.str("data").is_some() || env.flags.str("data-file").is_some()) {
        return Err(CliError::new(
            "INVALID_FLAG",
            "Use --data or --data-file with set, add-row, or add-column.",
        ));
    }
    if !use_index && env.flags.str("index").is_some() {
        return Err(CliError::new(
            "INVALID_FLAG",
            "Use --index with a row or column operation.",
        ));
    }
    let index = env
        .flags
        .str("index")
        .map(|raw| {
            parse_index_token(raw).filter(|&n| n > 0).ok_or_else(|| {
                CliError::new(
                    "INVALID_FLAG",
                    format!("Use a positive integer for --index. Got '{raw}'."),
                )
            })
        })
        .transpose()?;
    if matches!(operation, Some("delete-row" | "delete-column")) && index.is_none() {
        return Err(CliError::new(
            "MISSING_ARGS",
            "Use --index N to choose the row or column to delete.",
        ));
    }
    let data = read_payload(env.flags, "data", "data-file")?;
    if operation == Some("set") && data.is_none() {
        return Err(CliError::new(
            "MISSING_CONTENT",
            "Supply a JSON grid or sparse cell patch with --data or --data-file.",
        ));
    }
    let request = Request {
        picker,
        scope: env.flags.str("scope"),
        operation,
        index,
        data: data.as_deref(),
    };
    let refresh = |doc: &mut Document, env: &mut MutationEnv<'_>| -> Result<(), CliError> {
        handle_refresh_pre(env.file_path, env.refresh)?;
        let loaded = load_lyx_full(env.file_path, false)?;
        *doc = loaded.ast;
        env.input = loaded.text;
        Ok(())
    };
    let save_reload = env.refresh == RefreshMode::SaveReload;
    if save_reload && operation.is_some_and(|op| op != "set") {
        refresh(doc, &mut env)?;
    }
    let mut result = execute(doc, &env, config, &request)?;
    if save_reload && operation == Some("set") && result.snapshots.is_some() {
        // Reapply against the saved buffer. The payload, including stdin, is read once.
        refresh(doc, &mut env)?;
        result = execute(doc, &env, config, &request)?;
    }
    for warning in result.warnings {
        push_warning(warning);
    }
    let line = match result.snapshots {
        Some(pre) => commit_and_refresh(doc, &pre, &env)?.line(result.grid),
        None => env
            .source_lines
            .then_some(&*doc)
            .and_then(|doc| doc.line(result.grid)),
    };
    print_json(TableOutput {
        summary: with_line(result.output, line),
        contents: result.contents,
    });
    Ok(())
}

fn execute(
    doc: &mut Document,
    env: &MutationEnv<'_>,
    config: &UserConfig,
    request: &Request<'_>,
) -> Result<ResultEnvelope, CliError> {
    let (addresses, traversal, entries) = table_entries(doc, Path::new(env.file_path), config);
    let entry = select_grid(doc, &addresses, &entries, request, env.file_path)?;
    let grid = entry.node;
    let owner = entry
        .parent
        .map(|parent| &entries[parent].value)
        .unwrap_or(&entry.value);
    let number = &owner["number"];
    let mut output = json!({
        "nth": entry.nth,
        "number": number,
        "grid_at": entry.value["grid_at"],
    });
    let Some(op) = request.operation else {
        let contents =
            table::read_grid(doc, grid, &addresses, env.source_lines).map_err(map_error)?;
        let payload = output.as_object_mut().unwrap();
        payload.insert("kind".into(), entry.value["kind"].clone());
        let region = match traversal.get(&grid).map(traversal_region) {
            Some(TextRegion::Inserted) => "inserted",
            Some(TextRegion::Deleted) => "deleted",
            _ => "current",
        };
        payload.insert("region".into(), json!(region));
        for key in ["float_at", "caption", "label", "labels", "number_reason"] {
            if let Some(field) = owner.get(key) {
                payload.insert(key.into(), field.clone());
            }
        }
        return Ok(ResultEnvelope {
            output,
            contents: Some(contents),
            grid,
            snapshots: None,
            warnings: Vec::new(),
        });
    };
    let nth = entry.nth;
    drop(traversal);
    drop(entries);
    output["op"] = json!(op);
    let (author, new_author_header) = if env.track_changes {
        prepare_author_id(doc, env.author_name).map_err(|err| env.author_error(err))?
    } else {
        (0, None)
    };
    let ts = now_ts();
    let mut warnings = Vec::new();
    let snapshots = if op == "set" {
        let tracking = env.track_changes.then_some((author, ts.as_str()));
        let edit = table::prepare_set(doc, grid, request.data.unwrap(), &addresses, tracking, nth)
            .map_err(map_error)?;
        output["rows"] = json!(edit.rows);
        output["columns"] = json!(edit.columns);
        if edit.is_empty() {
            return Ok(ResultEnvelope {
                output,
                contents: None,
                grid,
                snapshots: None,
                warnings,
            });
        }
        let before = begin_snapshots(doc, &[grid], SnapshotMode::OnNode);
        warnings.extend(edit.warnings.iter().cloned());
        edit.apply(doc);
        before
    } else {
        let before = begin_snapshots(doc, &[grid], SnapshotMode::OnNode);
        let result = match op {
            "add-row" => table::add_row(
                doc,
                grid,
                request.index,
                request.data,
                env.track_changes,
                author,
                &ts,
            ),
            "add-column" => table::add_column(
                doc,
                grid,
                request.index,
                request.data,
                env.track_changes,
                author,
                &ts,
            ),
            "delete-row" => table::delete_row(
                doc,
                grid,
                request.index.unwrap(),
                env.track_changes,
                author,
                &ts,
            ),
            "delete-column" => table::delete_column(
                doc,
                grid,
                request.index.unwrap(),
                env.track_changes,
                author,
                &ts,
            ),
            _ => unreachable!("the table operation was parsed"),
        }
        .map_err(map_error)?;
        output["rows"] = json!(result.rows);
        output["columns"] = json!(result.columns);
        output["index"] = json!(result.index);
        let line = if op.ends_with("-row") {
            "row"
        } else {
            "column"
        };
        if result.already_deleted {
            warnings.push(format!(
                "That {line} is already marked deleted. Nothing changed."
            ));
            return Ok(ResultEnvelope {
                output,
                contents: None,
                grid,
                snapshots: None,
                warnings,
            });
        }
        if result.pending {
            warnings.push(format!(
                "That {line} already has a pending change. The delete still ran."
            ));
        }
        before
    };
    if env.track_changes {
        ensure_tracking_changes_in_header(doc);
        if let Some(header) = new_author_header {
            register_author(doc, header, author, env.author_name);
        }
    }
    Ok(ResultEnvelope {
        output,
        contents: None,
        grid,
        snapshots: Some(snapshots),
        warnings,
    })
}

fn parse_positionals(tokens: &[String]) -> Result<(Option<&str>, Option<&str>), CliError> {
    match tokens {
        [] => Ok((None, None)),
        [one] if is_op(one) => Ok((None, Some(one))),
        [one] => Ok((Some(one), None)),
        [selector, op] if !is_op(selector) && is_op(op) => Ok((Some(selector), Some(op))),
        [_, unexpected, ..] => Err(CliError::new(
            "INVALID_FLAG",
            format!("Unexpected argument '{unexpected}' for 'table'. Run 'lq table --help'."),
        )),
    }
}

fn parse_picker<'a>(
    selector: Option<&'a str>,
    flags: &'a ParsedArgs,
) -> Result<Picker<'a>, CliError> {
    let nth = flags.str("nth");
    let number = flags.str("number");
    if [selector, nth, number].into_iter().flatten().count() > 1 {
        return Err(CliError::new(
            "FLAG_CONFLICT",
            "Choose one table selector, --nth, or --number.",
        ));
    }
    if let Some(selector) = selector {
        let digits = selector.strip_prefix(['+', '-']).unwrap_or(selector);
        if !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(CliError::new(
                "INVALID_FLAG",
                "Bare table indexes are removed. Run 'lq outline FILE table' and use grid_at, --nth with the Outline position, or --number with the displayed number.",
            ));
        }
        return Ok(Picker::Selector(selector));
    }
    if let Some(nth) = nth {
        return nth
            .trim()
            .parse::<usize>()
            .ok()
            .filter(|&nth| nth > 0)
            .map(Picker::Nth)
            .ok_or_else(|| {
                CliError::new(
                    "INVALID_FLAG",
                    "Use a positive Outline position for --nth. Run 'lq outline FILE table'.",
                )
            });
    }
    match number {
        Some("") => Err(CliError::new(
            "INVALID_FLAG",
            "Supply a displayed number to --number. Use --nth N for an unnumbered grid.",
        )),
        Some(number) => Ok(Picker::Number(number)),
        None => Ok(Picker::OnlyGrid),
    }
}

fn select_grid<'a>(
    doc: &Document,
    addresses: &QueryIndex,
    entries: &'a [Entry],
    request: &Request<'_>,
    file: &str,
) -> Result<&'a Entry, CliError> {
    let scope = request
        .scope
        .map(|selector| scoped_nodes(doc, selector, &addresses.visibility))
        .transpose()?;
    let eligible = |node| {
        scope.as_ref().map_or_else(
            || addresses.visibility.is_visible(node),
            |scope| scope.contains(&node),
        )
    };

    let mut grids = HashSet::new();
    match request.picker {
        Picker::OnlyGrid => {
            grids.extend(entries.iter().enumerate().filter_map(|(index, entry)| {
                (!entry.container && eligible(entry.node)).then_some(index)
            }));
            if grids.is_empty() {
                return Err(CliError::new(
                    "NO_MATCH",
                    format!(
                        "No editable grids in scope. Run 'lq outline \"{file}\" table' to inspect tables, or insert one with 'lq insert \"{file}\" \"<selector>\" after --table '[[\"A\"]]'."
                    ),
                ));
            }
        }
        Picker::Nth(_) | Picker::Number(_) => {
            let matches: Vec<_> = entries
                .iter()
                .enumerate()
                .filter_map(|(index, entry)| {
                    let matched = match request.picker {
                        Picker::Nth(nth) => entry.nth == nth,
                        Picker::Number(number) => entry.value["number"].as_str() == Some(number),
                        _ => unreachable!(),
                    };
                    (matched && eligible(entry.node)).then_some(index)
                })
                .collect();
            if matches.len() > 1 {
                // Parents precede children, so a single pass expands every
                // matching float, including nested subtables.
                let mut included = vec![false; entries.len()];
                for i in matches {
                    included[i] = true;
                }
                let mut choices = Vec::new();
                for (i, entry) in entries.iter().enumerate() {
                    if entry.parent.is_some_and(|p| included[p]) {
                        included[i] = true;
                    }
                    if included[i] && eligible(entry.node) {
                        choices.push(i);
                    }
                }
                return Err(choice_error(
                    "More than one Outline item has that displayed number.",
                    entries,
                    choices,
                ));
            }
            for entry in matches {
                add_grids(entry, entries, addresses, &eligible, &mut grids)?;
            }
        }
        Picker::Selector(selector) => {
            assert_no_selector_mistakes(Some(selector))?;
            let invalid =
                |error: crate::query::QueryError| CliError::new("INVALID_SELECTOR", error.message);
            let groups = parse_selector(selector).map_err(invalid)?;
            let matches = query_groups(doc, &groups, &addresses.visibility).map_err(invalid)?;
            let by_node: HashMap<_, _> = entries
                .iter()
                .enumerate()
                .map(|(i, e)| (e.node, i))
                .collect();
            for (group, nodes) in groups.iter().zip(matches) {
                let non_output = group_non_output_scope(group);
                let eligible = |node| {
                    scope.as_ref().map_or_else(
                        || non_output.permits(doc, &addresses.visibility, node),
                        |scope| scope.contains(&node),
                    )
                };
                let mut expanded = HashSet::new();
                for node in nodes.into_iter().filter(|&node| eligible(node)) {
                    let nearest = std::iter::once(node)
                        .chain(addresses.ancestors(node))
                        .find_map(|node| by_node.get(&node).copied());
                    if let Some(entry) = nearest {
                        if !entries[entry].container || expanded.insert(entry) {
                            add_grids(entry, entries, addresses, &eligible, &mut grids)?;
                        }
                    } else {
                        grids.extend(
                            addresses
                                .descendants(node, entries, |e| e.node)
                                .filter(|&i| !entries[i].container && eligible(entries[i].node)),
                        );
                    }
                }
            }
        }
    }
    match grids.len() {
        0 => Err(CliError::new(
            "NO_MATCH",
            format!("No matching grid. Run 'lq outline {file} table'."),
        )),
        1 => Ok(&entries[*grids.iter().next().unwrap()]),
        _ => Err(choice_error("More than one grid matches.", entries, grids)),
    }
}

fn under_entry(entries: &[Entry], index: usize, owner: usize) -> bool {
    std::iter::successors(entries[index].parent, |&parent| entries[parent].parent)
        .any(|parent| parent == owner)
}

fn add_grids(
    index: usize,
    entries: &[Entry],
    addresses: &QueryIndex,
    eligible: &impl Fn(NodeId) -> bool,
    grids: &mut HashSet<usize>,
) -> Result<(), CliError> {
    let entry = &entries[index];
    if !eligible(entry.node) {
        return Ok(());
    }
    if !entry.container {
        grids.insert(index);
        return Ok(());
    }
    let descendants = addresses.descendants(entry.node, entries, |e| e.node);
    let mut children = descendants
        .clone()
        .filter(|&child| {
            let item = &entries[child];
            item.parent == Some(index) && !item.container && eligible(item.node)
        })
        .peekable();
    if children.peek().is_none() {
        let alternatives = descendants
            .filter(|&child| eligible(entries[child].node) && under_entry(entries, child, index));
        return Err(choice_error(
            "This Outline item has no editable grid directly inside it.",
            entries,
            alternatives,
        ));
    }
    grids.extend(children);
    Ok(())
}

fn choice_error(
    message: &str,
    entries: &[Entry],
    candidates: impl IntoIterator<Item = usize>,
) -> CliError {
    let mut indices: Vec<_> = candidates.into_iter().collect();
    indices.sort_unstable();
    indices.dedup();
    let options: Vec<_> = indices
        .into_iter()
        .map(|index| {
            let entry = &entries[index];
            let mut value = json!({ "nth": entry.nth });
            for key in ["grid_at", "float_at", "line"] {
                if let Some(field) = entry.value.get(key) {
                    value[key] = field.clone();
                }
            }
            value
        })
        .collect();
    let mut error = CliError::new(
        "INVALID_CONTEXT",
        format!("{message} Run 'lq outline FILE table' and pass --nth N or the grid_at selector."),
    );
    if !options.is_empty() {
        error
            .details
            .insert("candidates".into(), Value::Array(options));
    }
    error
}

pub(super) fn map_error(error: TableError) -> CliError {
    let mut result = CliError::new(error.code, error.message);
    if let (Some(rows), Some(columns)) = (error.rows, error.columns) {
        result.details.insert("rows".into(), json!(rows));
        result.details.insert("columns".into(), json!(columns));
    }
    if let Some((r, c)) = error.coordinates {
        result.details.insert("r".into(), json!(r));
        result.details.insert("c".into(), json!(c));
    }
    if let Some(at) = error.at {
        result.details.insert("at".into(), json!(at));
    }
    result
}
