# Create, import and export LyX documents

## Locate the tools

Look for `lyx` and `tex2lyx` on PATH first. On Windows check the installed LyX folder under `%LOCALAPPDATA%\Programs` and `%ProgramFiles%` for `bin\LyX.exe` and `bin\tex2lyx.exe`. If an earlier `lq init` result includes `layoutRoots.system`, its parent is a useful place to look for `templates` and `doc`. A config read can omit the roots. Avoid creating project state just to find an executable.

Examples use command names on PATH. Quote paths with spaces. PowerShell uses `& "C:\path to\LyX.exe"` to invoke a quoted executable. Use [GUI mode](LyX_GUI.md) for LyXServer.

## Create

For a specific document class, copy a suitable installed template to a new destination. List the actual `templates` directory recursively. Names vary by installation and can contain literal percent signs. Keep any companion files the template needs. Check `lq schema paper.lyx` before adding unfamiliar layouts.

For an empty LyX 2.5 article, save this UTF-8 text as a new `paper.lyx`. For another LyX version, prefer a template from that installation. Headless `buffer-new` followed by `buffer-write` can target the wrong document.

```lyx
#LyX 2.5 created this file. For more info see https://www.lyx.org/
\lyxformat 643
\begin_document
\begin_header
\textclass article
\end_header

\begin_body

\begin_layout Standard

\end_layout

\end_body
\end_document
```

Use `lq read paper.lyx 'layout[Standard]' --count --text-only` to check the starting paragraph, then edit with lq.

## Import

For LaTeX, use `tex2lyx paper.tex paper.lyx` with a fresh output path. Preserve the original source tree. Inspect the imported outline and any ERT insets for commands the importer kept as raw LaTeX. A small TeX sample passed through `tex2lyx` can also show how LyX stores an unfamiliar structure.

For other inputs, use `lyx -batch -i <format> <input>` in a working copy. Formats such as `text`, `html`, `word2` (DOCX), `rtf` and `odt` depend on the configured converters. Check that a new `.lyx` file exists and inspect the content before editing.

## Export

Use `-E` for an explicit destination or `-e` for the default path. Pick a fresh output filename so a stale export cannot pass verification.

```bash
lyx -batch -E latex check.tex paper.lyx
```

| Wanted output | Format names |
| --- | --- |
| LaTeX source | `latex`, `pdflatex`, `xetex` |
| PDF | `pdf2` (pdfLaTeX), `pdf4` (XeTeX), `pdf5` (LuaTeX) |
| Web or text | `xhtml` (LyXHTML), `html`, `text`, `textparagraph` |
| Other formats | `lyx`, `docbook5`, `odt`, `rtf`, `word2`, `dvi`, `ps` |

Use a bounded timeout and inspect diagnostics on failure. PDF needs a configured TeX toolchain. If a converter is missing, identify the missing dependency and report what was verified. Preserve the source and any existing output.

Check the exit status and the newly generated file. Inspect the affected text, references, math or table structure in the requested export. A successful LaTeX export alone establishes neither PDF compilation nor visual fidelity. When using a temporary copy, keep paths to included documents, figures and bibliographies valid.
