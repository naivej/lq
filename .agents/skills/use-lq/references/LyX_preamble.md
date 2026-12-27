# LyX document preamble

Use this guide for user-specified LaTeX in the document header. For a local command in the body, inspect [ERT](LyX_inset.md#ert-and-formulas).

## Locate the setting

| Intent | Where to look |
| --- | --- |
| Load a package or define a macro | `\begin_preamble` … `\end_preamble` |
| Pass options to the document class | `\options` |
| Configure document-level PDF metadata | `\begin_metadata` … `\end_metadata` |
| Enable a LyX module | `\begin_modules` … `\end_modules` |
| Add HTML head content in LyX 2.5 | `\begin_preamble_html` … `\end_preamble_html` |

LyX 2.5 writes the text class first, then any metadata, LaTeX preamble, HTML preamble and class options. Empty optional blocks can be absent. Class, module and document settings can also generate LaTeX. Check those before adding a duplicate package or definition.

## Inspect and edit

Run `lq read paper.lyx 'header preamble'` to see the existing lines. A user preamble can look like this.

```lyx
\begin_preamble
\usepackage{booktabs}
\newcommand{\contact}{old@example.org}
\end_preamble
```

- Keep LaTeX backslashes literal. The header stores raw lines. The `\backslash` encoding used inside ERT belongs to paragraph text.
- LyX can strip a common indentation prefix inferred from the first line and trims trailing newlines when saving. Preserve existing indentation and start a new block flush left.
- For a unique phrase on one line, use an [untracked substring edit](Inset_data.md) when authorized. Preamble text cannot hold review marks. To add a missing block, use the LaTeX preamble in LyX document settings. A body insertion cannot create a header setting.

## Verify the output

[Export to LaTeX](LyX_Headless.md#export). Look for the intended definition before `\begin{document}` and check that it appears only where expected. A whitespace-only user preamble can disappear on export. For HTML head changes, inspect the generated HTML instead.

When importing with `tex2lyx`, recognized options and packages can become document settings. The remaining raw preamble alone does not describe everything LyX will emit.
