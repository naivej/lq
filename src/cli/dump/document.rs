//! Validate the input before sending any JSON. A page hidden entirely
//! below the cutoff contributes counts but no bytes to the second pass.
use crate::annotated::{ChildCounts, OutputNode};
use crate::ast::Syntax;
use crate::cli::common::{CliError, read_lyx_source, visit_lyx_windows};
use crate::parser::stream::SavedWindow;
use crate::text_utils::{TextRegion, advance_region};
use serde::ser::{Serialize, SerializeSeq, Serializer};
use std::cell::{Cell, RefCell};
use std::iter::Peekable;

pub(super) struct DocumentDump {
    windows: Vec<SavedWindow>,
    limit: usize,
    collapsed: Vec<ChildCounts>,
    pub depth: usize,
}

impl DocumentDump {
    fn new(limit: usize) -> Self {
        let mut collapsed = Vec::new();
        if limit == 0 {
            collapsed.push(ChildCounts::default());
        }
        Self {
            windows: Vec::new(),
            limit,
            collapsed,
            depth: 0,
        }
    }

    pub fn read(path: &str, limit: usize) -> Result<Self, CliError> {
        let mut data = Self::new(limit);
        if !visit_lyx_windows(path, false, |window| {
            if let Some(batch) = window.retain(|depth, _, kind| data.observe(depth, kind))? {
                data.windows.push(batch);
            }
            Ok(())
        })? {
            data = Self::new(limit);
            let batch = SavedWindow::document(read_lyx_source(path)?, |depth, _, kind| {
                data.observe(depth, kind);
            })
            .map_err(|e| CliError::new("PARSE_ERROR", e.message))?;
            data.windows.push(batch);
        }
        Ok(data)
    }

    fn observe(&mut self, depth: usize, kind: Syntax<'_>) -> bool {
        if depth == self.limit {
            self.collapsed.last_mut().unwrap().add(kind);
        }
        if depth >= self.limit {
            return false;
        }
        if matches!(kind, Syntax::Block { .. }) {
            self.depth = self.depth.max(depth + 1);
            if depth + 1 == self.limit {
                self.collapsed.push(ChildCounts::default());
            }
        }
        true
    }
}

impl Serialize for DocumentDump {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let visible = self
            .windows
            .iter()
            .flat_map(SavedWindow::events)
            .filter(|&(depth, _, _)| depth < self.limit);
        OutputNode {
            kind: Syntax::Document,
            region: Some(TextRegion::Current),
            line: None,
            children: Children {
                events: &RefCell::new(visible.peekable()),
                collapsed: &Cell::new(&self.collapsed),
                depth: 0,
                limit: self.limit,
                inherited: TextRegion::Current,
            },
        }
        .serialize(serializer)
    }
}

/// Every child consumes its own descendants before the next sibling.
/// A shallower event belongs to the caller and is left on the cursor.
struct Children<'a, I: Iterator> {
    events: &'a RefCell<Peekable<I>>,
    collapsed: &'a Cell<&'a [ChildCounts]>,
    depth: usize,
    limit: usize,
    inherited: TextRegion,
}

impl<'s, I: Iterator<Item = (usize, u32, Syntax<'s>)>> Serialize for Children<'_, I> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if self.depth == self.limit {
            let (counts, rest) = self.collapsed.get().split_first().unwrap();
            self.collapsed.set(rest);
            return counts.serialize(serializer);
        }
        let mut children = serializer.serialize_seq(None)?;
        let mut region = self.inherited;
        loop {
            let next = self
                .events
                .borrow_mut()
                .next_if(|&(depth, _, _)| depth == self.depth);
            let Some((_, _, kind)) = next else { break };
            children.serialize_element(&OutputNode {
                kind,
                region: Some(region),
                line: None,
                children: Self {
                    depth: self.depth + 1,
                    inherited: region,
                    ..*self
                },
            })?;
            if let Syntax::Property { key, .. } = kind {
                region = advance_region(region, self.inherited, key);
            }
        }
        children.end()
    }
}
