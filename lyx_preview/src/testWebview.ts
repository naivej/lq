import { packed } from "./bundle";
import { script, style } from "./webviewAssets";
import type { AuthorFilter, ChangeViewMode } from "./changeView";
import type { LiveChanges } from "./previewChanges";
import type { ToolbarImage } from "./previewSession";
import { renderWebviewHtml } from "./webview";

export function render(mode?: ChangeViewMode, changes: LiveChanges = [], body = "x", authors: AuthorFilter = null, page?: number, icons?: ToolbarImage[]): string {
  return renderWebviewHtml({
    title: "LyX Preview: a.lyx",
    stale: false,
    pending: false,
    mode,
    authors,
    page,
    render: {
      contract: "lyx-preview/live-1",
      projection: "live",
      html: body.startsWith("<article ") ? body : `<article class="lyx-live">${body}</article>`,
      source: {
        path: "C:/tmp/a.lyx",
        hashAlgorithm: "sha256",
        hashInput: "raw-file-bytes",
        diskHash: "a".repeat(64),
        lineEnding: "lf",
        lineCount: 2,
        fresh: true,
      },
      capabilities: {
        review: false,
        mapping: true,
        outline: true,
        editing: false,
        sourceReveal: false,
      },
      diagnostics: [],
      outline: [],
      navigate: {
        figures: [],
        tables: [],
        equations: [],
        labels: [],
        listings: [],
        algorithms: [],
      },
      changes,
      icons,
      tokens: [],
    },
    imgCsp: "'none'",
    scriptCsp: "'nonce-test123'",
    scriptNonce: "test123",
  });
}

// Behavior tests run the same JS and CSS as VSCE. Keep render() for the
// readable-source checks on the development build.
export function renderPacked(...args: Parameters<typeof render>): string {
  return render(...args)
    .replace(style, () => packed.style)
    .replace(script, () => packed.script);
}
