//! Find in the borrowed source. Retain only open paragraphs, and keep
//! validating delimiters even when every open paragraph already matched.
use super::{Pattern, Search};
use crate::ast::{Document, NodeId, Syntax};
use crate::parser::{DocumentSection, ParseError, TreeBuilder, visit_document};
use crate::text_utils::{ChangeContext, branches::HiddenInsets};

struct Frame<'a> {
    line: u32,
    changes: ChangeContext,
    search: Option<Search<'a>>,
}

/// Number of owners with a hit. A file without a document/body envelope
/// uses the tree walker's fragment rules instead.
pub(super) fn search(
    source: &str,
    pattern: &Pattern<'_>,
    word: bool,
    mut hits: Option<&mut Vec<u32>>,
) -> Result<Option<usize>, ParseError> {
    let hidden = HiddenInsets::scan(source)?;
    let mut frames: Vec<Frame<'_>> = Vec::new();
    let mut total = 0;
    let mut close = |frames: &mut Vec<Frame<'_>>, keep| {
        while frames.len() > keep {
            let frame = frames.pop().unwrap();
            if let Some(mut search) = frame.search
                && search.finish(pattern, word)
            {
                total += 1;
                if let Some(lines) = &mut hits {
                    lines.push(frame.line);
                }
            }
        }
    };

    let mut section = DocumentSection::default();
    let mut body = false;
    visit_document(source, |depth, line, kind| {
        if !section.visit(depth, kind, "body") {
            return;
        }
        if depth == 1 {
            body = true;
            frames.push(Frame {
                line,
                changes: ChangeContext::CURRENT,
                search: None,
            });
            return;
        }
        close(&mut frames, depth - 1);
        // No frame inside a deleted or non-output inset, or outside the body.
        let Some(parent) = frames.get_mut(depth - 2) else {
            return;
        };
        let accepted = !parent.changes.deleted();
        if let Some(search) = &mut parent.search {
            search.node(kind, accepted, pattern, word);
        }
        match kind {
            Syntax::Property { key, .. } => parent.changes.advance(key),
            Syntax::Block { tag, args, .. }
                if accepted
                    && !matches!(tag, "header" | "preamble")
                    && !hidden.hidden(line, tag, args) =>
            {
                let ert = tag == "inset" && args.is_some_and(|arg| arg.trim() == "ERT");
                let changes = parent.changes.enter();
                frames.push(Frame {
                    line,
                    changes,
                    search: (tag == "layout" || ert).then(|| Search::new(ert)),
                });
            }
            _ => {}
        }
    })?;
    close(&mut frames, 0);
    Ok(body.then_some(total))
}

/// Replay hits in document order. Keep a matched paragraph's entire
/// subtree for its excerpt, and every block for global selector ranks.
/// Branch definitions and parameters are needed even outside a hit, e.g.
/// a match inside an inverted branch must still have a visible address.
pub(super) fn excerpts(
    source: &str,
    hits: &mut [u32],
) -> Result<(Document, Vec<NodeId>), ParseError> {
    hits.sort_unstable();
    let mut nodes = Vec::with_capacity(hits.len());
    let mut tree = TreeBuilder::new();
    let mut outer = None;
    let mut parameters = None;
    visit_document(source, |depth, line, kind| {
        if outer.is_some_and(|start| depth <= start) {
            outer = None;
        }
        if let Syntax::Block { tag, args, .. } = kind {
            let id = tree.push(depth, line, kind);
            if hits.get(nodes.len()) == Some(&line) {
                nodes.push(id);
                outer.get_or_insert(depth);
            }
            parameters = (tag == "branch"
                || (tag == "inset" && args.is_some_and(|s| s.trim().starts_with("Branch "))))
            .then_some(depth + 1);
        } else if outer.is_some() || parameters == Some(depth) {
            tree.push(depth, line, kind);
        }
    })?;
    Ok((tree.doc, nodes))
}
