//! The selector engine and the streaming structural reader share the
//! same excerpt formatter, count semantics and UTF-16 output warning.
mod blocks;

use crate::ast::{Document, NodeId, Syntax};
use crate::cli::common::{print_json, push_warning};
use crate::cli::projection::Projection;
use crate::excerpt::extract_all_text;
use crate::parser::TreeBuilder;
use crate::query::Tally;
use crate::text_utils::{
    TextRegion, advance_region, is_change_marker_key, is_paragraph_block, separate_paragraph,
};
use serde::{Serialize, Serializer};
use std::collections::BTreeMap;
use std::fmt::{self, Write};

#[derive(Serialize)]
struct Output<T> {
    #[serde(skip_serializing_if = "Option::is_none")]
    count: Option<BTreeMap<String, usize>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    line: Option<u32>,
    text: T,
}

// Count matches even when their excerpts are empty, but leave gaps only
// between nonempty excerpts. A single match can span many input windows.
struct Joined<'a> {
    out: &'a mut dyn Write,
    units: usize,
    matches: usize,
    separate: bool,
}

impl Joined<'_> {
    fn begin(&mut self) {
        self.matches += 1;
        self.separate = self.units != 0;
    }
}

impl Write for Joined<'_> {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        if text.is_empty() {
            return Ok(());
        }
        if self.separate {
            self.out.write_str("\n\n")?;
            self.units += 2;
            self.separate = false;
        }
        self.units += text.encode_utf16().count();
        self.out.write_str(text)
    }
}

struct Excerpts<F>(F);

impl<F: Fn(&mut Joined<'_>) -> fmt::Result> Serialize for Excerpts<F> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        // serde_json escapes each fragment directly into the output buffer.
        serializer.collect_str(self)
    }
}

impl<F: Fn(&mut Joined<'_>) -> fmt::Result> fmt::Display for Excerpts<F> {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut joined = Joined {
            out,
            units: 0,
            matches: 0,
            separate: false,
        };
        (self.0)(&mut joined)?;
        joined.out.write_str("\n")?;
        let units = joined.units + 1;
        let matches = joined.matches;
        if units > 10 * 1024 {
            let size_kb = (units + 512) / 1024;
            push_warning(format!(
                "--text-only output is {size_kb}KB across {matches} nodes. Consider a more specific selector to reduce noise."
            ));
        }
        Ok(())
    }
}

fn print(
    count: Option<BTreeMap<String, usize>>,
    line: Option<u32>,
    visit: impl Fn(&mut Joined<'_>) -> fmt::Result,
) {
    print_json(Output {
        count,
        line,
        text: Excerpts(visit),
    });
}

pub(super) fn read_nodes(
    doc: &Document,
    nodes: &[NodeId],
    region: &dyn Fn(NodeId) -> TextRegion,
    count: bool,
    source_lines: bool,
) {
    let count = count.then(|| {
        let mut tally = Tally::default();
        for &id in nodes {
            tally.add(doc.kind(id).label(), 1);
        }
        tally.finish()
    });
    let line = match nodes {
        &[id] if source_lines => doc.line(id),
        _ => None,
    };
    print(count, line, |out| {
        for &id in nodes {
            out.begin();
            out.write_str(&text_of_node(doc, id, region(id)))?;
        }
        Ok(())
    });
}

pub(super) fn read_selected(rows: &Projection, count: bool, source_lines: bool) {
    let locate = source_lines && rows.count() == 1;
    let mut tally = count.then(Tally::default);
    let mut line = None;
    if count || locate {
        for row in rows.rows().filter(|row| row.selected.is_some()) {
            if let Some(tally) = &mut tally {
                tally.add(row.kind.label(), 1);
            }
            if locate {
                line = Some(row.line);
                break;
            }
        }
    }
    print(tally.map(Tally::finish), line, |out| {
        let mut blocks = blocks::Blocks::default();
        let mut tree = TreeBuilder::new();
        let mut cursor = rows.cursor();
        while let Some(row) = cursor.next_selected() {
            let region = row.selected.unwrap();
            out.begin();
            match row.kind {
                Syntax::Block { tag, .. } if tag != "inset" && region == TextRegion::Current => {
                    blocks.write(row, &mut cursor, &mut tree, out)?;
                }
                Syntax::Property { .. } => {
                    out.write_str(crate::excerpt::leaf(row.kind, false).0.trim())?
                }
                Syntax::Text(text) if region == TextRegion::Current => {
                    out.write_str(text.trim())?
                }
                _ => {
                    let id = cursor.materialize(row, &mut tree);
                    out.write_str(&text_of_node(&tree.doc, id, region))?;
                }
            }
        }
        Ok(())
    });
}

fn block_prefix(doc: &Document, id: NodeId) -> String {
    if matches!(doc.kind(id), Syntax::Block { .. }) {
        doc.kind(id).label().to_string()
    } else {
        String::new()
    }
}

fn set_inline_region(out: &mut String, open: &mut TextRegion, next: TextRegion) {
    if *open == next {
        return;
    }
    if *open != TextRegion::Current {
        out.push('}');
    }
    match next {
        TextRegion::Deleted => out.push_str("\\change_deleted{"),
        TextRegion::Inserted => out.push_str("\\change_inserted{"),
        TextRegion::Current => {}
    }
    *open = next;
}

fn append_contextual_children(
    doc: &Document,
    node: NodeId,
    inherited: TextRegion,
    out: &mut String,
    open: &mut TextRegion,
) {
    let mut state = inherited;
    let mut after_paragraph = false;
    for &child in doc.children(node) {
        let start = out.len();
        match doc.kind(child) {
            Syntax::Property { key, .. } if is_change_marker_key(key) => {
                set_inline_region(out, open, TextRegion::Current);
                state = advance_region(state, inherited, key);
                set_inline_region(out, open, state);
            }
            Syntax::Block { tag, .. } if tag != "inset" => {
                append_contextual_children(doc, child, state, out, open);
                set_inline_region(out, open, state);
            }
            _ => {
                set_inline_region(out, open, state);
                out.push_str(&extract_all_text(doc, child, usize::MAX, false));
            }
        }
        separate_paragraph(
            out,
            start,
            is_paragraph_block(doc, child),
            &mut after_paragraph,
        );
    }
}

fn selected_text(doc: &Document, node: NodeId) -> String {
    // ERT layouts are stored as opaque lines. Decode only a direct match,
    // leaving the compact inset marker in excerpts of its parent.
    if crate::text_utils::inset_args(doc, node) == Some("ERT") {
        let tex = crate::prose::ert_text(doc, node);
        if !tex.is_empty() {
            return format!(" inset[ERT] ({tex}) ");
        }
    }
    extract_all_text(doc, node, usize::MAX, false)
}

fn contextual_text(doc: &Document, node: NodeId, state: TextRegion) -> String {
    if matches!(doc.kind(node), Syntax::Property { .. } | Syntax::Document) {
        return extract_all_text(doc, node, usize::MAX, false);
    }
    if state == TextRegion::Current {
        return selected_text(doc, node);
    }
    let mut text = String::new();
    let mut open = TextRegion::Current;
    set_inline_region(&mut text, &mut open, state);
    if matches!(doc.kind(node), Syntax::Block { tag, .. } if tag != "inset") {
        append_contextual_children(doc, node, state, &mut text, &mut open);
    } else {
        text.push_str(&selected_text(doc, node));
    }
    set_inline_region(&mut text, &mut open, TextRegion::Current);
    text
}

fn text_of_node(doc: &Document, id: NodeId, inherited: TextRegion) -> String {
    let prefix = block_prefix(doc, id);
    if matches!(doc.kind(id), Syntax::Block { tag: "inset", .. }) {
        let mut prose = String::new();
        let mut state = inherited;
        for &child in doc.children(id) {
            match doc.kind(child) {
                Syntax::Property { key, .. } => state = advance_region(state, inherited, key),
                Syntax::Block { tag: "layout", .. } => {
                    if prose.is_empty() {
                        prose.push_str(&prefix);
                        prose.push(' ');
                    } else {
                        prose.push('\n');
                    }
                    prose.push_str(&block_prefix(doc, child));
                    prose.push(' ');
                    prose.push_str(contextual_text(doc, child, state).trim());
                }
                _ => {}
            }
        }
        if !prose.is_empty() {
            return prose;
        }
        return contextual_text(doc, id, inherited).trim().to_owned();
    }
    let text = contextual_text(doc, id, inherited);
    if prefix.is_empty() {
        text.trim().to_owned()
    } else {
        format!("{prefix} {}", text.trim())
    }
}
