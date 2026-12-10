# Domain recipes

## Manuscript reference audit

1. Run `lq outline file.lyx label`. Compare each sentence excerpt with its target number and caption. A reference to the wrong table can still resolve. Use `--filter` with a key or `--scope` with a paragraph selector to narrow the report.
2. Run `lq outline file.lyx brokenrefs` for missing or unverified references and citations. Check `coverage.unscanned` for skipped sources and `source` for literal ERT evidence. Use `lq read file.lyx AT` with the occurrence's `at` to inspect it.
3. For a target in an included document, use the target's `file` (relative to the directory of the audited file) and `at` together. Check the scope of use counts before removing a label. `use_count` and `unused` describe the named file.

## Cross-references

Find the exact label first — `name` is inset data:

```bash
lq read file.lyx "inset[CommandInset label]"
lq read file.lyx "inset[CommandInset label]:contains(sec:)"
```

Then insert a standard reference:

```bash
lq insert file.lyx "layout[Standard]:last" append --ref "sec:methods"
lq insert file.lyx "layout[Standard]:last" append --ref "fig:results" --ref-cmd pageref
```

Non-default parameters (`plural`, `caps`, `tuple`, …) need a `--raw-file` payload; read the LyX syntax reference before constructing it.

## Citations

Find keys with `lq bib` instead of dumping a bibliography file:

```bash
lq bib file.lyx --search "author topic"
```

Then insert a standard citation:

```bash
lq insert file.lyx "layout[Standard]:last" append --cite "Einstein1905"
lq insert file.lyx "layout[Standard]:last" append --cite "Einstein1905" --cite-cmd citep
```

Before/after text, multiple keys, or literal mode need a `--raw-file` payload.

## Lists

List items are repeated layout blocks, not literal LaTeX `\item` commands:

```lyx
\begin_layout Itemize
First bullet point.
\end_layout
\begin_layout Itemize
Second bullet point.
\end_layout
```

Use `Enumerate` for numbered items and `Description` for description items; wrap nested lists in `\begin_deeper` / `\end_deeper` in a raw payload.

## Inserting new content

- `split-after` splits a block's prose: a direct `text` selector is not a valid target; apply `:change(...)` or `:property(...)` to the containing block instead.
- `--text` requires `--layout`, except with `split-after` where bare `--text` inserts inline text.
- Insert math with `lq insert file.lyx SELECTOR split-after "define " --formula '$T_{nz}$'`. Use `\[...\]` for display math.
- For prose that should carry a citation, insert the text and the citation inset in one pass with a `--raw-file` payload.
- For complex payloads, prefer two passes: create the skeleton first, then populate it. A complex footnote (citations, cross-refs, math) starts with `--footnote` and is then populated with `split-after` and other helpers.

## Tables

Use JSON grids to add and edit table data. Set borders, alignment, merges, and booktabs in LyX.

**Find the grid.** Run `lq outline file.lyx table` and paste the grid's `grid_at` into `lq table file.lyx SELECTOR`. Use `--nth` for an Outline position or `--number` for a displayed number. A float with one eligible grid opens it directly. Use `--scope` to find grids in a private note or inactive branch.

**Create a grid.** `lq insert file.lyx "layout[Standard]:last" after --table '[["Year","GDP"],["2020",{"formula":"$1.2$"}]]'` inserts a float with an empty caption. Use `--table-file` for a larger payload, or a grid like `[["","",""],["","",""]]` for a blank starting point.

**Edit the caption and label.** For a float, select `inset[Float table]:last inset[Caption Standard] layout[Plain Layout]:first`. Use `set` on the caption and `insert … append --label tab:results` for a new label. For a longtable with Caption enabled in LyX, select `GRID_AT inset[Caption Standard] layout[Plain Layout]:first`. Select an existing label directly to edit its key.

**Edit cells.** Pass the grid's `data` array to `set --data` or `--data-file`. For one cell, use a sparse patch such as `{"2,1":["Post ",{"formula":"$T_{nz}$"}]}`. Send the file flags `-` to read stdin. Coordinates are 1-based in the physical grid. Edit the top-left cell of a merge and keep the other positions empty in a full grid.

Use a string for plain prose or a run array for prose mixed with insets. A single inset object also works as input.

| Inset | JSON | Options |
| --- | --- | --- |
| Formula | `{"formula":"$x$"}` | Use the same math delimiters as `insert --formula`. |
| Cross-reference | `{"ref":"eq:effect","cmd":"eqref"}` | `cmd` defaults to `ref`. |
| Citation | `{"citation":"Smith2020,Jones2021","cmd":"citep","before":"see","after":"p. 4"}` | `cmd` defaults to `citet`. Both notes are optional. |
| Label | `{"label":"tab:results"}` | Use the label key. |
| Graphics | `{"graphics":"fig.png"}` | Editing an existing image keeps its size and crop. |
| Script | `{"superscript":"***"}` or `{"subscript":"i"}` | Supply plain text. |

Keep a pass-through object's `at` and read again before reusing selectors after a structural change. To distinguish equal inset values, keep the intended `at` from the read result. For a footnote or other inset with `status`, use its `at` from `insets_with_status` to edit the body directly.

**Change the dimensions.** Use `add-row` or `add-column` with one JSON array of cells. Omit the array to add a blank line. Use `--index N` for a specific position or when deleting. Inspect `row_changes`, `column_changes`, and `cell_changes` after a tracked edit. Revert a tracked row or column by replaying the grid's `grid_at`. To revert just the prose and inline insets, replay the cell layout.
