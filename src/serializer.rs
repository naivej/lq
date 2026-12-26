//! Line CST writer (Deno `serializer.ts`). Always joins with `\n`.

use crate::ast::{Document, NodeId, NodeKind};

pub fn serialize(doc: &Document) -> String {
    serialize_for_save(doc, false).0
}

/// Lines in the serialized revision. Only nodes reachable from the root can have a line.
pub(crate) struct SavedLines(Vec<u32>);

impl SavedLines {
    pub(crate) fn line(&self, id: NodeId) -> Option<u32> {
        self.0.get(id.index()).copied().filter(|&line| line > 0)
    }
}

pub(crate) fn serialize_for_save(doc: &Document, source_lines: bool) -> (String, SavedLines) {
    let mut output = Output {
        text: String::new(),
        first: true,
        saved_lines: SavedLines(if source_lines {
            vec![0; doc.node_count()]
        } else {
            Vec::new()
        }),
        next_line: 1,
    };
    serialize_nodes(doc, &doc.node(doc.root()).children, &mut output);
    (output.text, output.saved_lines)
}

struct Output {
    text: String,
    first: bool,
    saved_lines: SavedLines,
    next_line: usize,
}

impl Output {
    fn push(&mut self, node: Option<NodeId>, parts: &[&str]) {
        // An empty first chunk is a real line, so text.is_empty() alone is
        // insufficient to decide when the separator is due.
        if !self.first {
            self.text.push('\n');
        }
        self.first = false;
        if !self.saved_lines.0.is_empty() {
            if let Some(id) = node {
                self.saved_lines.0[id.index()] = u32::try_from(self.next_line).unwrap_or_default();
            }
            self.next_line += 1;
            for part in parts {
                self.next_line += part.bytes().filter(|&byte| byte == b'\n').count();
            }
        }
        for part in parts {
            self.text.push_str(part);
        }
    }
}

fn serialize_nodes(doc: &Document, ids: &[NodeId], output: &mut Output) {
    for &id in ids {
        match &doc.node(id).kind {
            NodeKind::Document => {
                serialize_nodes(doc, &doc.node(id).children, output);
            }
            NodeKind::Block {
                tag,
                args,
                is_begin_variant,
            } => {
                let prefix = if *is_begin_variant { "\\begin_" } else { "\\" };
                match args {
                    Some(args) => output.push(Some(id), &[prefix, tag, " ", args]),
                    None => output.push(Some(id), &[prefix, tag]),
                }
                serialize_nodes(doc, &doc.node(id).children, output);
                output.push(None, &["\\end_", tag]);
            }
            NodeKind::Property { key, value } => match value {
                Some(value) => output.push(Some(id), &["\\", key, " ", value]),
                None => output.push(Some(id), &["\\", key]),
            },
            NodeKind::Text { text } => {
                output.push(Some(id), &[text]);
            }
        }
    }
}
