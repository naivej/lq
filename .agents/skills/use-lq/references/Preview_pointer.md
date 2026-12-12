# Preview pointer

Read `lqsel.json` (next to the previewed `.lyx`) when the user provides a preview selection this turn, and use it as the zoom.

| Field | How to read it |
|---|---|
| `file` | The target `.lyx`, or its child when the highlight is inside an Include. |
| `diskHash` | SHA-256 of `file`'s saved bytes. Saved-file identity. |
| `stale` | `true` → inspect only until `file` is saved. A child pointer does not stale with the master. |
| `mode` | `original` (before changes) / `tracked` (edits with markup) / `clean` (changes accepted) shown in preview. |
| `selector` | Owner for `lq read <file> "<selector>"`. Nested when the highlight is inside an inset. |
| `line` | Optional one-based owner line in the saved `file` revision identified by `diskHash`. |
| `selectedText` | Non-empty ⇒ treat as `--text-only` spelling. Empty ⇒ object selection (chips, caret, cite/href/ref). |
| `changeId` | `change-N` (matching `anchorId` in `lq preview` output) if the owner is a tracked region, else `null`. `N` is that region's one-based document-order ordinal in this preview. |
| `multi` | Drag crossed owners. `selector` is the **anchor** (start owner); `selectedText` is clipped to that owner only. |
| `via` | Present when `file` is an included child shown in another document's preview. Use for Context only. |
| `via.line` | Optional one-based line of the Include in the saved `via.file`. |
| `capturedAt` | When the record was last written. |

Done when `file` and `selector` are the zoom, `stale` is handled, and `selectedText` is applied as above.
