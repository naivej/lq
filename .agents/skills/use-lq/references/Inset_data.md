# Editing inset and preamble data

Inspect the precise target with plain `lq read`. The stored lines determine what `set --find` can reach. LyX owns the LaTeX interpretation. Match the source spelling, including backslashes and braces.

| Target | Approach |
| --- | --- |
| Citation, label, link or reference | Read the `CommandInset` and identify its parameter. For a tracked replacement, [insert the new inset and verify it before deleting the old one](Domain_recipes.md#cross-references). With tracking off, use a unique `--find` on the inset. |
| Formula | Inspect `inset[Formula]`. Math on the opening line has no child text node. Replace the whole inset with `insert --formula` and `delete`, or edit the cell through `table set`. For display math with separate body lines, an untracked `set --find` can change a substring on one such line. |
| ERT (raw LaTeX) | Read `inset[ERT]` with `--text-only` for decoded LaTeX and plain `read` for the saved structure. Backslashes can be stored as separate `\backslash` markers. For an untracked edit, match a substring on one saved line. For a tracked edit, replace the inset as a unit. |
| Preamble | Inspect `lq read file.lyx 'header preamble'`. Use an authorized untracked `set --find` on an existing line. Add a missing preamble through LyX's document settings. |

For example, after confirming a unique match with tracking off, `lq set file.lyx 'header preamble' 'new@example.org' --find 'old@example.org'` edits only the matching address. Check the result and export if the change affects typesetting. Preserve the user's tracking settings unless they authorize a change.

For new math in prose, use `lq insert file.lyx "<paragraph>" split-after "define " --formula '$x^2+y^2=z^2$'`. Quote the math to protect dollar signs from the shell. For display math, use `\[...\]` or a matching environment. For whole-inset replacements choose an anchor that survives the first edit.

See [saved inset examples](LyX_inset.md) for raw syntax and [the preamble format](LyX_preamble.md) for header placement.
