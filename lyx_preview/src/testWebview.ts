import type { AuthorFilter, ChangeViewMode } from "./changeView";
import type { LiveChangeEntry } from "./previewSession";
import { renderWebviewHtml } from "./webview";

export function render(mode?: ChangeViewMode, changes: LiveChangeEntry[] = [], body = "x", authors: AuthorFilter = null, page?: number): string {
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
      html: `<article class="lyx-live">${body}</article>`,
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
      tokens: [],
    },
    imgCsp: "'none'",
    scriptCsp: "'nonce-test123'",
    scriptNonce: "test123",
  });
}
