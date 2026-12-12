# Domain recipes

## Manuscript reference audit

1. Run `lq outline file.lyx label` (indexes both `CommandInset label` and equation `\label{...}` inside `Formula`). Compare each sentence excerpt with its target number and caption — a reference to the wrong table can still resolve.
2. Run `lq outline file.lyx brokenrefs` for missing or unverified references and citations. For targets in included child documents, pair the reported `file` (relative to the audited document) with its `at` (`lq help outline`).
3. Hunt hardcoded prose references with `lq find file.lyx --regex 'columns?\s*\([0-9]+\)|Section [0-9]'` (adapt to the manuscript's conventions).
4. Cross-check prose numbers against tables and figures via `lq outline file.lyx table` → `lq table` JSON (preserves inline `Formula` headers and labels) and `lq outline file.lyx figure` → `graphics_at`.

## Inserting new content

- Target the containing block (not a `text` node) for `split-after`; put `:change(...)` or `:property(...)` on that block.
- For prose that should carry a citation, insert both in one pass with `--raw-file`.
- For complex payloads, use two passes: create the skeleton first (e.g. `--footnote`), then populate it with `split-after` and other helpers. For math insertion examples, see [Inset data](Inset_data.md).

## Cross-references

Find the exact label first (`name` is inset data):

```bash
lq read file.lyx "inset[CommandInset label]:contains(sec:)"
```

Insert a standard reference:

```bash
lq insert file.lyx "layout[Standard]:last" append --ref "sec:methods"
lq insert file.lyx "layout[Standard]:last" append --ref "fig:results" --ref-cmd pageref
```

Replace a wrong cross-reference under change tracking (insets are tracked atomically — insert the new ref adjacent, then delete the old one; with tracking off, `set --find` on the `CommandInset ref` edits `reference` in place):

```bash
lq insert file.lyx "<old ref at>" after --ref "tab:reg_market"
lq delete file.lyx "<old ref at>"
```

Convert a hardcoded number into a live cross-reference in two commands (minimal tracked diff — only the ref is inserted and `6` deleted):

```bash
lq insert file.lyx "<sel>" split-after "as discussed in Section " --ref sec:robust
lq set file.lyx "<sel>" ", firms retain" --find "6, firms retain"
```

Non-default parameters (`plural`, `caps`, `tuple`, …) need `--raw-file`; check [`LyX_inset.md`](LyX_inset.md) before constructing it.

## Citations

Find keys with `lq bib file.lyx --search "author topic"` instead of dumping a `.bib` file, then insert:

```bash
lq insert file.lyx "layout[Standard]:last" append --cite "Einstein1905"
lq insert file.lyx "layout[Standard]:last" append --cite "Einstein1905" --cite-cmd citep
```

Before/after text, multiple keys, or literal mode need `--raw-file`.

## Lists

List items are repeated layout blocks (`Itemize`, `Enumerate`, `Description`), not literal `\item` commands; wrap nested lists in `\begin_deeper` / `\end_deeper` in a `--raw-file` payload:

```lyx
\begin_layout Itemize
First bullet point.
\end_layout
\begin_layout Itemize
Second bullet point.
\end_layout
```

## Tables

Use JSON grids to add and edit table data; set borders, alignment, merges, and booktabs in LyX. See `lq help table` for picker flags, full JSON inset object shapes, and `add-row`/`add-column`/`delete-row`/`delete-column`.

**Create a grid.** `lq insert file.lyx "layout[Standard]:last" after --table '[["Year","GDP"],["2020",{"formula":"$1.2$"}]]'` inserts a float with an empty caption (use `--table-file` for larger payloads).

**Edit the caption and label.** For a float, target `inset[Float table]:last inset[Caption Standard] layout[Plain Layout]:first` (use `set` for text and `insert ... append --label tab:results` for a new label). For a longtable with Caption enabled in LyX, target `<grid_at> inset[Caption Standard] layout[Plain Layout]:first`.

**Edit cells.** Pass a sparse patch such as `{"2,1":["Post ",{"formula":"$T_{nz}$"}]}` or a full `data` grid via `--data` / `--data-file` (`-` for stdin). Re-read the grid before reusing any `at` selector after a structural change, and use `insets_with_status` `at` selectors to edit collapsible insets (such as footnotes) directly.
