# Domain recipes

## Manuscript reference audit

Collect the independent reads you need in one tool call.

- `lq outline file.lyx label` lists label insets and equation labels inside formulas.
- `lq outline file.lyx brokenrefs` reports missing or unverified references and citations. Distinguish an unavailable bibliography from an absent key.
- `lq find file.lyx --regex 'columns?\s*\([0-9]+\)|Section [0-9]'` finds hardcoded prose references. Adapt the pattern to the manuscript.
- `lq outline file.lyx table` and `lq outline file.lyx figure` locate grids and graphics.

Compare each sentence excerpt with its target number and caption. A reference to the wrong table can still resolve. Group the relevant `lq table file.lyx "<grid_at>"` reads in the next call, one per grid. Use `graphics_at` for graphics. For included documents, resolve the reported `file` relative to the audited document and use its own `at` selector.

## Inserting new content

- Put a new paragraph beside another layout with `before` or `after`. Use `prepend` or `append` for an inset inside a layout. Check the intended anchor and the number of matches.
- For inline insertion, use `split-after` on the containing block with a literal phrase appearing exactly once per target. Put `:change(...)` or `:property(...)` on that block. See [formulas and ERT](Inset_data.md).
- For a simple footnote use `--footnote "Text"`. For a complex note insert it first, inspect its inner layout and then add the inline content there.
- For a complete paragraph with mixed prose and insets, use `--raw-file` with a valid layout block. Check [stored syntax](LyX_inset.md) and export the result.

## Cross-references

Find the exact key with `lq outline file.lyx label`. To append a reference, use `lq insert file.lyx "<paragraph>" append --ref "sec:methods"`. Add `--ref-cmd pageref` for a page reference. Preserve special parameters from the original inset when replacing it.

With tracking off, `set --find` on a `CommandInset ref` can edit `reference` in place. With tracking on, insert the new reference beside the old one and read back the paragraph.

```bash
lq insert file.lyx "<old ref at>" after --ref "tab:reg_market" &&
lq read file.lyx "<paragraph selector>" --text-only
```

Confirm the new key and locate the old reference again before `lq delete file.lyx "<old ref at>"`. With `save-reload`, check [the open document](LyXServer.md#before-the-next-write) before deletion.

To convert “as discussed in Section 6, firms retain”, select a paragraph that will still match after insertion. Check both phrases are unique. With tracking on, the pair below inserts the reference and marks only `6` deleted. Run the steps separately with `save-reload`. The chain assumes `refresh` is `none` and the first edit can stay if the second fails.

```bash
lq insert file.lyx "<sel>" split-after "as discussed in Section " --ref sec:robust &&
lq set file.lyx "<sel>" ", firms retain" --find "6, firms retain"
```

## Citations

Find the key with `lq bib file.lyx --search "author topic"` and check an existing citation for the document's convention. `lq insert file.lyx "<paragraph>" append --cite "Einstein1905"` defaults to `citet`. Add `--cite-cmd citep` for a parenthetical citation where supported. For before/after text or other saved parameters, use a [raw citation inset](LyX_inset.md#command-insets).

## Lists

Each item is a layout. Use `Itemize`, `Enumerate` or `Description` if available in `lq schema`. For a list in one insertion, put the following in a file and use `lq insert file.lyx "<paragraph>" after --raw-file items.lyx`. Enclose nested items in `\begin_deeper` and `\end_deeper`.

```lyx
\begin_layout Itemize
First bullet point.
\end_layout

\begin_layout Itemize
Second bullet point.
\end_layout
```

## Tables

Choose one grid using `grid_at`, `--nth` (Outline order) or `--number` (displayed number). If the Outline entry has `float_at`, look in its `children` for the right `grid_at`. A float can contain several grids. Inspect the grid before writing.

**Create.** `lq insert file.lyx "<paragraph>" after --table '[["Year","GDP"],["2020",{"formula":"$1.2$"}]]'` inserts a float with an empty caption. For larger grids use `--table-file`. Check the new float's selector before addressing its `inset[Caption Standard] layout[Plain Layout]`. Use `set` for caption text and `insert ... append --label tab:results` for a label.

**Edit several cells together.** Sparse coordinates are one-based `row,column` pairs. Use a string for plain prose and an array for a cell containing at least one inset. Each entry replaces that cell's content. Preserve any inline objects that should remain.

```bash
lq table file.lyx "<grid_at>" set --data '{"2,1":"2021","2,2":[{"formula":"$1.3$"}]}'
```

Use `--data-file` for complex JSON or `--data-file -` for stdin. Read the grid back. For collapsible insets, use the `at` selectors in `insets_with_status`. After a row or column change, read the grid again before reusing coordinates or selectors. See `lq help table` for merged cells and valid data shapes.
