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
        chunks: Vec::new(),
        saved_lines: SavedLines(if source_lines {
            vec![0; doc.node_count()]
        } else {
            Vec::new()
        }),
        next_line: 1,
    };
    serialize_nodes(doc, &doc.node(doc.root()).children, &mut output);
    (output.chunks.join("\n"), output.saved_lines)
}

struct Output {
    chunks: Vec<String>,
    saved_lines: SavedLines,
    next_line: usize,
}

impl Output {
    fn push(&mut self, node: Option<NodeId>, chunk: String) {
        if !self.saved_lines.0.is_empty() {
            if let Some(id) = node {
                self.saved_lines.0[id.index()] = u32::try_from(self.next_line).unwrap_or_default();
            }
            // Each chunk also has a separator before the next chunk in the joined output.
            self.next_line += 1 + chunk.bytes().filter(|&byte| byte == b'\n').count();
        }
        self.chunks.push(chunk);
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
                let opening = match args {
                    Some(args) => format!("{prefix}{tag} {args}"),
                    None => format!("{prefix}{tag}"),
                };
                output.push(Some(id), opening);
                serialize_nodes(doc, &doc.node(id).children, output);
                output.push(None, format!("\\end_{tag}"));
            }
            NodeKind::Property { key, value } => {
                let property = match value {
                    Some(v) => format!("\\{key} {v}"),
                    None => format!("\\{key}"),
                };
                output.push(Some(id), property);
            }
            NodeKind::Text { text } => {
                output.push(Some(id), text.clone());
            }
        }
    }
}
