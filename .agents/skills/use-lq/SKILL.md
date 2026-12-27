---
name: use-lq
description: "Read, search, edit and review LyX (.lyx) documents with lq. Follow a LyX Preview selection (lqsel.json), create, import or export with LyX, or refresh an open document through LyXServer."
allowed-tools: Bash(lq *)
---

Use `lq` for saved LyX documents and [headless LyX](references/LyX_Headless.md) for creation, import and export. Check `lq help <command>` for exact syntax or `lq help` for the page list. Load only the references relevant to the task.

# Operating loop

For independent edits with known targets, aim for two tool calls. **Inspect the group first.** Review the results, then **apply and verify** in the next call. Pause when a result determines the next action, especially with [`save-reload`](#grouping-edits).

## Inspect

Group independent reads in one shell call or run them in parallel. For a read-only request, skip editing setup.

- **Find the target.** Use `lq find file.lyx 'phrase'` for accepted prose, `lq outline file.lyx` for headings and `lq outline file.lyx table` for grids. A hit's `at` reopens it in the same saved revision. Pair child selectors with their reported `file`. For `lqsel.json`, check the [Preview selection](references/Preview_pointer.md) first.
- **Check each edit.** Use `lq read file.lyx '<selector>' --count --text-only` for a narrow target. For large selections start with `--count`. Check node types, counts and the exact wording. Get separate counts when each selector must match once. A comma-separated union can hide missing or overlapping targets. A read that establishes scope and all intended occurrences is enough.
- **Check state once per project.** Run from the intended working directory. The nearest local `.lq` controls settings and undo, with global `~/.lq` used when no local state exists. Check `trackChanges`, `authorName` and `refresh`. `lq init` reads existing local config or creates it if missing. `--global` targets global config for that invocation. Create or change configuration only with authorization (`lq help state-scope`).
- **For tracked edits**, include `lq read file.lyx 'header property[author]'` in the first call. Use the requested reviewer or a distinct task author. If changing it, confirm the `authorName` returned by `lq init --author-name '<name>'`. See [tracked changes](references/Tracked_changes.md) for overlapping reviews, ambiguous authors or undo.

## Grouping edits

Use one mutation when the same change applies to every intended match. `insert` repeats its payload for each match. For several cells in a grid, use one [sparse table patch](references/Domain_recipes.md#tables).

Run writes to the same file **sequentially**. Chain different edits only when each leaves the next target intact and earlier edits can stand if a later step fails.

**With `save-reload`**, group reads freely. Prefer one mutation plus its disk read-back per call. Each mutation asks LyX to save its open copy first. Chain writes only if you can check each refresh and verify LyX has the previous edit before the next save. Plain `&&` cannot do that. On a save or reload warning, pending dialog or uncertain editor state, [check LyX and the saved file](references/LyXServer.md#before-the-next-write) before another write.

For example, to fix two known typos in a project with existing local config, send the following checks together in Bash or PowerShell 7.

```bash
lq init
lq read file.lyx 'header property[author]'
lq read file.lyx 'layout[Standard]:contains(Baseline)' --count --text-only
lq read file.lyx 'layout[Standard]:contains(Follow-up)' --count --text-only
```

Check each result. Here `refresh` is `none`, the author is correct, and each typo occurs once in its intended paragraph. Send the following as the second call. Include the file diff in that call when available.

```bash
lq set file.lyx 'layout[Standard]:contains(Baseline)' '12 weeks' --find '12 weks' &&
lq set file.lyx 'layout[Standard]:contains(Follow-up)' '30 days' --find '30 dyas' &&
lq read file.lyx 'layout[Standard]:contains(Baseline), layout[Standard]:contains(Follow-up)' --text-only
```

`&&` stops on a nonzero exit. Empty reads and warnings can still exit successfully. Each edit saves separately. After a structural change, locate affected targets again before reusing positional selectors.

## Verify and recover

- Check every result and warning. Read back the affected passages using anchors that survived the edit. Tracked text shows insertions and deletions together. Use `find` for the accepted reading if needed. Check the diff for unintended changes. For structural or high-risk changes, [export with LyX](references/LyX_Headless.md#export) and inspect the result.
- On failure, inspect what was saved before retrying. If another save changed the file, locate the targets again. `lq undo file.lyx` reverts only the last saved edit and requires its snapshot. For several tracked edits, inspect `lq outline file.lyx change` before [author-scoped replay](references/Tracked_changes.md#undo). Preserve unrelated work.
- When `sourceLines` is enabled, pair each one-based `line` with its `file` or the input file. Refresh links after edits. Use selectors to address edits.

# Query recipes

Section headings and following paragraphs are siblings. Anchor a range on a unique heading and stop it with `:until(layout[Section])`. Check repeated titles before using `:first`. A bare `layout` also reaches nested layouts.

| Goal | Command |
| --- | --- |
| Read a section including nested layouts | `lq read file.lyx "layout[Section]:contains(Theory):first ~ layout:until(layout[Section])" --text-only` |
| Keep Standard paragraphs and show footnotes as markers | `lq read file.lyx "layout[Section]:contains(Theory):first ~ layout[Standard]:until(layout[Section])" --text-only` |
| Skip entire Standard paragraphs containing footnotes | `lq read file.lyx "layout[Section]:contains(Theory):first ~ layout[Standard]:not(inset[Foot]):until(layout[Section])" --text-only` |
| Read footnote prose directly | `lq read file.lyx "inset[Foot] layout[Plain Layout]" --text-only` |
| Find paragraphs containing both terms | `lq read file.lyx "layout[Standard]:contains(climate):contains(policy)" --text-only` |

From a Standard paragraph, `find --scope` can return hits in footnotes. `read --text-only` shows `inset[Foot]` instead of the note's text, and `set --find` skips that footnote. Bare table cells can still be edited through the paragraph. [Check reach](references/Reach.md) for nested content, hidden text and style filters.

# Workflows by task

## Proofreading and surgical typo fixes

`read --count` counts selected nodes by label. `find --count` counts matching paragraphs. **One paragraph can contain several occurrences.** `set --find` replaces every case-sensitive literal occurrence it can reach, including matches inside longer words.

1. Inspect the accepted text. To locate individual hits, use `lq find file.lyx 'phrase' --scope '<layout selector>'` and inspect each paragraph's `matches` and `at`. Search options such as `--word` and `--regex` do not carry over to edits.
2. For one replacement, include enough unchanged context to make the match unique. In “the quick brown fox gave a quick reply”, use `"the lazy brown" --find "the quick brown"`. Tracking marks only `quick` → `lazy`. Later `:contains(...)` selectors can use the updated accepted text.
3. Compare the occurrence total in the `--find` warning with your intent. `modified_nodes` counts targets with hits. If the total differs, inspect the saved text and the available undo point.

## Drafting and revision

Check `lq schema file.lyx` for an unfamiliar class or insertion context. Build paragraphs with `insert --layout`. Insert inline content with `split-after` on a containing block. Use plain `set` for a whole paragraph rewrite and `set --find` for a phrase. Inspect [inset placement and review marks](references/Tracked_changes.md) after rewrites.

- [Manuscript audits and editing recipes](references/Domain_recipes.md) cover cross-references, citations, lists and tables.
- [Inset and preamble edits](references/Inset_data.md) cover formulas, raw LaTeX (ERT) and header commands. For raw LyX syntax, consult the [inset examples](references/LyX_inset.md) or [preamble format](references/LyX_preamble.md).
- [LyXServer](references/LyXServer.md) covers refresh modes and warnings. Use the [GUI guide](references/LyX_GUI.md) when opening or closing LyX.
