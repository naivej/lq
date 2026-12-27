import type { LiveRender } from "./previewSession";
import type { AuthorFilter, ChangeViewMode } from "./changeView";
import { changeAnchors, changesByAuthor } from "./previewChanges";
import { compactOwners } from "./paragraphUpdate";
import { script, style } from "./webviewAssets";

export function liveWebviewCsp(imgSrc = "'none'", scriptSrc = "'none'"): string {
  return `default-src 'none'; img-src ${imgSrc}; style-src 'unsafe-inline'; script-src ${scriptSrc}; connect-src 'none'; frame-src 'none'; object-src 'none'; base-uri 'none'; form-action 'none'`;
}

export function escapeHostText(value: string): string {
  return value
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;")
    .replaceAll("'", "&#39;");
}

export function recoveryWarning(render?: LiveRender): string | undefined {
  return render?.diagnostics?.find(
    (d) => d.code === "PREVIEW_RECOVERED" || d.code === "TEXTCLASS_FALLBACK",
  )?.message;
}

export function renderWebviewHtml(options: {
  title: string;
  stale: boolean;
  pending: boolean;
  /** DL133 view mode (Original/Tracked/Clean); default Tracked. */
  mode?: ChangeViewMode;
  authors?: AuthorFilter;
  error?: string;
  render?: LiveRender;
  imgCsp?: string;
  /** CSP script-src token(s); default none. Pass nonce-'…' for Explorer-outline scroll helper. */
  scriptCsp?: string;
  scriptNonce?: string;
  /** Tag each message with the page that created it. */
  page?: number;
}): string {
  const recovery = recoveryWarning(options.render);
  const status = options.error
    ? `<div id="lyx-banner" class="banner error">${escapeHostText(options.error)}</div>`
    : options.pending
      ? `<div id="lyx-banner" class="banner pending">Rendering…</div>`
      : options.stale
        ? `<div id="lyx-banner" class="banner stale">Unsaved edits — save to refresh the preview.</div>`
        : recovery
          ? `<div id="lyx-banner" class="banner warning">${escapeHostText(recovery)}</div>`
          : "";
  const diagnostics = (options.render?.diagnostics ?? [])
    .map((d) => `<li><code>${escapeHostText(d.code)}</code> ${escapeHostText(d.message)}</li>`)
    .join("");
  const diagBlock = diagnostics
    ? `<aside class="diagnostics"><ul>${diagnostics}</ul></aside>`
    : "";
  const body = options.render?.html
    ?? (options.pending ? "" : "<p class=\"empty\">No preview yet.</p>");
  const icons = options.render?.icons;
  const toolbar = icons?.length
    ? `<template data-lq-icons>${icons.map(image => image.src).join("\n")}</template>`
    : "";
  const mode = options.mode ?? "tracked";
  const selected = options.authors == null ? null : new Set(options.authors);
  const changes = options.render?.changes ?? [];
  const marked = !Array.isArray(changes) && changes.markedDisclosures;
  const hasIcons = toolbar || body.includes("<template data-lq-icons>");
  const groups = changesByAuthor(changes);
  const authorRows = Array.from(groups, ([name, entries]) => {
    const anchors = escapeHostText(JSON.stringify(changeAnchors(changes, entries)));
    const checked = selected === null || selected.has(name);
    return `<label><input type="checkbox" name="author" value="${escapeHostText(name)}" data-anchors="${anchors}"${checked ? " checked" : ""}> ${escapeHostText(name)} (${entries.length})</label>`;
  }).join("");
  const viewButton = (value: ChangeViewMode) => `<button type="button" data-mode="${value}" aria-pressed="${mode === value}">${value[0].toUpperCase() + value.slice(1)}</button>`;
  const scriptSrc = options.scriptCsp ?? "'none'";
  const nonce = options.scriptNonce;
  // Host posts { type: "scrollToId", id } from Explorer "LyX Outline".
  // Figures/tables live inside collapsed <details>; open ancestors before scrolling.
  const scrollScript = nonce
    ? `<script nonce="${escapeHostText(nonce)}">
${script}
</script>`
    : "";
  return `<!doctype html>
<html>
<head>
<meta charset="UTF-8">
<meta http-equiv="Content-Security-Policy" content="${liveWebviewCsp(options.imgCsp ?? "'none'", scriptSrc)}">
<title>${escapeHostText(options.title)}</title>
<style>${style}</style>
</head>
<body data-mode="${escapeHostText(mode)}"${options.page === undefined ? "" : ` data-page="${options.page}"`}>
<div id="lyx-controls"${compactOwners(body) ? " data-compact" : ""}${hasIcons ? " data-icons" : ""}${marked ? " data-marked-disclosures" : ""}>
  <span id="lyx-change-notice" role="status"></span>
  <label id="lyx-change-label" for="lyx-change-view">Changes:</label>
  <button type="button" id="lyx-change-view" aria-labelledby="lyx-change-label lyx-change-view" aria-controls="lyx-change-menu" aria-expanded="false" aria-describedby="lyx-change-view-help">${mode[0].toUpperCase() + mode.slice(1)}</button>
  <div id="lyx-change-menu" role="group" aria-label="Tracked-change view" hidden>
    ${viewButton("original")}
    ${viewButton("tracked")}
    ${authorRows ? `<fieldset id="lyx-authors"${mode === "tracked" ? "" : " hidden"}><legend>Show changes by</legend>
      <label><input type="checkbox" id="lyx-all-authors"> All authors</label>${authorRows}</fieldset>` : ""}
    ${viewButton("clean")}
  </div>
  <span id="lyx-change-view-help" hidden>Original shows the document before tracked edits. Tracked shows edits with markup. Clean shows the document with tracked edits applied. This changes the display only.</span>
</div>
${status}
${diagBlock}
${body}${toolbar}
${scrollScript}
</body>
</html>`;
}
