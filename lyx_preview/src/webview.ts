import type { LiveRender } from "./previewSession";
import { changesByAuthor, type AuthorFilter, type ChangeViewMode } from "./changeView";
import { selectionLqText } from "./selectionText";
import { bindChangeMenu } from "./changeMenu";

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
  const mode = options.mode ?? "tracked";
  const selected = options.authors == null ? null : new Set(options.authors);
  const groups = changesByAuthor(options.render?.changes ?? []);
  const authorRows = Array.from(groups, ([name, entries]) => {
    // Most anchors are change-N. Preserve custom IDs from other live-1 producers.
    const anchors = escapeHostText(JSON.stringify(entries.map(({ anchorId, ordinal }) =>
      anchorId === "change-" + ordinal ? ordinal : anchorId)));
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
(function () {
  var vscode = acquireVsCodeApi();
  var page = document.body.dataset.page;
  function post(msg) {
    if (page) msg.page = page;
    vscode.postMessage(msg);
  }
  // Column-format pages carry each toolbar image once. Restore it before
  // reporting ready, including icons inside initially collapsed details.
  (function () {
    var icons = document.querySelector("template[data-lq-icons]");
    if (!icons) return;
    var images = icons.content.textContent.split("\\n");
    icons.remove();
    for (var button of document.querySelectorAll("img.info-icon[data-lq-icon]")) {
      var src = images[Number(button.dataset.lqIcon)];
      if (src && (src.startsWith("data:image/png;base64,") || src.startsWith("data:image/svg+xml;base64,"))) {
        button.src = src;
      }
    }
  })();
  var toolbar = document.getElementById("lyx-controls");
  if (toolbar && typeof ResizeObserver !== "undefined") {
    new ResizeObserver(function () {
      document.documentElement.style.setProperty("--lyx-toolbar-height", toolbar.offsetHeight + "px");
    }).observe(toolbar);
  }
  var focusedChangeId = null;
  var changeMenu = (${bindChangeMenu.toString()})(post, function () {
    if (focusedChangeId && !markedChange(document.getElementById(focusedChangeId))) postChangeFocus(null);
  });
  post({ type: "ready" });
  function setBanner(kind, text) {
    var b = document.getElementById("lyx-banner");
    if (b) {
      b.className = "banner " + kind;
      b.textContent = text;
    } else {
      b = document.createElement("div");
      b.id = "lyx-banner";
      b.className = "banner " + kind;
      b.textContent = text;
      var controls = document.getElementById("lyx-controls");
      if (controls) controls.after(b); else document.body.prepend(b);
    }
  }
  function openAncestorDetails(el) {
    var n = el;
    while (n) {
      if (n.tagName === "DETAILS") n.open = true;
      n = n.parentElement;
    }
  }
  function scrollToId(id) {
    var el = document.getElementById(id);
    if (!el) return;
    var changeAnchor = el.matches("ins.change-inserted, del.change-deleted");
    el = changeMenu.revealTarget(el);
    if (!el) return;
    openAncestorDetails(el);
    // Reveal the disclosure chrome when the target is buried in .disclose-body.
    var chip = el.closest && el.closest("details.disclose");
    var target = changeAnchor ? el : chip || el;
    requestAnimationFrame(function () {
      target.scrollIntoView({ behavior: "smooth", block: "start" });
    });
  }
  window.addEventListener("message", function (e) {
    var msg = e.data;
    if (!msg) return;
    if (
      msg.type === "setMode" &&
      (msg.mode === "original" || msg.mode === "tracked" || msg.mode === "clean")
    ) {
      changeMenu.setMode(msg.mode);
      return;
    }
    if (msg.type === "refreshText" && typeof msg.page === "string") {
      if (!page || msg.base !== page) return;
      var edits = msg.edits;
      // Validate the entire batch before changing a single owner. A reload
      // or an unexpected DOM shape can leave the host and page out of sync.
      var targets = [];
      if (Array.isArray(edits)) {
        for (var edit of edits) {
          var target = edit && document.getElementById(edit.id);
          if (!target || target.dataset.ref !== edit.id || !target.closest("article.lyx-live") ||
              target.childElementCount || target.textContent !== edit.before || typeof edit.after !== "string") break;
          targets.push(target);
        }
      }
      if (!Array.isArray(edits) || targets.length !== edits.length) {
        vscode.postMessage({ type: "repaint", page: msg.page });
        return;
      }
      for (var i = 0; i < targets.length; i++) targets[i].textContent = edits[i].after;
      document.body.dataset.page = page = msg.page;
      if (msg.stale) setBanner("stale", "Unsaved edits — save to refresh the preview.");
      else if (msg.warning) setBanner("warning", msg.warning);
      else document.getElementById("lyx-banner")?.remove();
      post({ type: "ready" });
      return;
    }
    if (msg.type === "error" && typeof msg.message === "string") {
      setBanner("error", msg.message);
      return;
    }
    if (msg.type === "stale") {
      setBanner("stale", "Unsaved edits — save to refresh the preview.");
      return;
    }
    if (msg.type === "pending") {
      setBanner("pending", "Rendering…");
      return;
    }
    if (msg.type !== "scrollToId" || !msg.id) return;
    scrollToId(msg.id);
  });
  function postChangeFocus(id) {
    focusedChangeId = id;
    post({ type: "changeFocus", id: id || null });
  }
  function markedChange(el) {
    return el && document.body.dataset.mode === "tracked" &&
      !el.matches(".change-unchecked") && !el.closest("del.change-unchecked");
  }
  /** Eat selectionchange after an empty/chrome dismiss so a nearby caret cannot resurrect the pointer. */
  var suppressSelectUntil = 0;
  var selectGestureFromGlyph = false;
  function clickHitsGlyph(ev, el) {
    if (el.closest && el.closest("math, img, svg, video, canvas")) return true;
    var x = ev.clientX;
    var y = ev.clientY;
    var range = document.createRange();
    for (var c = el.firstChild; c; c = c.nextSibling) {
      if (c.nodeType !== 3 || !c.nodeValue.trim()) continue;
      range.selectNodeContents(c);
      var rects = range.getClientRects();
      for (var i = 0; i < rects.length; i++) {
        var r = rects[i];
        if (x >= r.left && x <= r.right && y >= r.top && y <= r.bottom) return true;
      }
    }
    return false;
  }
  function dismissLiveSelect() {
    suppressSelectUntil = Date.now() + 400;
    var selDismiss = window.getSelection();
    if (selDismiss) selDismiss.removeAllRanges();
    post({ type: "select", id: null });
  }
  var selectionLqText = (${selectionLqText.toString()});
  document.addEventListener("mousedown", function (ev) {
    var t = ev.target;
    var el = t && t.nodeType === 1 ? t : t && t.parentElement;
    if (el && el.closest("#lyx-controls")) return;
    selectGestureFromGlyph = !!(el && clickHitsGlyph(ev, el));
  });
  document.addEventListener("selectionchange", function () {
    if (document.activeElement && document.activeElement.closest("#lyx-controls")) return;
    if (Date.now() < suppressSelectUntil) return;
    var sel = window.getSelection();
    if (!sel || !sel.anchorNode) {
      postChangeFocus(null);
      return;
    }
    var node = sel.anchorNode.nodeType === 1 ? sel.anchorNode : sel.anchorNode.parentElement;
    var changeEl = node && node.closest ? node.closest("ins.change-inserted, del.change-deleted") : null;
    postChangeFocus(markedChange(changeEl) ? changeEl.id || changeEl.dataset.ref : null);
    var owner = node && node.closest ? node.closest("[data-ref]") : null;
    // Empty selectionchange is focus-collapse and paint(); do not dismiss (DL146 J4 C).
    if (!owner) return;
    var id = owner.getAttribute("data-ref") || owner.id;
    if (!id) return;
    var multi = false;
    if (!sel.isCollapsed && sel.focusNode) {
      var focus = sel.focusNode.nodeType === 1 ? sel.focusNode : sel.focusNode.parentElement;
      var other = focus && focus.closest ? focus.closest("[data-ref]") : null;
      multi = !!(other && other !== owner);
    }
    var text = selectionLqText(sel, owner, multi);
    // Chip object: selection wholly inside <summary> → empty needle (rebuild inset, don't --find "ERT").
    if (
      owner.tagName === "DETAILS" && owner.classList && owner.classList.contains("disclose")
    ) {
      var sum = owner.querySelector(":scope > summary");
      if (
        sum && sel.anchorNode && sum.contains(sel.anchorNode) &&
        (!sel.focusNode || sum.contains(sel.focusNode))
      ) {
        text = "";
      }
    }
    post({ type: "select", id: id, selectedText: text, multi: multi });
  });
  // Click chip (summary) publishes object select even when toggle steals text selection.
  document.addEventListener("click", function (ev) {
    var t = ev.target;
    var el = t && t.nodeType === 1 ? t : t && t.parentElement;
    if (!el || !el.closest) return;
    if (el.closest("#lyx-controls")) return;
    var outlineButton = el.closest("button[data-outline-group]");
    if (outlineButton) {
      post({ type: "openOutlineGroup", group: outlineButton.dataset.outlineGroup });
      return;
    }
    var details = el.closest("details.disclose");
    if (details) {
      var sum = details.querySelector(":scope > summary");
      if (sum && (el === sum || sum.contains(el))) {
        var oid = details.getAttribute("data-ref") || details.id;
        if (oid) {
          post({ type: "select", id: oid, selectedText: "", multi: false });
          return;
        }
      }
    }
    var mapped = el.closest("[data-ref]");
    var chrome = false;
    for (var n = el; n && n.nodeType === 1 && n !== document.body; n = n.parentElement) {
      if (window.getComputedStyle(n).userSelect === "none") {
        chrome = true;
        break;
      }
    }
    // Drag (including multi) starts on a glyph and ends with a click on the common
    // ancestor (section/article). That click looks empty — do not dismiss.
    var selNow = window.getSelection();
    if (selectGestureFromGlyph && selNow && !selNow.isCollapsed && !chrome) return;
    // Keep only a click on real content (glyph / math / img). Padding of a mapped
    // layout still has data-ref and a collapsed caret — that is "empty", not a pointer.
    if (!chrome && mapped && clickHitsGlyph(ev, el)) return;
    dismissLiveSelect();
  });
  window.addEventListener("blur", function () {
    postChangeFocus(null);
  });
})();
</script>`
    : "";
  return `<!doctype html>
<html>
<head>
<meta charset="UTF-8">
<meta http-equiv="Content-Security-Policy" content="${liveWebviewCsp(options.imgCsp ?? "'none'", scriptSrc)}">
<title>${escapeHostText(options.title)}</title>
<style>
body { font-family: var(--vscode-font-family); color: var(--vscode-foreground); background: var(--vscode-editor-background); margin: 0; padding: 1rem 1.25rem 2rem; }
#lyx-controls { position: sticky; top: 0; z-index: 10; display: flex; justify-content: flex-end; align-items: center; gap: 0.4rem; min-height: 2rem; padding: 0.25rem 0.4rem; margin-bottom: 0.75rem; border-bottom: 1px solid var(--vscode-panel-border); background: var(--vscode-editorWidget-background, var(--vscode-editor-background)); font-size: 0.85em; user-select: none; }
#lyx-change-view { font: inherit; color: var(--vscode-dropdown-foreground, var(--vscode-foreground)); background: var(--vscode-dropdown-background, var(--vscode-editor-background)); border: 1px solid var(--vscode-dropdown-border, var(--vscode-contrastBorder, transparent)); border-radius: 3px; padding: 0.25rem 0.4rem; max-width: 100%; }
#lyx-change-view::after { content: " ▾"; }
#lyx-controls :focus-visible { outline: 2px solid var(--vscode-focusBorder); outline-offset: 1px; }
#lyx-change-notice { flex: 1; overflow-wrap: anywhere; }
#lyx-change-menu { position: absolute; right: 0; top: 100%; box-sizing: border-box; min-width: min(13rem, 100%); max-width: 100%; max-height: 65vh; overflow: auto; padding: 0.4rem; border: 1px solid var(--vscode-menu-border, var(--vscode-panel-border)); border-radius: 4px; background: var(--vscode-menu-background, var(--vscode-editor-background)); color: var(--vscode-menu-foreground, var(--vscode-foreground)); box-shadow: 0 2px 8px var(--vscode-widget-shadow); }
#lyx-change-menu button, #lyx-authors label { display: block; width: 100%; box-sizing: border-box; padding: 0.3rem 0.5rem; font: inherit; text-align: start; overflow-wrap: anywhere; cursor: pointer; }
#lyx-change-menu button { border: 0; border-radius: 3px; background: transparent; color: inherit; }
#lyx-change-menu button[aria-pressed="true"] { font-weight: bold; }
#lyx-change-menu button[aria-pressed="true"]::after { content: " ✓"; }
#lyx-change-menu button:hover, #lyx-authors label:hover { background: var(--vscode-list-hoverBackground); }
#lyx-authors { min-width: 0; margin: 0.15rem 0.25rem 0.4rem 0.75rem; padding: 0; border: 0; border-inline-start: 1px solid var(--vscode-panel-border); }
#lyx-authors legend { padding-inline: 0.5rem; color: var(--vscode-descriptionForeground); }
#lyx-authors input { accent-color: var(--vscode-focusBorder); }
article.lyx-live [id] { scroll-margin-top: 3.5rem; }
.banner, .diagnostics { --banner-accent: var(--vscode-editorWarning-foreground); padding: 0.4rem 0.6rem; margin-bottom: 0.75rem; border: 1px solid var(--vscode-panel-border); border-left: 3px solid var(--banner-accent); border-radius: 4px; background: color-mix(in srgb, var(--banner-accent) 8%, var(--vscode-editor-background)); }
.banner.error { --banner-accent: var(--vscode-errorForeground); }
.banner.pending { --banner-accent: var(--vscode-editorInfo-foreground); }
article.lyx-live { line-height: 1.45; overflow-x: auto; }
/* A scrolling article would trap sticky child labels above the visible page. */
article.lyx-live:has(.included-document) { overflow: visible; }
article.lyx-live:has(.included-document) :is(.standard, figure):has(table, img):not(:has(.included-document)) { overflow-x: auto; }
.included-document { text-indent: 0; border-inline-start: 2px solid var(--vscode-descriptionForeground); padding-inline-start: 0.65rem; margin-block: 0.6rem; }
.included-document .included-document { margin-inline-start: calc(-0.65rem - 2px); }
.included-source { position: sticky; top: var(--lyx-toolbar-height, 2.6rem); z-index: 2; padding-block: 0.15rem; background: var(--vscode-editor-background); color: var(--vscode-descriptionForeground); font: 0.85em var(--vscode-font-family); text-align: start; overflow-wrap: anywhere; user-select: none; }
.outline-list, .generated-list > summary, .external-listing > summary, details.float-listings > summary {
  box-sizing: border-box; width: fit-content; max-width: 100%; padding: 0.12em 0.45em;
  border: 1px solid var(--vscode-contrastBorder, var(--vscode-descriptionForeground)); border-radius: 3px;
  color: var(--vscode-foreground); background: var(--vscode-editorWidget-background, var(--vscode-editor-background));
  font: inherit; font-size: 0.88em; text-indent: 0; text-align: start; cursor: pointer;
}
.outline-list { display: block; }
.outline-list, .generated-list > summary, .external-listing > summary { margin-inline: auto; }
.outline-list:disabled { color: var(--vscode-disabledForeground); cursor: default; }
.outline-list:focus-visible, summary:focus-visible { outline: 2px solid var(--vscode-focusBorder); }
.generated-list, .external-listing, .float-listings { text-indent: 0; }
.graphic-hidden { display: inline-block; padding: 0.2em 0.55em; border: 1px solid var(--vscode-descriptionForeground); text-indent: 0; }
.graphic-hidden small { display: block; color: var(--vscode-descriptionForeground); }
article.lyx-live section { margin: 0 0 1rem; }
article.lyx-live h1, article.lyx-live h2, article.lyx-live h3, article.lyx-live h4 { margin: 0.8em 0 0.4em; }
h1.title { font-size: 1.85em; text-align: center; font-weight: bold; margin: 0.4em 0 0.6em; }
div.author { font-size: 1.15em; text-align: center; margin: 0.35em 0 1em; }
div.date { text-align: center; margin: 0.35em 0 1em; }
div.abstract { margin: 1.5em 2.5em 2em; }
.abstract_label { display: block; font-weight: bold; text-align: center; margin-bottom: 0.6em; }
.abstract_item { font-size: 0.95em; margin: 0.4em 0; }
div.standard { margin: 0 0 0.8em; }
article.lyx-live[data-par-sep="indent"] div.standard {
  text-indent: var(--par-indent, 1.5em);
  margin-bottom: 0.35em;
}
article.lyx-live[data-par-sep="indent"] :is(h1, h2, h3, h4, h5, h6) + div.standard,
article.lyx-live[data-par-sep="indent"] :is(ol, ul, dl, blockquote, pre) + div.standard,
article.lyx-live[data-par-sep="indent"] div.abstract + div.standard {
  text-indent: 0;
}
div.subtitle { font-size: 1.2em; text-align: center; margin: 0.2em 0 0.8em; }
blockquote { margin: 0.5em 1.5em; }
dl.description dt { font-weight: bold; }
ol.enumi { list-style-type: decimal; }
ol.enumii { list-style-type: lower-alpha; }
ol.enumiii { list-style-type: lower-roman; }
ol.enumiv { list-style-type: upper-alpha; }
figure.float-figure, figure.float-table { display: block; margin: 1.2em auto; text-align: center; }
figure > figcaption { display: flex; width: fit-content; max-width: 100%; margin: 0 auto 0.6em; gap: 0.25em; }
figure > figcaption > .float-caption-prefix { flex: none; }
/* Block, not flex: a figure note with inline math would otherwise become
 * anonymous flex items and paint as two text columns (DL151). */
figure > .float-body { display: block; margin: 0.4em 0; }
/* LyX paints a normal table as Inline (InsetTabular::rowFlags). A centered
 * paragraph can then sit several tables side by side. Long tables are Display.
 * tabularvalignment (LyX: first/last table line on the surrounding baseline)
 * lives on span.lyx-tabular — CSS top/middle/bottom on the <table> is a no-op
 * when the tables are the same height (they all fill the line box). */
span.lyx-tabular { display: inline-block; margin: 0.35em 0.4em; }
span.lyx-tabular > table { display: table; margin: 0; line-height: normal; }
span.lyx-tabular-strut {
  display: inline-block;
  width: 0;
  height: 0;
  overflow: hidden;
  font-size: 0;
  line-height: 0;
}
/* Top: first table line on the text baseline (table hangs below). The strut
 * is the wrapper's only in-flow line, so the inline-block baseline is at the top. */
span.lyx-tabular-top { vertical-align: baseline; line-height: 0; }
/* Middle: table centre on the text baseline. */
span.lyx-tabular-middle { vertical-align: middle; }
/* Bottom: last table line on the text baseline (table sits above). A block
 * table inside inline-block has no line boxes, so the baseline is the bottom. */
span.lyx-tabular-bottom { vertical-align: baseline; }
table { border-collapse: collapse; }
table.longtable { display: table; margin: 0.75em auto; }
table.longtable.longtable-left { margin-left: 0; margin-right: auto; }
table.longtable.longtable-right { margin-left: auto; margin-right: 0; }
figure table { margin-left: auto; margin-right: auto; }
td, th { border: none; padding: 0.25em 0.5em; }
td.lyx-trim-top, td.lyx-trim-bottom { position: relative; }
/* Isolated trim: 10px gap (page colour). Meeting trims are joined in
 * the HTML, not capped here (Tables 2.14 and 2.15). */
td.lyx-trim-top.lyx-trim-l::before,
td.lyx-trim-bottom.lyx-trim-l::before,
td.lyx-trim-top.lyx-trim-r::after,
td.lyx-trim-bottom.lyx-trim-r::after {
  content: "";
  position: absolute;
  width: 10px;
  height: 1px;
  background: var(--vscode-editor-background, #fff);
  pointer-events: none;
}
td.lyx-trim-top.lyx-trim-l::before { top: -1px; left: -1px; }
td.lyx-trim-top.lyx-trim-r::after { top: -1px; right: -1px; }
td.lyx-trim-bottom.lyx-trim-l::before { bottom: -1px; left: -1px; }
td.lyx-trim-bottom.lyx-trim-r::after { bottom: -1px; right: -1px; }
span.decimal-int { display: inline-block; text-align: right; }
span.decimal-frac { display: inline-block; text-align: left; }
/* LyX InsetNewline::draw: brown return-arrow (left head, shaft, up-stem).
 * Linebreak adds a royal-blue straight arrow to the right (Color_pagebreak). */
span.newline {
  display: inline-block;
  position: relative;
  width: 0.9em;
  height: 0.7em;
  vertical-align: middle;
  color: brown;
  background:
    linear-gradient(currentColor, currentColor) 0 50% / 100% 1.5px no-repeat,
    linear-gradient(currentColor, currentColor) 100% 0 / 1.5px 50% no-repeat;
}
span.newline::before,
span.newline.linebreak::after {
  content: "";
  position: absolute;
  top: 50%;
  width: 0.28em;
  height: 0.28em;
  margin-top: -0.16em;
  box-sizing: border-box;
}
span.newline::before {
  left: 1px;
  border-left: 1.5px solid currentColor;
  border-bottom: 1.5px solid currentColor;
  transform: rotate(45deg);
}
span.newline.linebreak {
  width: 1.85em;
  color: royalblue;
  background:
    linear-gradient(currentColor, currentColor) 0 50% / 100% 1.5px no-repeat,
    linear-gradient(currentColor, currentColor) 0.85em 0 / 1.5px 50% no-repeat;
}
span.newline.linebreak::after {
  right: 1px;
  border-right: 1.5px solid currentColor;
  border-bottom: 1.5px solid currentColor;
  transform: rotate(-45deg);
}
span.hfill {
  display: inline-block;
  flex: 1 1 2em;
  min-width: 2em;
  height: 0.7em;
  margin: 0 0.2em;
  align-self: center;
  box-sizing: border-box;
  vertical-align: middle;
  border-left: 1px solid brown;
  border-right: 1px solid brown;
  background: repeating-linear-gradient(to right, brown 0 2px, transparent 2px 6px) center / 100% 1px no-repeat;
}
span.hfill.hfill-protected { border-color: #8b0000; background-image: linear-gradient(to right, #8b0000, #8b0000); }
span.hfill.dotfill { border-color: royalblue; background: repeating-linear-gradient(to right, royalblue 0 2px, transparent 2px 6px) center / 100% 1px no-repeat; }
span.hfill.hrulefill { border-color: royalblue; background-image: linear-gradient(to right, royalblue, royalblue); }
/* LyX InsetSpace::draw: arrow fills are a Color_special shaft + head, no end caps. */
span.hfill.leftarrowfill,
span.hfill.rightarrowfill {
  border-left: none;
  border-right: none;
  background: linear-gradient(to right, royalblue, royalblue) center / 100% 1px no-repeat;
}
span.hfill.leftarrowfill::before { content: "←"; color: royalblue; }
span.hfill.rightarrowfill::after { content: "→"; color: royalblue; }
div.standard:has(.hfill),
blockquote > div:has(.hfill),
blockquote > p:has(.hfill),
li:has(.hfill),
td:has(.hfill),
dd:has(.hfill) {
  display: flex;
  flex-wrap: nowrap;
  align-items: center;
  width: 100%;
}
/* LyX InsetSpace::draw: non-fill spaces are a 4-point U; colour and depth follow metrics. */
span.space-mark {
  display: inline-block;
  box-sizing: border-box;
  border-style: solid;
  border-width: 0 1px 1px 1px;
  vertical-align: baseline;
  margin: 0 0.05em;
}
span.space-mark.baseline { height: 0.35ex; }
span.space-mark.deep { height: 0.7ex; vertical-align: -0.35ex; }
span.space-mark.protected,
span.space-mark.normal,
span.space-mark.visible { width: 0.33em; }
span.space-mark.thin { width: calc(1em / 6); }
span.space-mark.med { width: 0.25em; }
span.space-mark.thick { width: 0.5em; }
span.space-mark.enspace,
span.space-mark.enskip { width: 0.5em; }
span.space-mark.quad { width: 1em; }
span.space-mark.qquad { width: 2em; }
span.space-mark.custom { min-width: 4px; }
span.space-mark.latex { border-color: #8b0000; color: #8b0000; }
span.space-mark.special { border-color: royalblue; color: royalblue; }
span.space-mark.foreground { border-color: currentColor; color: currentColor; }
/* Negative custom length: double-headed arrow (InsetSpace::draw CUSTOM path). */
span.space-mark.arrow {
  height: 0.7em;
  min-width: 24px;
  border: none;
  vertical-align: middle;
  background: linear-gradient(currentColor, currentColor) center / 100% 1px no-repeat;
}
span.space-mark.arrow::before { content: "←"; }
span.space-mark.arrow::after { content: "→"; }
/*
 * DL131 disclosure: click summary to expand/collapse (no hover).
 * Closed = tight colored chip around the label only; open = body below.
 * Do NOT force .disclose-body { display: … } when closed — that kept bodies visible.
 */
details.disclose {
  display: inline-block;
  vertical-align: baseline;
  margin: 0 0.12em;
  padding: 0;
  border: none;
  max-width: 100%;
  /* Paragraph first-line indent must not leak into the label or open body. */
  text-indent: 0;
}
details.disclose > summary {
  cursor: pointer;
  list-style: none;
  display: inline-block;
  vertical-align: baseline;
  font-weight: 600;
  font-size: 0.85em;
  line-height: 1.25;
  padding: 0.05em 0.4em;
  margin: 0;
  border: 1px solid #888;
  border-radius: 3px;
  background: #f0f0f0;
  color: #222;
}
details.disclose > summary::-webkit-details-marker { display: none; }
details.disclose[open] {
  display: inline-block;
  vertical-align: top;
  /* Hug content; cap at the page (article / preview pane, including splitter drag). */
  width: max-content;
  max-width: 100%;
  box-sizing: border-box;
  margin: 0.35em 0.12em;
}
details.disclose[open] > summary {
  margin-bottom: 0.25em;
}
details.disclose[open] > .disclose-body {
  display: block;
  width: max-content;
  max-width: 100%;
  box-sizing: border-box;
  overflow-wrap: break-word;
  margin: 0.15em 0 0.25em;
  padding: 0.35em 0.5em;
  border: 1px solid #888;
  border-radius: 3px;
  background: var(--vscode-editor-background, #fff);
}
/* Block layouts inside the box would otherwise stretch to the page even for a short phrase. */
details.disclose[open] > .disclose-body > .plain_layout,
details.disclose[open] > .disclose-body > .standard {
  width: max-content;
  max-width: 100%;
  box-sizing: border-box;
}
/* LyX expands a float with multiple paragraphs to the available text width.
 * A figure or table and its caption usually occupy separate paragraphs.
 * Table cells use LyX's tight inset sizing. */
details.disclose.float[open]:not(td *, th *):has(> .disclose-body > figure > :nth-child(2)) {
  display: block;
  width: auto;
}
details.disclose.float[open] > .disclose-body { width: auto; }
/* Open wraps use their stored width and side so text can sit beside them. */
details.disclose.wrap[open] {
  display: block;
  width: var(--wrap-width, 50%);
  max-width: 100%;
  box-sizing: border-box;
}
details.disclose.wrap.wrap-left[open] {
  float: left;
  margin: 0.4em 1em 1em 0;
}
details.disclose.wrap.wrap-right[open] {
  float: right;
  margin: 0.4em 0 1em 1em;
}
details.disclose.wrap[open] > .disclose-body {
  width: 100%;
  max-width: 100%;
  box-sizing: border-box;
}
/* DL150 J4-B: LyX 100col%/100text% Box — full column chrome (inner div has width: 100%). */
details.disclose.box-full[open],
details.disclose.box-full[open] > .disclose-body {
  width: 100%;
  max-width: 100%;
  box-sizing: border-box;
}
/* Footnotes: red number chip; open body uses a note-like content box (not parentheses). */
details.disclose.foot,
details.disclose.foot_intitle {
  vertical-align: super;
}
details.disclose.foot > summary,
details.disclose.foot_intitle > summary {
  font-size: 0.75em;
  vertical-align: super;
  background: #ffd0d0;
  border-color: #c44;
  color: #800;
}
details.disclose.foot[open],
details.disclose.foot_intitle[open] {
  display: inline-block;
  vertical-align: baseline;
  margin: 0.15em 0.12em;
}
details.disclose.foot[open] > summary,
details.disclose.foot_intitle[open] > summary {
  margin-bottom: 0.2em;
  vertical-align: super;
}
details.disclose.foot[open] > .foot_inner,
details.disclose.foot_intitle[open] > .foot_intitle_inner {
  display: block;
  width: max-content;
  max-width: 100%;
  box-sizing: border-box;
  overflow-wrap: break-word;
  margin: 0;
  padding: 0.4em 0.5em;
  border: 1px solid #c44;
  border-radius: 3px;
  background: #fff5f5;
  color: inherit;
}
details.disclose.foot[open] > .foot_inner > .plain_layout,
details.disclose.foot[open] > .foot_inner > .standard,
details.disclose.foot_intitle[open] > .foot_intitle_inner > .plain_layout,
details.disclose.foot_intitle[open] > .foot_intitle_inner > .standard {
  width: max-content;
  max-width: 100%;
  box-sizing: border-box;
}
/* LyX-ish inset label colors */
details.disclose.note-note > summary {
  background: #fff3a0;
  border-color: #c9a000;
  color: #5a4800;
}
details.disclose.note-comment > summary {
  background: #e4e4ff;
  border-color: #5555aa;
  color: #303070;
}
details.disclose.note-greyedout > summary {
  background: #e8e8e8;
  border-color: #888;
  color: #555;
}
details.disclose.note-note[open] > .disclose-body,
details.disclose.note-comment[open] > .disclose-body {
  border-color: #c9a000;
  background: #fffceb;
}
details.disclose.note-comment[open] > .disclose-body {
  border-color: #5555aa;
  background: #f7f7ff;
}
/* Greyedout: inline inner layouts so a short note does not stretch like a block paragraph. */
details.disclose.note-greyedout[open] > .disclose-body {
  border-color: #888;
  background: #f4f4f4;
  color: #A0A0A0;
  padding: 0.25em 0.4em;
}
/*
 * DL050: LyX InheritFont false for Foot / Note / Marginal — open body must not
 * pick up host layout align/size (Author center+Large, Title, Standard align /
 * paragraph_spacing, …). Chip still sits on the host line; only the open box
 * is shielded. rem sizes are relative to the preview root, not the host em.
 */
details.disclose.foot[open] > .foot_inner,
details.disclose.foot_intitle[open] > .foot_intitle_inner,
details.disclose.note-note[open] > .disclose-body,
details.disclose.note-comment[open] > .disclose-body,
details.disclose.note-greyedout[open] > .disclose-body,
details.disclose.marginal[open] > .disclose-body {
  text-align: start;
  font-weight: normal;
  font-style: normal;
  font-variant: normal;
  line-height: 1.45;
  font-family: var(--vscode-font-family);
}
details.disclose.foot[open] > .foot_inner,
details.disclose.foot_intitle[open] > .foot_intitle_inner {
  font-size: 0.95rem;
}
details.disclose.note-note[open] > .disclose-body,
details.disclose.note-comment[open] > .disclose-body,
details.disclose.note-greyedout[open] > .disclose-body,
details.disclose.marginal[open] > .disclose-body {
  font-size: 1rem;
}
details.disclose.note-greyedout[open] .plain_layout,
details.disclose.note-greyedout[open] .note_greyedout {
  display: inline;
  margin: 0;
  padding: 0;
}
details.disclose.argument.short-title > summary {
  background: #efe6d6;
  border-color: #8a7040;
  color: #5a4010;
}
details.disclose.float-figure > summary,
details.disclose.wrap.wrap-figure > summary {
  background: #d4efd4;
  border-color: #2a8a2a;
  color: #145214;
}
details.disclose.float-table > summary,
details.disclose.wrap.wrap-table > summary {
  background: #d6e4ff;
  border-color: #2a5aaa;
  color: #1a3560;
}
details.disclose.float-figure[open] > .disclose-body,
details.disclose.wrap.wrap-figure[open] > .disclose-body {
  border-color: #2a8a2a;
}
details.disclose.float-table[open] > .disclose-body,
details.disclose.wrap.wrap-table[open] > .disclose-body {
  border-color: #2a5aaa;
}
/* The chip is the float (DL043). Inner wrap fills the chip: keep float off
 * so the picture stays inside the box, and fill width so stored 40col% does
 * not nest as 40% of the already-40% chip. Closed chip stays inline. */
details.disclose.wrap[open] > .disclose-body {
  overflow: auto;
  display: flow-root;
}
details.disclose.wrap[open] .wrap {
  float: none !important;
  margin: 0 !important;
  width: 100% !important;
  max-width: 100%;
}
details.disclose.wrap[open] .wrap figure {
  width: 100%;
  max-width: 100%;
}
details.disclose.box > summary {
  background: #ececec;
  border-color: #666;
}
details.disclose.marginal > summary {
  background: #f3e6ff;
  border-color: #7a4aaa;
  color: #402060;
}
details.disclose.branch > summary {
  background: #ffe6cc;
  border-color: #cc7700;
}
details.disclose.flex-container > summary {
  background: #e8f4f8;
  border-color: #3a7a8a;
}
/* Denylist plain-text markers (Preview-only; native XHTML omits these). */
details.disclose.ert > summary,
details.disclose.phantom > summary,
details.disclose.nomencl-marker > summary {
  background: #f0f0f0;
  border-color: #777;
  color: #333;
  font-family: ui-monospace, Consolas, monospace;
  font-weight: 600;
}
details.disclose.index-marker > summary,
details.disclose.index-macro > summary {
  background: #f0f0f0;
  border-color: #777;
  color: #333;
  font-weight: 600;
}
details.disclose.ert[open] > .disclose-body,
details.disclose.phantom[open] > .disclose-body,
details.disclose.nomencl-marker[open] > .disclose-body {
  font-family: ui-monospace, Consolas, monospace;
  font-size: 0.9em;
  white-space: pre-wrap;
  word-break: break-word;
}
code.marker-body,
code.ert-body {
  font-family: inherit;
  font-size: inherit;
  background: transparent;
  padding: 0;
}
/* Sole wraps are promoted out of Standard. Floats stay in the paragraph
 * so first-line indent can sit the box (DL045). */
section > details.disclose.float,
section > details.disclose.wrap,
article > details.disclose.float,
article > details.disclose.wrap {
  display: block;
  margin: 0.6em 0;
}
span.formula { }
math { font-family: "Cambria Math", "Latin Modern Math", "STIX Two Math", serif; font-size: 1.05em; }
span.formula:has(> math[display="block"]),
span.formula-row {
  display: grid;
  grid-template-columns: 4em 1fr 4em;
  align-items: center;
  width: 100%;
  margin: 1.2em 0;
}
span.formula:has(> .formula-row) {
  display: block;
  width: 100%;
  margin: 1.2em 0;
}
span.formula-row { margin: 0.35em 0; }
span.formula:has(> math[display="block"]) > math,
span.formula-row > math {
  grid-column: 2;
  justify-self: center;
}
span.formula:has(> math[display="block"]) > .eqno,
span.formula-row > .eqno {
  grid-column: 3;
  justify-self: end;
}
nav.toc { margin: 1.5em 0 2em; }
h2.toc { font-size: 1.3em; margin-bottom: 0.4em; }
nav.toc ol { list-style: none; padding-left: 1.2em; margin: 0.2em 0; }
nav.toc > ol { padding-left: 0; }
nav.toc a { color: inherit; text-decoration: none; }
nav.toc a:hover { text-decoration: underline; }
div.bibliography, div.bibtex { margin-top: 2em; }
h2.bibliography, h2.bibtex { font-size: 1.3em; }
div.bibitem, div.bibtexentry { margin: 0.6em 0 0.6em 2em; text-indent: -2em; }
span.bibitemlabel:before, span.bibtexlabel:before { content: "["; }
span.bibitemlabel:after, span.bibtexlabel:after { content: "] "; }
/* DL145 J6: render-generated chrome — not editable via lq.
 * Disclosure <summary> stays selectable so Hosts can object-select the CST inset
 * (click/highlight chip → rebuild this inset). Summary-only text is forced empty below. */
h2.toc, h2.tochead, h2.bibliography, h2.bibtex,
h2.nomencl, h2.index, .generated-list, .outline-list,
nav.toc, nav.toc.toc-floats,
div.nomencl, div.index,
span.bibitemlabel, span.bibtexlabel,
div.bibtexentry,
span.heading-number,
span.float-caption-prefix,
span.newline, span.hfill,
span.space-mark,
div.lyx-vspace,
span.layout-label,
span.eqno,
span.abstract_label,
span.appendix-label {
  -webkit-user-select: none;
  user-select: none;
}
span.ref, span.citation { }
a.pageref.broken { color: var(--vscode-errorForeground); }
a.pageref.unverified { color: var(--vscode-editorWarning-foreground); }
div.appendix-frame {
  position: relative;
  margin: 1.4em 0 0;
  padding: 0.95em 0.75em 0.35em;
  border-top: 1px solid brown;
  border-left: 1px solid brown;
  border-right: 1px solid brown;
  border-bottom: none;
  box-sizing: border-box;
}
span.appendix-label {
  position: absolute;
  top: 0;
  left: 50%;
  transform: translate(-50%, -50%);
  padding: 0 0.5em;
  background: var(--vscode-editor-background, #fff);
  color: brown;
  font-size: 0.85em;
}
img { max-width: 100%; height: auto; }
div.wrap { float: right; margin: 0.4em 0 1em 1em; }
div.wrap.wrap-left { float: left; margin: 0.4em 1em 1em 0; }
div.wrap img { width: 100%; height: auto; display: block; }
div.wrap .plain_layout { margin: 0 0 0.35em; text-align: center; font-size: 0.9em; }
div.marginal, aside.marginal {
  float: right;
  clear: right;
  width: 12em;
  max-width: 35%;
  margin: 0 0 1em 1em;
  padding: 0.7em 0.8em;
  border: 1px solid var(--vscode-panel-border);
  background: var(--vscode-editorWidget-background);
  font-size: 0.85em;
}
div.marginal .plain_layout, aside.marginal .plain_layout { margin: 0; }
div.color-box {
  margin: 0.6em 0;
  padding: 0.6em 0.8em;
  border: 1px solid var(--vscode-panel-border);
  background: var(--vscode-textBlockQuote-background, var(--vscode-editorWidget-background));
}
span.alert { font-weight: 600; }
span.smallcaps { font-variant: small-caps; }
div.chunk, pre.structure-tree, pre.lilypond, div.chessboard, div.landscape-slide {
  margin: 0.6em 0;
  padding: 0.5em 0.7em;
  border: 1px dashed var(--vscode-panel-border);
  background: var(--vscode-textCodeBlock-background, var(--vscode-editorWidget-background));
  font-family: var(--vscode-editor-font-family, monospace);
  font-size: 0.9em;
  white-space: pre-wrap;
  overflow-x: auto;
}
div.chunk-title { font-weight: 600; margin-bottom: 0.35em; font-family: inherit; }
pre.chunk-body { margin: 0; padding: 0; border: none; background: transparent; white-space: pre-wrap; }
aside.pdf-comment {
  margin: 0.5em 0;
  padding: 0.45em 0.7em;
  border-left: 3px solid var(--vscode-focusBorder);
  background: var(--vscode-editorWidget-background);
  font-size: 0.9em;
}
span.pdf-form {
  display: inline-block;
  margin: 0.15em 0.25em;
  padding: 0.15em 0.4em;
  border: 1px solid var(--vscode-input-border, var(--vscode-panel-border));
  border-radius: 2px;
  background: var(--vscode-input-background, transparent);
}
span.hp-number { font-weight: 700; margin-right: 0.35em; }
span.hp-statement { font-size: 0.95em; }
sup.tablenotemark { font-size: 0.75em; }
span.flex.field { display: inline-block; margin-right: 0.35em; }
div.flex.gloss {
  margin: 0.4em 0;
  padding: 0.35em 0.5em;
  border-left: 2px solid var(--vscode-panel-border);
  font-size: 0.95em;
}
mark.flex.highlight { background: #fff3a0; color: inherit; }
span.flex.overlay { }
div.flex.column { display: inline-block; vertical-align: top; margin: 0 0.5em; }
div.Boxed, div.Framed, div.Doublebox, div.Shadowbox, div.ovalbox, div.Ovalbox, div.Shaded {
  display: block;
  box-sizing: border-box;
  width: max-content;
  max-width: 100%;
  margin: 0.4em 0;
  text-align: center;
}
div.Boxed, div.Framed { border: solid thick currentColor; padding: 0.5ex; }
div.Doublebox { border: double thick currentColor; padding: 0.5ex; }
div.Shadowbox {
  border: solid medium gray;
  border-bottom: solid 0.6em currentColor;
  border-right: solid 0.6em currentColor;
  padding: 0.5ex;
}
div.ovalbox { border: groove medium currentColor; padding: 0.5ex; border-radius: 1em; }
div.Ovalbox { border: ridge thick currentColor; padding: 0.5ex; border-radius: 1em; }
div.Shaded { background: color-mix(in srgb, currentColor 12%, transparent); padding: 0.5ex; }
div.Frameless { margin: 1em 0; }
.float-listings {
  margin: 0.8em 0;
  width: fit-content;
  max-width: 100%;
}
div.float-listings { width: auto; }
code.listings, pre.include {
  display: block;
  width: fit-content;
  max-width: 100%;
  box-sizing: border-box;
  white-space: pre-wrap;
  font-family: ui-monospace, Consolas, "Courier New", monospace;
  font-size: 0.92em;
  margin: 0;
  padding: 0.6em 0.75em;
  background: color-mix(in srgb, currentColor 6%, transparent);
  overflow-x: auto;
}
div.right_address { text-align: right; }
div.hanging { text-indent: -2em; padding-left: 2em; }
div.initial { margin: 0.8em 0; }
span.dropcap {
  float: left;
  font-size: 2.8em;
  line-height: 0.85;
  font-weight: bold;
  padding-right: 0.12em;
}
div.multicol { column-gap: 1.4em; margin: 0.8em 0; }
div.theorem, div.lemma, div.proposition, div.conjecture, div.corollary,
div.claim, div.fact, div.remark, div.proof, div.assumption, div.axiom,
div.criterion, div.condition, div.notation, div.summary, div.conclusion {
  font-style: italic;
  margin: 0.8em 0;
}
div.definition, div.example, div.problem, div.exercise, div.question, div.note, div.algorithm {
  margin: 0.8em 0;
}
.layout-label { font-style: normal; font-weight: bold; }
span.noun { font-variant: small-caps; }
u.dline { text-decoration-style: double; }
u.wline { text-decoration-style: wavy; }
span.note_greyedout, aside.note-greyedout {
  display: inline;
  color: #A0A0A0;
  padding: 0 1ex;
}
/* Preview: non-click chrome box (not <details>); inline in the sentence. */
div.preview {
  display: inline-block;
  vertical-align: baseline;
  width: fit-content;
  max-width: 100%;
  margin: 0 0.15em;
  padding: 0.15em 0.4em;
  border: 1px dashed #6a7a8a;
  border-radius: 3px;
  background: #f7fafc;
  box-sizing: border-box;
}
div.preview > .standard,
div.preview > .plain_layout {
  display: inline;
  margin: 0;
}
/* Info toolbar icons: don't inherit figure img max-width sizing. */
img.info-icon {
  width: 1.15em;
  height: 1.15em;
  max-width: none;
  vertical-align: text-bottom;
  display: inline;
}
/* Quiet break / spacing chrome (Preview vs GUI). */
div.lyx-pagebreak {
  display: block;
  margin: 1.1em 0;
  border: none;
  border-top: 2px dashed #999;
  text-align: center;
  line-height: 0;
}
div.lyx-pagebreak > .lyx-break-label {
  display: inline-block;
  line-height: 1.2;
  padding: 0 0.5em;
  background: var(--vscode-editor-background, #fff);
  color: #777;
  font-size: 0.7em;
  font-weight: 600;
  letter-spacing: 0.04em;
  text-transform: uppercase;
}
div.lyx-separator {
  display: block;
  margin: 0.7em 0;
  border-top: 1px solid #bbb;
  height: 0;
}
div.lyx-vspace {
  display: flex;
  justify-content: center;
  align-items: center;
  gap: 0.45em;
  box-sizing: border-box;
  width: 100%;
  margin: 0.35em 0;
  color: brown;
  font-size: 0.8em;
  font-weight: 600;
  line-height: 1.2;
}
div.lyx-vspace > .lyx-vspace-mark {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: space-between;
  flex: 0 0 10px;
  width: 10px;
  align-self: stretch;
  min-height: 1.5em;
  box-sizing: border-box;
  background: linear-gradient(brown, brown) 50% / 1.5px calc(100% - 8px) no-repeat;
}
div.lyx-vspace > .lyx-vspace-mark::before,
div.lyx-vspace > .lyx-vspace-mark::after {
  content: "";
  width: 0;
  height: 0;
  border-left: 4px solid transparent;
  border-right: 4px solid transparent;
}
div.lyx-vspace.added > .lyx-vspace-mark::before { border-bottom: 5px solid brown; }
div.lyx-vspace.added > .lyx-vspace-mark::after { border-top: 5px solid brown; }
div.lyx-vspace.removed > .lyx-vspace-mark::before { border-top: 5px solid brown; }
div.lyx-vspace.removed > .lyx-vspace-mark::after { border-bottom: 5px solid brown; }
div.lyx-vspace.vfill > .lyx-vspace-mark::before,
div.lyx-vspace.vfill > .lyx-vspace-mark::after {
  width: 8px;
  height: 1.5px;
  border: none;
  background: brown;
}
div.lyx-vspace > .lyx-vspace-label {
  color: brown;
  font-weight: 600;
}
/* DL133 tracked-change views over one change-aware render (default: Tracked). */
ins.change-inserted {
  text-decoration: underline;
}
del.change-deleted {
  text-decoration: line-through;
}
/* <details> chips are atomic inline boxes, so a parent <ins>/<del>
 * text-decoration cannot reach inside them; apply the marks to the chip's
 * children explicitly. J-A: a deleted chip label keeps its strike, but the
 * expanded box uses a diagonal stamp instead of a body line-through. */
body[data-mode="tracked"] details[data-change-kind="ins"] > * {
  text-decoration: underline;
}
body[data-mode="tracked"] details[data-change-kind="del"] > summary {
  text-decoration: line-through;
}
/* J-A: the deleted expanded box gets a diagonal stamp inside the body only,
 * running bottom-left to top-right (the 50% band of a "to top left"
 * gradient is perpendicular to the gradient axis). The body span is the
 * only direct <span> child of a disclosure; footnotes name it foot_inner /
 * foot_intitle_inner instead of disclose-body, so match the span role. */
body[data-mode="tracked"] details[data-change-kind="del"][open] > span {
  position: relative;
}
body[data-mode="tracked"] details[data-change-kind="del"][open] > span::after {
  content: "";
  position: absolute;
  inset: 0;
  pointer-events: none;
  background-image: linear-gradient(
    to top left,
    transparent calc(50% - 1px),
    currentColor calc(50% - 1px),
    currentColor calc(50% + 1px),
    transparent calc(50% + 1px)
  );
}
/* Author-distinct palette: color = who, underline/strike = what happened. */
ins.change-author-0, del.change-author-0 { color: var(--author-0, #1a7f37); }
ins.change-author-1, del.change-author-1 { color: var(--author-1, #0969da); }
ins.change-author-2, del.change-author-2 { color: var(--author-2, #bc4c00); }
ins.change-author-3, del.change-author-3 { color: var(--author-3, #8250df); }
ins.change-author-4, del.change-author-4 { color: var(--author-4, #087e8b); }
ins.change-author-5, del.change-author-5 { color: var(--author-5, #a40e4c); }
ins.change-author-6, del.change-author-6 { color: var(--author-6, #8b6914); }
ins.change-author-7, del.change-author-7 { color: var(--author-7, #cf222e); }
body.vscode-dark, body.vscode-high-contrast {
  --author-0: #7ee787; --author-1: #79c0ff; --author-2: #ffa657; --author-3: #d2a8ff;
  --author-4: #76e3ea; --author-5: #ff9bce; --author-6: #eacb64; --author-7: #ffa198;
}
/* Tracked: typed chip label colors must not override who made the change. */
body[data-mode="tracked"] details[data-change-kind] > summary {
  color: inherit;
}
/* Dark-theme author inks need a dark surface on both sides of a disclosure. */
body[data-mode="tracked"]:is(.vscode-dark, .vscode-high-contrast)
  details.disclose:is([data-change-kind], :has(:is(ins.change-inserted, del.change-deleted):not(.change-unchecked)))
  > :is(summary, .disclose-body, .foot_inner, .foot_intitle_inner) {
  background: var(--vscode-editor-background);
  color: inherit;
}
/* Original: reject all — show deletions unstruck, hide insertions. */
body[data-mode="original"] ins.change-inserted {
  display: none;
}
body[data-mode="original"] del.change-deleted {
  text-decoration: none;
  color: inherit;
}
body[data-mode="original"] del.change-deleted details.disclose > summary {
  text-decoration: none;
}
body[data-mode="original"] del.change-deleted details.disclose[open] > span::after {
  display: none;
}
.change-paragraph-break {
  user-select: none;
}
body[data-mode="original"] .change-paragraph-break,
body[data-mode="clean"] .change-paragraph-break,
.change-unchecked > .change-paragraph-break {
  display: none;
}
/* Clean: accept all — show insertions plain, hide deletions and whole-deleted
 * containers (J3: no empty-shell gap). */
body[data-mode="tracked"] ins.change-unchecked,
body[data-mode="clean"] ins.change-inserted {
  text-decoration: none;
  color: inherit;
}
body[data-mode="clean"] ins.change-inserted details.disclose > * {
  text-decoration: none;
}
body[data-mode="clean"] del.change-deleted {
  display: none;
}
body[data-mode="tracked"] del.change-unchecked,
body[data-mode="tracked"] div.change-hidden-paragraph,
body[data-mode="clean"] div.change-deleted {
  display: none;
}
.diagnostics { font-size: 0.85em; opacity: 0.85; }
</style>
</head>
<body data-mode="${escapeHostText(mode)}"${options.page === undefined ? "" : ` data-page="${options.page}"`}>
<div id="lyx-controls">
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
${body}
${scrollScript}
</body>
</html>`;
}
