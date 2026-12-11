# LyX Preview

A VS Code companion extension for [`lq`](https://github.com/naivej/lq) — a standalone CLI to parse, query, and mutate LyX documents.

LyX Preview is registered as a VS Code editor and renders a read-only preview of saved `.lyx` files, combining visual feedback, outline navigation, and AI-assisted workflows.

## Features

- **LyX-Familiar Appearance:** Renders layouts, sections, formatting, tables, images, and math with styling faithful to the LyX editor.
- **LyX Outline View:** Dedicated panel in the Explorer sidebar to navigate the Table of Contents, figures, tables, equations, tracked changes, footnotes, and labels/references across both the raw `.lyx` buffer and the preview.
- **Tracked-Change Views:** **Original** (before tracked edits), **Tracked** (edits with markup), and **Clean** (tracked edits applied). These views change the display only.
- **Agent Context Sharing:** Selecting text or constructs in the preview generates a temporary `lqsel.json` file next to the previewed `.lyx` file. To share context, attach it explicitly in a conversation with AI agents. Run `lq init --source-lines on` from the document's directory to include saved line numbers in the pointer.
- **Status Bar Inspection:** Displays the active `lq` selector, and tracked-change author/timestamp metadata in the VS Code status bar.
- **Built-in Webview Search:** Full support for standard search (`Ctrl+F` / `Cmd+F`) inside the preview panel.

### Review changes by author

Expand **LyX Outline → Changes** and choose an entry under an author's name to jump to it. Entries keep their document order within each group. The Outline lists every author's changes.

In Preview, open **Changes → Tracked** and tick the authors whose edits you want to see marked. Unchecked authors' insertions read as plain text and their deletions are hidden. **All authors** selects or clears everyone. Each split Preview remembers its own choices across saves and view changes. Authors with the same displayed name share a checkbox.

### Read included chapters and generated lists

Included LyX documents read continuously with the parent document. A label such as **Input: field-note.lyx** or **Include: chapters/results.lyx** stays visible while you scroll through that file. The line beside the text ends where the parent resumes.

Choose **Table of Contents**, **List of Figures**, **List of Tables**, **List of Listings**, or **List of Algorithms** in the document to open its LyX Outline group. Select an entry there to jump to its heading or caption. Custom float lists, the index, and nomenclature expand in place. References stay visible at the bibliography.

Block program listings, LilyPond source, and structure trees start in their saved open or collapsed state. Select the label to toggle the source. External listings and verbatim files open from their filename. A graphic with **Show in LyX** turned off shows its filename and **Not shown.**

## Getting Started

1. Install this extension.
2. Set `lyx-preview.unmanagedLqPath` to the path of an existing `lq` executable, or set `lyx-preview.lqPath` to where LyX Preview should download and update `lq` from GitHub Releases. If you set both, Preview uses the existing executable when it finds it. Both settings accept `~`.
3. Add `lqsel.json` to `.gitignore`.
4. Run `npx skills add naivej/lq` to install the `use-lq` skill for AI agent workflows.
