# Reach and selection

Selector reach and mutation reach differ. Ask four questions before mutating:

1. What nodes does the selector match?
2. What text can the command search across node boundaries?
3. What descendants will the mutation actually change?
4. Which inset metadata or non-output inset boundaries stop it?

Command reach rules live in `lq help selectors`, `lq help insets`, `lq help set`, and `lq help undo`. Two practical workarounds when a boundary stops an edit:

- **Phrase split by an inset:** run separate operations on either side of the inset.
- **Command-inset parameter edit:** target the inset itself and run `set --find` with tracking off (`lq init --track-changes off`), or replace the whole inset with `delete` + `insert`.

## Selection scale

Choose the smallest scale that expresses the edit without crossing a structure boundary — too small loses context, too large changes unrelated descendants. Inspect one representative node at that scale before mutating many matches.

| Workflow | Prefer | Why |
|---|---|---|
| Understand a paragraph's mixed content | `layout[Standard]` with `read` | Shows text runs, property keys, tracked markers, and insets together |
| Fix a phrase in one paragraph | Unique layout selector + `set --find` | Keeps the edit inside one paragraph at substring granularity |
| Fix only one tracked/style region | Containing block with `:change(...)` / `:property(...)`, or `text:change(...)` | Targets the state run without treating markers as prose |
| Change one document or inline property | `property[key]` | Changes the property itself without rewriting its paragraph |
| Add or remove a whole inset | `inset[...]` | Moves or tracks the inset and its metadata as one atomic unit |
| Edit footnote prose with tracking | `inset[Foot]` or `inset[Foot] layout[Plain Layout]` + `set --find` / `split-after` | Tracks the edit inside the footnote's paragraph |
| Replace a whole paragraph including insets | `layout[...]` + `--replace-all` | Deliberately rewrites all direct children |
| Read or edit a section body (or heading + body) | Unique heading anchor + `~ <arm>:until(layout[Section])` (union the heading anchor if needed) | Layouts are flat siblings, not children of the heading |

## Non-output insets and section scope

- For prose search or edits inside non-output insets (`Note Note`, `Note Comment`, inactive `Branch`), opt in per enclosing inset (`lq help non-output`).
- For how one bounded section selector (`layout[Section]:first ~ <arm>:until(layout[Section])`) compares across `read --count`, `find --scope`, `set --find`, and replay undo, see `lq help selectors`.
