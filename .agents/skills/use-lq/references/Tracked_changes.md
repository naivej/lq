# Tracked changes

## Editing a reviewed document

- Check `header property[author]` and the configured author. A single saved match reuses that ID. If `AMBIGUOUS_AUTHOR` or `AUTHOR_ID_COLLISION` stops an edit, inspect the listed IDs. A distinct name can identify future work. It cannot undo another author's changes (`lq help tracked-changes`).
- Inspect the target paragraph with `read --text-only`. Current and inserted text make up the accepted reading. Use `:change(deleted)` deliberately to address rejected text. A tracked replacement there inserts the new text beside the deletion. `find` searches accepted text only.
- For a repeated phrase, include unchanged words in `set --find`. Tracking trims the unchanged ends. After a plain `set` rewrite spanning both sides of an inset, check the warning and the new position. The inset can move to the end. Use `--replace-all` only when replacing the insets too.
- LyX keeps one change at each position. Deleting another author's insertion can replace its attribution. Replaying that deletion can restore the text as ordinary current text. Inspect overlapping changes before acting.
- For `TRACKING_ERROR`, check the target. Use the layout's prose for a text edit or replace a whole inset when its metadata cannot carry change marks. A preamble line requires an authorized untracked edit. Preserve the user's tracking preference. See [inset data](Inset_data.md).

## Undo

**Last saved edit.** Run `lq undo file.lyx` from the same state scope for a tracked or plain mutation. A copy has its own path and no inherited snapshot. Check for snapshot warnings and external saves. Use the lq version that made the edit or a newer one.

**Selected tracked changes.** Replay acts on the configured author's direct changes in the selected blocks.

1. Inspect `lq outline file.lyx change`, optionally with `--scope "<section selector>"`. Check author IDs, including entries with a missing or conflicting name. If `paragraph_break` is true, inspect the next paragraph too. Rejecting an inserted break joins those paragraphs.
2. Choose the smallest block covering the intended marks. Several marks can share one `at`. Run `lq undo file.lyx "<at>"` once for that block if all its direct changes by this author should go. A substring restricts replay to matching change blocks (`lq help undo`).
3. Check the resulting text and run the scoped change list again. Replaying the outer Standard paragraph can leave marks in a table cell or footnote. Target the reported inner layout to reach its prose. For marked rows or columns, use the table's `grid_at`. A substring on a grid must identify a single axis.
