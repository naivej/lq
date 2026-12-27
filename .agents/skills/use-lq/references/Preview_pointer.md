# Working from a Preview selection

Use the `lqsel.json` the user shares. Preview writes this temporary file next to the previewed document. A selection identifies a place to inspect. It may cover only part of the intended edit.

1. **Check the revision.** `file` names the saved document. `diskHash` is the SHA-256 of its saved bytes and `capturedAt` records the capture time. If `stale` is true, inspect only. Unsaved edits may need saving, or Preview may have lost track of the selection after a change. Get a fresh selection if it no longer maps uniquely. An older attachment can be out of date even with `stale: false`.
2. **Read the owner.** Use `lq read "<file>" "<selector>" --count --text-only`. For an object or a missing text match, inspect the same node with plain `read`. Verify the location and wording against the user's request before editing. If the selection moved, reopen the current record. Never apply an old positional selector to a different paragraph.
3. **Confirm the scope.** A nonempty `selectedText` is a clue to the intended passage. Find the exact saved phrase. For `multi: true`, the record covers the starting owner only. Inspect adjacent owners and establish the full range before editing. If the range is ambiguous, ask which passage to include. Empty text can mean a caret, citation, link or reference.

## Included documents and review marks

- For an Include, `file` and `selector` belong to the child. `via.file` and `via.selector` locate the Include in its parent. A dirty parent alone does not make the saved child stale.
- `mode` describes the displayed reading. In `original` the deleted text can be visible. In `clean` the accepted text is visible. In `tracked` inspect the saved change regions. `changeId` identifies a displayed change in that render, and can change on the next save. Use [tracked changes](Tracked_changes.md) for replay.
- Optional `line` and `via.line` are one-based locations for that saved revision. Use fresh links after a save.
