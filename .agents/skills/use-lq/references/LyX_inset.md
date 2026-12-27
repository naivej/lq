# Saved LyX insets

Use this guide to inspect an unfamiliar inset or prepare a `--raw-file` payload. Prefer the [built-in insertion helpers](Domain_recipes.md#inserting-new-content) where they express the edit. See [editing inset data](Inset_data.md) for changes to existing insets.

An inset begins with `\begin_inset` and ends with `\end_inset`. A paragraph can contain several insets, and an inset can contain paragraphs with further insets. Use `lq read file.lyx "<selector>"` to see the structure. Use the installed LyX manuals or a saved example from the target LyX version for the exact syntax. Preserve unfamiliar fields, nesting, whitespace within prose and any paths to companion files.

For insertion into prose, supply the complete inset at an inline position. For a new paragraph, supply the complete layout containing the prose and insets. Keep explanation and comments out of the payload.

## Command insets

The opening line names the inset type. `LatexCommand` chooses its variant. An optional `preview true` can follow. LyX writes nonempty parameters as quoted values, one per line. Empty parameters can be absent. Keep quotation and escaping intact.

### Citation

```lyx
\begin_inset CommandInset citation
LatexCommand cite
after "p. 42"
key "Einstein1905"
literal "false"

\end_inset
```

Use a real key from `lq bib` and a command compatible with the document's citation engine. Multiple keys can share a comma-separated `key` value. `before` and `after` apply to the citation. Preserve `pretextlist` and `posttextlist` for individual notes and `literal` for the treatment of LaTeX content.

### Label and reference

The label stores its key in `name`.

```lyx
\begin_inset CommandInset label
LatexCommand label
name "sec:methods"

\end_inset
```

A reference points to that key through `reference`.

```lyx
\begin_inset CommandInset ref
LatexCommand ref
reference "sec:methods"
nolink "false"

\end_inset
```

Changing the key should preserve the reference command, for example `pageref`, `eqref` or `formatted`. Preserve existing `plural`, `caps`, `noprefix`, `nolink`, `tuple` and `options` values. Their effect on LaTeX output depends on the command and reference packages.

### Other command insets

| Type | Fields to inspect |
| --- | --- |
| `href` | `target` is the destination, `name` the optional display text. Preserve `type` for email or file links and `literal` for escaping. |
| `bibtex` | `bibfiles` lists databases, often without `.bib`. Check `options`, `btprint`, `biblatexopts` and `encoding` when present. |
| `bibitem` | A manual entry uses `key` and an optional `label`. |
| `include` | `filename` identifies the child. `LatexCommand` controls inclusion, e.g. `input` or `include`. Preserve `lstparams` for listings. |
| `counter` | `LatexCommand` can be `set`, `addto`, `reset`, `save` or `restore`. `counter` names the counter and `value` supplies an operand. `lyxonly "true"` suppresses the LaTeX counter operation. |
| `index_print`, `nomencl_print` | Print an index or nomenclature list. Entries have their own structure below. |

Resolve relative paths against the owning document. When moving a document, check includes, graphics, bibliography databases and any local style files.

## Insets containing paragraphs

A collapsible inset has a `status open` or `status collapsed` line. Other parameters can precede it. A common footnote looks like this.

```lyx
\begin_inset Foot
status open

\begin_layout Plain Layout
Additional detail.
\end_layout

\end_inset
```

To change the footnote prose, target its inner layout. The surrounding paragraph and inner layout are separate edit targets. See [selection and edit scope](Reach.md).

| Inset | How to recognize the content |
| --- | --- |
| `Note Note`, `Note Comment`, `Note Greyedout` | Private note, comment or greyed text. Check `lq help non-output` for hidden content. |
| `Branch <name>` | The name follows `Branch` on the opening line. `inverted 1` reverses the branch condition. |
| `Argument <slot>` | The enclosing style determines the meaning of slots such as `1` or `post:1`. |
| `Flex <style>` | Use a style available to this document. Check `lq schema`. |
| `Index idx` | Index entry text lives in an inner layout. Preserve `range`, `pageformat` and any nested entries. |
| `Nomenclature` | A LyX 2.5 entry can hold the symbol in a Plain Layout and the description in a nested `Argument post:1`. |
| `Phantom` | The subtype determines which dimensions the hidden content occupies. |

## ERT and formulas

**ERT** stores raw LaTeX inside layouts. A literal backslash can occupy its own `\backslash` line. For instance, this inset exports `\emph{Example}`.

```lyx
\begin_inset ERT
status collapsed

\begin_layout Plain Layout

\backslash
emph{Example}
\end_layout

\end_inset
```

Compare `lq read file.lyx 'inset[ERT]' --text-only` with plain `read` to distinguish decoded LaTeX from the saved lines.

**Formula** carries math directly, without a status line or inner layout. An inline expression can sit entirely on the opening line.

```lyx
\begin_inset Formula $x+y$
\end_inset
```

A display can span several lines.

```lyx
\begin_inset Formula \[
a=b
\]
\end_inset
```

Treat the complete math expression as LaTeX. Prefer `insert --formula`. A substring on the opening line cannot be edited through a child text selector.

## Graphics, floats and boxes

Graphics parameters use indented keyword lines. Preserve the actual path and units.

```lyx
\begin_inset Graphics
	filename plots/figure.pdf
	width 8cm
	keepAspectRatio

\end_inset
```

- `lyxscale` and `display false` affect the work area. A surrounding `Float figure` controls floating placement.
- `scale` sets the output percentage. Alternatively use `width` and/or `height`, with `keepAspectRatio` where appropriate. Preserve LyX units such as `50col%`.
- Keep any rotation, bounding box, clipping, draft, group and dark-mode settings when replacing an image.

For a `Float figure` or `Float table`, preserve `placement`, `alignment`, `wide` and `sideways` where present, followed by `status` and the content layouts. Captions are nested insets. A `FloatList` requests a list of floats.

A `Box` has its own positioning, inner-box, dimensions, spacing and color parameters before `status`. Use a saved box of the right type as the template. Some values are bare numbers and others are quoted.

## Tables

A `Tabular` inset contains a `<lyxtabular>` grid with feature, column, row and cell tags. A cell can contain a `Text` inset with layouts. A surrounding table float carries the caption separately. Use the [table recipes](Domain_recipes.md#tables) to edit cells without rebuilding the grid metadata.

For style definitions and package declarations see the [preamble format](LyX_preamble.md).
