use super::{Document, NodeId, SnapshotEntry, SnapshotMode, Syntax, get_header, is_block};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Coverage {
    All,
    Outermost,
}

/// A saved tree's IDs are in preorder. For a sparse edit, keep only the
/// selected IDs and jump directly to their ancestor paths. Dense edits
/// and editable library trees use a rank per node instead.
enum Targets {
    Preorder(Vec<(usize, usize)>),
    Indexed(Vec<usize>),
}

impl Targets {
    fn new(nodes: &[NodeId], count: usize, header: Option<NodeId>, preorder: bool) -> Self {
        if preorder && nodes.len() < count / 8 {
            let mut wanted = Vec::with_capacity(nodes.len() + 1);
            wanted.extend(
                nodes
                    .iter()
                    .enumerate()
                    .map(|(rank, id)| (id.index(), rank)),
            );
            if let Some(id) = header {
                // Visit the header even if it has no explicit rank.
                wanted.push((id.index(), usize::MAX));
            }
            wanted.sort_unstable_by(|a, b| b.cmp(a));
            return Self::Preorder(wanted);
        }
        let mut ranks = vec![usize::MAX; count];
        for (order, &id) in nodes.iter().enumerate().rev() {
            if let Some(rank) = ranks.get_mut(id.index()) {
                *rank = order;
            }
        }
        Self::Indexed(ranks)
    }

    fn next(&mut self, children: &[NodeId], start: usize, end: usize) -> Option<(usize, usize)> {
        let first = *children.get(start)?;
        match self {
            Self::Indexed(ranks) => {
                // A library document can share children. Only their first
                // occurrence participates, as in find_node_path.
                Some((
                    start,
                    std::mem::replace(&mut ranks[first.index()], usize::MAX),
                ))
            }
            Self::Preorder(wanted) => {
                // Discard duplicates and any descendants that an outer
                // snapshot already covers. The next sibling ends a subtree.
                while wanted.last().is_some_and(|&(id, _)| id < first.index()) {
                    wanted.pop();
                }
                let &(id, rank) = wanted.last()?;
                if id >= end {
                    return None;
                }
                let at = start + children[start + 1..].partition_point(|child| child.index() <= id);
                Some((
                    at,
                    if children[at].index() == id {
                        rank
                    } else {
                        usize::MAX
                    },
                ))
            }
        }
    }
}

/// A serialized parent already contains every descendant. During a CLI
/// edit keep only the outermost paths. Library callers can also request
/// individual children and restore their snapshots independently.
struct Plan {
    mode: SnapshotMode,
    coverage: Coverage,
    header: Option<NodeId>,
    targets: Targets,
    entries: Vec<(usize, SnapshotEntry)>,
}

impl Plan {
    fn collect(
        &mut self,
        doc: &Document,
        parent: NodeId,
        end: usize,
        path: &mut Vec<usize>,
        mut rank: usize,
    ) {
        let children = match self.coverage {
            Coverage::All => doc.children(parent),
            Coverage::Outermost => doc.before_edit(parent).children,
        };
        let start = self.entries.len();
        let mut next = 0;
        while let Some((pos, first)) = self.targets.next(children, next, end) {
            let id = children[pos];
            next = pos + 1;
            let block = match self.coverage {
                Coverage::All => is_block(doc, id),
                Coverage::Outermost => matches!(doc.before_edit(id).kind, Syntax::Block { .. }),
            };
            let mut own = if self.mode == SnapshotMode::OnParent || !block {
                rank = rank.min(first);
                usize::MAX
            } else {
                first
            };
            if self.header == Some(id) {
                self.header = None;
                // The implicit header follows all explicit targets.
                own = own.min(usize::MAX - 1);
            }
            if block && (self.coverage == Coverage::All || rank == usize::MAX) {
                path.push(pos);
                let limit = children.get(next).map_or(end, |id| id.index());
                self.collect(doc, id, limit, path, own);
                path.pop();
            }
        }
        if rank != usize::MAX {
            if self.coverage == Coverage::Outermost {
                // A later sibling may have selected this container after
                // some of its descendants were already collected.
                self.entries.truncate(start);
            }
            self.entries.push((
                rank,
                SnapshotEntry {
                    path: path.clone(),
                    children: children.to_vec(),
                },
            ));
        }
    }
}

pub(super) fn snapshot_entries(
    doc: &Document,
    nodes: &[NodeId],
    mode: SnapshotMode,
    coverage: Coverage,
    count: usize,
) -> Vec<SnapshotEntry> {
    let header = get_header(doc);
    let preorder = coverage == Coverage::Outermost && doc.checkpoint_in_preorder();
    let mut plan = Plan {
        mode,
        coverage,
        header,
        targets: Targets::new(nodes, count, header, preorder),
        entries: Vec::new(),
    };
    plan.collect(doc, doc.root(), count, &mut Vec::new(), usize::MAX);
    plan.entries.sort_unstable_by_key(|(rank, _)| *rank);
    plan.entries.into_iter().map(|(_, entry)| entry).collect()
}
