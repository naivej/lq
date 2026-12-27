# Selection and edit scope

Separate two questions. **Which nodes does the selector match? Which text can this command change from those nodes?** Inspect a representative match with `lq read` before applying the same edit across many nodes.

## A section with footnotes and tables

For “Theory”, use `layout[Section]:contains(Theory):first ~ layout[Standard]:until(layout[Section])`. Check that the intended heading is the first match. The range ends before the next Section. What you get depends on the command.

| Command on that range | What to expect |
| --- | --- |
| `read --count` | Counts matching Standard layouts. |
| `read --text-only` | Keeps the paragraph containing a footnote and shows `inset[Foot]` in place of its prose. Adding `:not(inset[Foot])` removes the **entire enclosing paragraph**. |
| `find --scope` | Searches accepted prose in the selected paragraphs and their descendants, including footnotes and cells. Check each hit's `at` before editing. |
| `set --find` or `insert split-after` | Skips nested collapsible insets such as footnotes. Can reach captions, scripts and bare table cells. A match can cross a style or change boundary within a paragraph, but cannot span an inset. |
| `undo` with the range | Reverts the configured author's direct changes in those paragraphs. Check inner layouts separately for [remaining marks](Tracked_changes.md#undo). |

Bare `layout` also selects nested paragraphs. For one footnote, start from its particular `inset[Foot]` and select the inner `layout[Plain Layout]` for a paragraph rewrite. For changes to several cells, use [one table patch](Domain_recipes.md#tables).

## Narrowing a selector

- `layout[Standard]:contains(climate):contains(policy)` requires both terms. They can occur in descendants. `:contains` can also match the original reading of tracked text. Confirm the exact passage before writing.
- `:first` and `:nth-match(n)` select by position. Use them only after checking the ordering. `layout[Standard]:adjacent(layout[Quote])` picks Standard paragraphs directly after a Quote.
- To change text in one style or review region, scope the block with `:property(emph)` or `:change(current)`, or target the exact text runs. For `split-after` put those predicates on the containing block.
- To edit private notes, comments or inactive branches, select the enclosing inset explicitly (`lq help non-output`). Inspect [inset data](Inset_data.md) directly for metadata.
- A property marker and the text it formats are different targets. `set` on a property value is untracked even when tracking is on. Use `lq help tracked-changes` for restrictions.
