# LyX Preview

A VS Code companion extension for [`lq`](https://github.com/naivej/lq) — a standalone CLI to parse, query, and mutate LyX documents.

LyX Preview is registered as a VS Code editor and renders a read-only preview of saved `.lyx` files, combining visual feedback, outline navigation, and AI-assisted workflows.

## Features

- **LyX-Familiar Appearance:** Renders layouts, sections, formatting, tables, images, and math with styling largely faithful to the LyX editor.
- **LyX Outline View:** Dedicated panel in the Explorer sidebar to navigate the Table of Contents, tracked changes (grouped by author), figures, tables, equations, listings, algorithms, and labels/references across both the raw `.lyx` buffer and the preview.
- **Tracked-Change Views:** **Original** (before tracked edits), **Tracked** (edits with markup, filtered by authors), and **Clean** (tracked edits applied). These views change the display only.
- **Agent Context Sharing:** Selecting text or constructs in the preview generates a temporary `lqsel.json` file next to the previewed `.lyx` file (including saved one-based `line` and `via.line` when `lq init --source-lines on` is enabled). To share context, attach it explicitly in a conversation with AI agents.
- **Status Bar Inspection:** Displays the active `lq` selector, and tracked-change author/timestamp metadata in the VS Code status bar.
- **Built-in Webview Search:** Full support for standard search (`Ctrl+F` / `Cmd+F`) inside the preview panel.

## Getting Started

1. Install this extension.
2. Set `lyx-preview.unmanagedLqPath` to the path of an existing `lq` executable, or set `lyx-preview.lqPath` to where LyX Preview should download and update `lq` from GitHub Releases. If you set both, Preview uses the existing executable when it finds it. Both settings accept `~`.
3. Add `lqsel.json` to `.gitignore`.
4. Run `npx skills add naivej/lq` to install the `use-lq` skill for AI agent workflows.

LyX Preview downloads a compressed copy of `lq` when the release provides one. It checks the download and the unpacked executable against the release checksums before replacing your installed copy.

## Saving and sharing selections

Preview shows the last saved revision. Saving updates all splits of that file. Each pane keeps its own change view and author filters. If a refresh fails, the last good preview stays available with a warning.

After a save, Preview can reuse one background `lq` process for quick follow-up saves. It exits after 1.5 seconds of inactivity or when you close the last preview of that file. Opening a file just to read it leaves no waiting process.

Check `stale` before sharing `lqsel.json`. A selection can move with its paragraph. If Preview cannot confirm the new location, save the document and select the passage again.
