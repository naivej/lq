# Changelog

## 0.10.1

Fixes in LyX Preview 0.1.12 with `lq` 0.10.1
- LyX Outline hides generated navigation IDs beside headings, captions and other entries. Named labels remain visible and clicking a row still jumps to the same place.
- Footnotes, margin notes, private notes, comments and greyed-out text use their LyX sizes even in a title or enlarged paragraph. Preview respects size changes within notes and distinguishes all ten LyX text sizes.
- In dark themes, expanded notes and footnotes use the editor background to keep light text readable.

## 0.10.0

Performance
- CLI commands run faster and use less memory on large documents. Across 135 Windows x64 benchmarks, the median speedup over 0.9.9 was 4.98×.
- LyX Preview 0.1.11 shares one render across split panes and updates small edits in place. Each pane keeps its own change view and author filters.
- Both packages are smaller. Preview downloads a compressed CLI when available and checks both the download and the unpacked file. Standalone executables remain available on GitHub Releases.

Change
- Before writing, `lq` locks the document and stops if another save changed it on disk. Failed edits and edits that leave the file unchanged keep the previous undo snapshot.
- **Use the version that made the edit or a newer one for undo.** Version 0.10.0 reads older snapshots and can save space by storing only changed ranges. Older versions cannot restore these compact snapshots.
- Preview follows a selection across saves when it can identify the same passage. If `lqsel.json` is marked stale, select the passage again before sharing it.
- Updated the `use-lq` skill with guidance for grouping independent reads and sequential edits with fewer agent round trips.

Fix
- Invalid selectors fail before an edit. Overlapping selections no longer apply a replacement twice.
- Undoing adjacent tracked deletions keeps the following text visible. Table edits preserve merged cells, alignment, and the order of inline content.
- Preview excludes private notes, deleted text, and inactive branches from heading titles and name references.

## 0.9.9

Better skill, runtime message, and built-in help.

## 0.9.8

Feature
- Navigate tracked edits by author in LyX Outline. In Preview, open **Changes → Tracked** to choose which authors' insertions and deletions appear marked.
- `lq outline FILE change` shows the reviewer’s name alongside the saved author ID, including on row and column changes. Missing or conflicting names appear as `null`.
- The Changes list identifies tracked paragraph breaks with **¶**. Tracked view shows the mark between paragraphs. The CLI and Preview report `paragraph_break: true` separately from the text snippet.

Change
- Tracked edits reuse the saved author ID when your name has a single match. For a new name, lq calculates the same ID across documents and stops if that ID is already in use.
- Preview text wraps to the available pane width. Tracked edits, toolbar controls, and diagnostic banners use theme-aware colors.
- Preview centers figure and table captions across the available text column when the caption occupies its own paragraph below or above the content.
- Open the table of contents and standard float lists in LyX Outline from Preview. The List of Listings leads to code captions. The index, nomenclature, and custom float lists expand in place.
- Included chapters show a scrolling filename label. Program listings and foldable module source honor their saved state, and graphics with **Show in LyX** disabled show their filename.

Performance
- Selectors spanning many sections scan overlapping sibling ranges once when repeated matches cannot affect the result. On the LyX User Guide, selecting Standard paragraphs following any layout fell from 8.50 seconds to 119 milliseconds.
- A sibling selector such as `layout[Section] ~ layout[Standard]:last` now reuses the last match from overlapping ranges.
- Bulk tracked edits locate their undo targets in one pass through the document and validate selected paragraphs without searching for each one again.

Fix
- Tracked edits and selective undo stop if several saved author IDs share your name. The message lists the matching IDs and explains how to proceed.
- Preview uses LyX’s page-reference labels and flags missing or unverified targets. Hover over a page reference to see the target key.
- Tracked `set --find` now saves the insertion first when replacing unchanged text directly, matching the order used for the same edit through a paragraph or table cell.
- Author-scoped undo joins paragraphs when rejecting an inserted paragraph break, preserves other authors’ edits, and leaves changes with ambiguous saved author records untouched.
- In save-reload mode, a failed buffer switch stops the disk edit before LyX can reload it.
- When LyX has unsaved edits, it can ask before reloading. An unconfirmed reload request now reports that the file was written and explains how to respond to the dialog.
- Bibliography paths with spaces work in Preview, and a missing local database with a dotted name is reported by `bib`.
- Schema and Outline follow the order of LyX layout declarations, including same-line counter settings, redefined styles, and underscores in layout names.
- Structural sibling reads return nested matches in saved-file order. Preview protects the unmanaged executable when the managed path is an alias of the same file.
- Raw insertion rejects prose outside a block before saving the document.
- Preview image URLs open the saved file when its name contains a literal percent sign or other URL delimiters.
- Converted figures remain visible after shared-cache eviction. Standalone Preview embeds them in ordinary output and uses per-document files for large output when caching is enabled. The extension keeps one file per converted figure for the life of its render, including with the cache disabled. Invalid cached PNGs are regenerated.
- Section ranges stop at their requested boundary even when earlier parts of the selector reach the same anchor twice. Malformed `:nth-match()` expressions are rejected before an edit.
- Author-scoped undo handles a final tracked run ending at the paragraph boundary. Editing prose preserves an existing tracked paragraph break and its author.
- Tracked `set --find` on a selected text node only replaces matches within the selected text. An occurrence in another run of the same paragraph stays untouched.
- Tracked edits reject configured author names that LyX cannot store, and reserve existing author IDs when reading older malformed author lines.
- Bibliography search matches accented letters case-insensitively and searches only populated metadata.
- A document bibliography such as `refs/review.v2` now opens its existing `refs/review.v2.bib` companion consistently in `bib`, Outline and Preview.
- Outline resolves numbered-list references when an installed LyX layout quotes the counter name.
- Windows refresh reads complete LyXServer replies even when the server keeps its response pipe open.
- Insert rejects text or citation/reference options that the chosen payload would have discarded.
- Repeating a tracked deletion preserves the previous undo snapshot. The result counts new deletions and warns about targets already marked deleted.
- Structural unions in `read` return nodes in saved-file order whichever selector arm comes first. Outline help explains how to reopen a reported file from another directory.
- Preview regenerates raster cache entries with missing or incomplete PNG data.
- Insert checks that label, cross-reference and citation keys are nonempty and fit on one line before saving.
- When an edit succeeds and its undo snapshot cannot be saved, the warning identifies the undo directory. Bare undo identifies a blocked snapshot path.
- Parse errors report one-based file lines. Preview handles a saved empty display formula, graphics filenames containing escaped punctuation, and undoing unsaved changes back to the saved document. Both companion executable path settings accept `~`.
- The Windows LyX patch shortcuts preserve the original executable and report installation failures without terminating LyX.

## 0.9.7

Feature
- Enable `lq init --source-lines on` to report one-based saved LyX locations in CLI results and Preview selections. Edit and undo results use the revision just written.

## 0.9.6

Feature
- Discover figures, equations, changes, citations, notes, and class-defined Outline lists with `lq outline FILE --lists`.
- Audit labels and references with target numbers, captions, and sentence excerpts. Look up targets in included LyX documents and inspect missing or unverified references and citations with `lq outline FILE brokenrefs`.

Fix
- Read BibTeX entries that fit on one line.

## 0.9.5

Feature
- Read and edit a single grid with `lq table`. Pick it by selector, Outline position, or displayed number.
- Round-trip cell prose and inline insets as JSON, including formulas, references, citations, graphics, and scripts. Use sparse patches for individual cells or send a JSON payload from a file or stdin.
- Insert math in prose with `lq insert --formula`.

Change
- Find tables with `lq outline FILE table`. `lq table` uses `--nth` for Outline positions. Table edits and insertion use JSON data.

Fix
- Preserve inset placement and paragraph breaks in tracked cell edits so Reject All restores the original placement.

## 0.9.4

Feature
- Use `lq outline FILE` for the numbered table of contents and `lq outline FILE table` to find floats, longtables, and editable grids. Narrow results by displayed number, saved-file position, text, or scope.

Change
- `lq outline FILE` replaces `lq dump FILE --toc`.

Fix
- Preview uses the same class-based heading and table numbers as Outline, including the document's numbering depth.

## 0.9.3

Feature
- Search accepted prose with `lq find FILE PATTERN`. Use `--regex` for regular expressions and `--scope` to search a section or inset. Results include selectors and character offsets for each hit.
- Use `--` before positional text such as `---` or `--help`.

Fix
- Skip inactive branches along with private notes and comments in prose search and substring edits. Use an explicit note or branch path to include their prose.
- Generate reusable selectors for search results, tables, and Preview using full saved-file order.

## 0.9.2

Feature
- Trim unchanged leading and trailing text from tracked `set` changes (both plain `set` and `set --find`) so only the modified characters are marked as changed, even when a longer `--find` phrase is used to disambiguate a match.
- Preserve inset positions beside unchanged text during plain `set` paragraph rewrites. When a rewrite covers both sides of an inset, move it to the end of the paragraph and report a warning.

Fix
- Match either accepted or original text with `:contains()` without concatenating inserted and deleted text across a change boundary. Search accepted text by default in `set --find` and `insert split-after`; add `:change(deleted)` to target rejected text.
- Mark existing insets as deleted during a tracked `set --replace-all` so accepting the change removes them.

## 0.9.1

Feature
- Show reference labels, citation keys, formulas, graphics filenames, and readable table cells in `read --text-only` and mutation excerpts. Separate consecutive paragraphs with a newline.

Fix
- Make `set --find` and `insert split-after` search within one paragraph or table cell at a time. Select a footnote or its paragraph directly to edit its text.

## 0.9.0

Feature
- Added `lq --version` and `lq -V` to print the CLI version.

Maintainance
- Removed the disk parse cache (`.lq/cache/*.cst`), which was slower than parsing `.lyx` files directly. `--max-cache-entries` now applies only to Preview's image cache (`cache/raster/*.png`).

Fix
- Fixed Preview state resolution so `lq preview` reads `config.json` and `cache/raster/` from the same `.lq` state root as other commands, and LyX Preview runs `lq preview` from the document's directory so project-local settings apply.

## 0.8.7

- Fixed default paragraph alignment in Preview so ordinary paragraphs use LyX's justified default.
- Honor the document's screen-justification setting and preserve explicit left, center, right, and justified paragraph choices.
- Preserve alignment for custom layouts, copied styles, and right-to-left paragraphs.

## 0.8.6

- Added LyX Preview to VS Code's editor choices for `.lyx` files, alongside Text Editor.
- Added **Open in LyX** to the raw editor and Preview, saving the selected document before opening it in LyX.
- Added a **Changes** dropdown for Original, Tracked, and Clean views.
- Improved split previews: each panel keeps its change view, and saving refreshes all panels for the document.
- Updated toolbar icons and editor-picker labels in LyX Preview 0.1.8.

## 0.8.5 - 2026-09-30

- Bug fixes and maintenance.

## 0.8.4 - 2026-09-06

- Added basic table creation with `lq insert --table` and table inspection and editing with `lq table`.
- Fill tables and add or remove rows and columns while preserving their appearance in LyX, with tracked changes and undo support.
- Improved Preview's resemblance to the LyX window.

## 0.8.3 - 2026-09-04

- Improved Preview's tables, spacing marks, wrap floats, graphics, and inset chips to match the LyX window more closely.

## 0.8.2 - 2026-09-03

- Improved built-in help.

## 0.8.1 - 2026-09-02

- Made Preview faster, especially for long documents containing many icons or converted figures.
- Read icons as vector graphics and cache converted figures so text-only refreshes avoid repeated image conversion.

## 0.8.0 - 2026-09-02

- Rewrote lq in Rust for faster execution and a smaller binary.
- Tightened command handling, reduced silently ignored input, and improved errors and help accuracy.

## 0.7.1 - 2026-08-30

- Added automatic binary verification, download, and updates through LyX Preview's `lyx-preview.lqPath` setting.
- Published binaries for Windows, macOS, and Linux on both x86_64 and ARM64.
- Improved math font glyphs, styled text in formulas, brace delimiters, and matrix rendering.
- Added appendix boundaries and numbering, with nested subfigure and subtable numbering and outline entries.
- Improved expanded inset sizing, full-width boxes, and figure notes containing inline formulas.

## 0.7.0 - 2026-08-27

- Introduced `lq preview` and the companion LyX Preview extension for VS Code.
- Fixed adjacent tracked-change boundaries between authors and improved author-specific replay undo.
- Corrected `split-after` markup and mutations involving empty content, formatting, and inset boundaries.
- Fixed Windows document switching through LyXServer and improved path handling and ImageMagick discovery across platforms.

## 0.6.0 - 2026-08-13

- Rebuilt the help catalog, updated the `use-lq` skill, and clarified diagnostics. Added `--rich=auto|always|never` for help rendering.
- Renamed `:nth-child` to `:nth-match`; the previous name is rejected.
- Fixed `:until()` boundaries, improved query speed, and corrected `:not(:contains(...))` matching. Invalid selector formulas now fail clearly.
- Preserved other authors' deleted text during `set --find` and prevented tracked-change markers from being written outside paragraph text.
- Allowed `lq bib` to read a `.bib` file directly and fixed bibliography paths containing dots.
- Restored insertion schema validation and improved reporting for `split-after` across multiple targets.

## 0.5.8 - 2026-08-06

- Changed undo selection: `lq undo <file>` restores the last mutation snapshot; adding a selector replays the current author's tracked changes, with an optional substring filter.
- Explained replay no-ops and reported how many matched nodes were actually reverted.
- Removed suggestions to change author configuration from author-mismatch warnings.
- Made tracked replacement preserve other authors' deleted text and handle existing insertions according to LyX's overwrite behavior.

## 0.5.7 - 2026-08-05

- Made `lq init` create project-local `.lq` state by default; added `--global` for profile-wide state.
- Kept configuration, cache, and undo snapshots within the selected scope and reported that scope in `init` responses.
- Fixed tracked `set --find` so immediately following insets survive accepting the edit.
- Excluded private Note and Comment prose from ordinary content matching; added `:note` and explicit inset paths for intentional access.
- Improved explanations when requested text exists only in private notes.

## 0.5.6 - 2026-08-04

- Added `:change(current|inserted|deleted)` and `:property(key[=value])` selectors.
- Supported edits spanning tracked-change boundaries and nested content, with state predicates to narrow the target.
- Made direct text mutations honor tracking and preserve reviewable deleted and inserted content.
- Required a snapshot for selector-only undo; replay undo required a substring in this release.
- Fixed Windows and Git Bash snapshot paths and improved selector, cache-setting, and mutation guidance.

## 0.5.5 - 2026-08-02

- Added snapshot undo for the last tracked or plain mutation, including deleted nodes, and author-specific replay undo with a substring.
- Matched phrases across text-node boundaries for `--find`, `split-after`, and `:contains`.
- Added tracked-change annotations to `read`, `dump`, and plain-text output.
- Improved editing within existing tracked changes and preserved formatting when rejecting replacements.
- Made `--toc --depth` follow absolute LyX heading levels and improved mutation errors and refresh confirmations.

## 0.5.4 - 2026-07-30

- Added skill guidance for creating, importing, and exporting documents through the LyX application.
- Other fixes and improvements.

## 0.5.3 - 2026-07-01

- Corrected heading hierarchies for removed styles and negative heading levels; improved fallback headings and class-specific inset catalogs.
- Retained core schema information when layout files are unavailable.
- Allowed undo independently of the tracking setting and limited replay to the current author's changes.
- Moved schema layout-directory configuration to `lq init` and improved help.

## 0.5.2 - 2026-06-30

- Added section-scoped queries with the `~` sibling combinator and `:until()`.
- Added `dump --toc` using document-class heading levels.
- Allowed `read --count` and `--text-only` together.
- Added configurable author names through `lq init --author-name`.
- Improved substring-edit feedback, warnings for pending changes, and handling of deleted text during `split-after`.

## 0.5.0 - 2026-06-26

- Added undo for tracked changes and mutation summaries in JSON responses.
- Enabled tracked mutations by default and displayed pending changes in plain-text output.
- Changed count output to a breakdown by node type.
- Improved insertion-point matching around deleted text and warned before re-editing pending changes.

## 0.4.0 - 2026-06-25

- Added selector prefixes and inset markers to plain-text output, preserving structure and preventing text from joining across omitted insets.
- Added a file-content cache to avoid parsing unchanged documents repeatedly.
- Fixed commas inside `:contains()` and required a node tag before pseudo-classes.

## 0.3.4 - 2026-06-24

- Fixed document tracking headers so LyX retains pending changes when opening edited files.
- Added `set --find` for substring replacement while preserving surrounding text and insets.
- Added `read --text-only` and `:adjacent()` for matching nodes by their preceding sibling.

## 0.3.3 - 2026-05-25

- Preserved insertion order for multiple blocks supplied through `--raw-file`.
- Added `:not()`, label and footnote insertion helpers, and the `split-after` insertion position.
- Added depth-limited document dumps.
- Made `set` preserve nested insets and properties by default; `--replace-all` retained full replacement.

## 0.3.2 - 2026-05-24

- Added citation and cross-reference insertion helpers: `--cite`, `--cite-cmd`, `--ref`, and `--ref-cmd`.

## 0.3.1 - 2026-05-23

- Rejected layout insertions that would create invalid nested paragraphs.
- Made unknown inset handling consistently warning-only.
- Added warnings for mutations matching multiple nodes and `read --count` for counting matches.
- Removed inline `--raw` insertion in favor of `--raw-file` and reduced redundant tracking markers during replacement.

## 0.3.0 - 2026-05-22

- Added automatic LyX refresh with `none`, `reload`, and `save-reload` modes.
- Added counts to read responses and bibliography filtering with `bib --search`.
- Moved tracking and layout validation settings into configuration.
- Fixed multi-block raw insertion and reduced repeated tracking markers.

## 0.2.0 - 2026-05-20

- Improved batch insertion speed and made invalid targets fail individually.
- Expanded the inset catalog and warned about unknown inset types.
- Fixed layout-directory validation and invalid insertion contexts inside nested content.
- Added `--raw-file` and tracked deletion support.

## 0.1.0 - 2026-05-19

- First release in the published GitHub history; no release notes were provided.
