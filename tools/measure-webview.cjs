// Run after npm run compile. This isolates the webview script in jsdom.
// It excludes parsing, layout, painting and the VS Code host.
const { resolve } = require("node:path");
const { performance } = require("node:perf_hooks");
const { JSDOM } = require("../lyx_preview/node_modules/jsdom");
if (!global.gc || process.argv.length < 3) {
  throw Error("Usage: node --expose-gc tools/measure-webview.cjs path/to/old/out lyx_preview/out");
}
const changes = Array.from({ length: 8000 }, (_, i) => ({
  ordinal: i + 1, type: "deleted", snippet: "deleted", author: "Reviewer " + i % 40,
  ts: String(i), anchorId: "change-" + (i + 1),
}));
const html = '<article class="lyx-live">' + changes.map(({ anchorId }, i) =>
  '<div data-ref="p-' + i + '" class="standard change-deleted">' +
  '<del class="change-deleted" id="' + anchorId + '">deleted' +
  (i % 11 ? "" : '<details class="disclose"><summary>Note</summary><span>note</span></details>') +
  '</del></div>').join("") + "</article>";
const median = times => Number(times.sort((a,b) => a-b)[times.length >> 1].toFixed(2));
function sample(source) {
  const { window } = new JSDOM(source, { runScripts: "outside-only" });
  const { document } = window;
  const script = document.querySelector("script").textContent;
  const box = document.querySelector("input[name=author]");
  const mark = document.getElementById("change-1");
  let scroll, selection;
  window.acquireVsCodeApi = () => ({ postMessage: message => { if (message.type === "select") selection = message; } });
  window.requestAnimationFrame = fn => { fn(); return 1; };
  window.HTMLElement.prototype.scrollIntoView = function () { scroll = this.dataset.ref; };
  global.gc();
  const base = process.memoryUsage().heapUsed;
  const start = performance.now();
  window.eval(script);
  const startup = performance.now() - start;
  global.gc();
  const heap = (process.memoryUsage().heapUsed - base) / 1048576;
  const toggles = [], reveals = [], selections = [];
  for (let i = 0; i < 8; ++i) {
    const t = performance.now();
    box.click();
    toggles.push(performance.now() - t);
    if (!box.checked) {
      scroll = undefined;
      const before = performance.now();
      window.dispatchEvent(new window.MessageEvent("message", { data: { type: "scrollToId", id: mark.id } }));
      reveals.push(performance.now() - before);
      if (scroll !== "p-1") throw Error("Missed nearby paragraph");
    }
    if (mark.parentElement.classList.contains("change-hidden-paragraph") === box.checked) {
      throw Error("Visibility did not track author");
    }
  }
  box.blur();
  const owner = document.createElement("div");
  owner.dataset.ref = "selection";
  owner.innerHTML = "<em>hello</em><strong>world</strong>".repeat(750);
  document.querySelector("article").appendChild(owner);
  window.getSelection().selectAllChildren(owner);
  for (let i = 0; i < 5; ++i) {
    selection = undefined;
    const t = performance.now();
    document.dispatchEvent(new window.Event("selectionchange"));
    selections.push(performance.now() - t);
    if (selection?.selectedText !== "helloworld".repeat(750)) throw Error("Wrong selection");
  }
  window.close();
  return { startup, heap, toggle: median(toggles), reveal: median(reveals), select: median(selections) };
}
const rows = [];
for (const dir of process.argv.slice(2)) {
  const { renderWebviewHtml } = require(resolve(dir, "webview.js"));
  const source = renderWebviewHtml({
    render: { changes, html }, title: "Example", stale: false, pending: false, scriptNonce: "measure",
  });
  sample(source);
  const samples = Array.from({ length: 5 }, () => sample(source));
  rows.push({
    dir, htmlBytes: Buffer.byteLength(source), startupMs: median(samples.map(x => x.startup)),
    startupHeapMiB: median(samples.map(x => x.heap)), toggleMs: median(samples.map(x => x.toggle)),
    revealMs: median(samples.map(x => x.reveal)), selectMs: median(samples.map(x => x.select)),
  });
}
console.table(rows);
