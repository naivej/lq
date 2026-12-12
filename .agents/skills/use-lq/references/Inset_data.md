# Editing inset and preamble data

Formula, ERT, and preamble payloads are opaque text nodes, not CST structure — except inline formulas (`\begin_inset Formula $...$`), whose payload sits on the opening line (`lq help insets`).

- **Inspect first.** `lq read file.lyx "inset[Formula] text"` or `lq read file.lyx "preamble"` shows the exact lines a later `--find` can match.
- **Display formulas, ERT, and preamble are line-based text.** With tracking off, `set --find` edits them surgically within one line (one line = one text node):
  - `lq set file.lyx "inset[Formula]" "p_2" --find "p_{2}"`
  - `lq set file.lyx "inset[ERT]" "NEW" --find "OLD"`
  - `lq set file.lyx "preamble" "new@mail.org" --find "a@b.c"`
- **Inline formulas are whole-inset units.** Replace them in prose with `delete` + `insert --formula` (relative to a surviving selector), or in a table with `table set`. Insert math in prose with `lq insert file.lyx "<sel>" split-after "define " --formula '$x^2+y^2=z^2$'` (use `\[...\]` or a matching environment for display math).
- **Choose the tracking-safe path.** Inset parameters and preamble lines reject tracked edits (`TRACKING_ERROR`), and default `set` on an inset rejects (`INVALID_CONTEXT`). Either disable tracking (`lq init --track-changes off`) for surgical `set --find` data edits, or keep tracking on and `delete` + `insert` the whole inset.
- **Do not fabricate structural blocks with `insert`.** A `\begin_preamble ... \end_preamble` payload lands in the body where LyX reads it literally. Edit an existing preamble with `set --find` (tracking off) or add a new preamble in LyX.
