//! Find in the borrowed source. Retain only open paragraphs, and keep
//! validating delimiters even when every open paragraph already matched.
use super::{Pattern, Search};
use crate::ast::Syntax;
use crate::parser::{DocumentSection, ParseError, visit_document};
use crate::text_utils::{ChangeContext, branches::HiddenInsets};

struct Frame<'a> {
    changes: ChangeContext,
    search: Option<Search<'a>>,
}

/// Number of owners with a hit. A file without a document/body envelope
/// uses the tree walker's fragment rules instead.
pub(super) fn count(
    source: &str,
    pattern: &Pattern<'_>,
    word: bool,
) -> Result<Option<usize>, ParseError> {
    let hidden = HiddenInsets::scan(source)?;
    let mut frames: Vec<Frame<'_>> = Vec::new();
    let mut total = 0;
    let mut close = |frames: &mut Vec<Frame<'_>>, keep| {
        while frames.len() > keep {
            if let Some(mut search) = frames.pop().unwrap().search {
                total += usize::from(search.finish(pattern, word));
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
