// Run after npm run compile. Measure through script startup in jsdom.
// The measurements exclude IPC, layout, painting and VS Code itself.
const { execFileSync } = require("node:child_process");
const { mkdirSync, mkdtempSync, rmSync, writeFileSync } = require("node:fs");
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
// A closed jsdom window may survive the next turn, then be collected
// between the two heap readings. Keep each memory sample in a fresh
// process. Time the interactions separately after a warm-up.
function pageHeap(pair) {
  const value = Number(execFileSync(process.execPath, ["--expose-gc", __filename, "--heap", pair],
    {windowsHide:true, encoding:"utf8"}));
  if (!(value > 0)) throw Error("Invalid page heap measurement");
  return value;
}
function sample(paint, heapOnly = false) {
  global.gc();
  const base = process.memoryUsage().heapUsed;
  const start = performance.now();
  const source = paint();
  const painted = performance.now();
  const { window } = new JSDOM(source, { runScripts: "outside-only" });
  const { document } = window;
  const script = document.body.lastElementChild.textContent;
  let scroll, selection;
  window.acquireVsCodeApi = () => ({ postMessage: message => { if (message.type === "select") selection = message; } });
  window.requestAnimationFrame = fn => { fn(); return 1; };
  window.HTMLElement.prototype.scrollIntoView = function () { scroll = this.dataset.ref || this.id; };
  const parsed = performance.now();
  window.eval(script);
  const ready = performance.now();
  const startup = ready - parsed;
  const total = ready - start;
  const host = painted - start;
  const parse = parsed - painted;
  const bytes = Buffer.byteLength(source);
  if (heapOnly) {
    global.gc();
    const heap = (process.memoryUsage().heapUsed - base) / 1048576;
    window.close();
    return heap;
  }
  const box = document.querySelector("input[name=author]");
  const mark = document.getElementById("change-1");
  const neighbor = mark.parentElement.nextElementSibling;
  const next = neighbor.dataset.ref || neighbor.id;
  const disclosure = mark.querySelector("details.disclose");
  if (!next || disclosure?.dataset.changeKind !== "del") throw Error("Missing initial review marks");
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
      if (scroll !== next) throw Error("Missed nearby paragraph");
    }
    if (Boolean(disclosure.dataset.changeKind) !== box.checked) throw Error("Incorrect disclosure mark");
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
  return { bytes, host, parse, startup, total, toggle: median(toggles), reveal: median(reveals), select: median(selections) };
}
// DIR=BINARY exercises actual markup, including the disclosure ownership
// and compact columns supplied by that CLI. DIR alone keeps the small
// hand-built compatibility case useful for testing older host adapters.
function fromFile(dir, binary, cwd) {
  const { parseLiveStdout } = require(resolve(dir, "previewSession.js"));
  const file = resolve(cwd, "review.lyx");
  const names = Array.from({length:40}, (_, i) => '\\author ' + (i+1) + ' "Reviewer ' + i + '"\n');
  const body = changes.map((change,i) =>
    "\\begin_layout Standard\n\\change_deleted " + (1+i%40) + " " + (1700000000+i) + "\ndeleted\n" +
    (i%11 ? "" : "\\begin_inset Note Note\nstatus collapsed\n\n\\begin_layout Plain Layout\nnote\n\\end_layout\n\\end_inset\n") +
    "\\change_unchanged\n\\end_layout\n");
  writeFileSync(file, "#LyX\n\\lyxformat 643\n\\begin_document\n\\begin_header\n\\textclass article\n" +
    names.join("") + "\\end_header\n\\begin_body\n" + body.join("") + "\\end_body\n\\end_document\n");
  return () => {
    const raw = execFileSync(resolve(binary), ["preview",file], {
      cwd, env:{...process.env, LQ_PREVIEW_ASSET_DIR:cwd, LQ_PREVIEW_FORMAT:"lyx-preview/columns-1", LQ_PREVIEW_HTML:"raw-1", LQ_PREVIEW_DOM:"owners-1"},
      encoding:"utf8", maxBuffer:64<<20, windowsHide:true,
    });
    const split = raw.lastIndexOf("\0");
    const render = split < 0 ? parseLiveStdout(raw) : parseLiveStdout(raw.slice(split+1), raw.slice(0,split));
    if (render.changes.length !== changes.length) throw Error("Wrong change count");
    return render;
  };
}

async function measure() {
  const rows = [];
  const heapOnly = process.argv[2] === "--heap";
  for (const pair of process.argv.slice(heapOnly ? 3 : 2)) {
    const [dir,binary] = pair.split("=");
    const cwd = mkdtempSync(resolve(__dirname, "../target/webview-"));
    try {
      mkdirSync(resolve(cwd, ".lq"));
      writeFileSync(resolve(cwd, ".lq/config.json"), '{"refresh":"none"}');
      const { renderWebviewHtml } = require(resolve(dir, "webview.js"));
      const read = binary ? fromFile(dir,binary,cwd) : () => ({changes,html});
      const paint = () => renderWebviewHtml({
        render: read(), title:"Example", stale:false, pending:false, scriptNonce:"measure",
      });
      if (heapOnly) {
        console.log(sample(paint, true));
        return;
      }
      sample(paint);
      const samples = [];
      for (let i=0; i<5; i++) {
        await new Promise(setImmediate);
        samples.push(sample(paint));
      }
      const mid = key => median(samples.map(s => s[key]));
      rows.push({
        dir, binary, htmlBytes:mid("bytes"), hostMs:mid("host"), parseMs:mid("parse"),
        startupMs:mid("startup"), combinedMs:mid("total"),
        pageHeapMiB:median(Array.from({length:3}, () => pageHeap(pair))),
        toggleMs:mid("toggle"), revealMs:mid("reveal"), selectMs:mid("select"),
      });
    } finally {
      rmSync(cwd, {recursive:true,force:true,maxRetries:3});
    }
  }
  console.table(rows);
}
measure().catch(error => {console.error(error); process.exitCode = 1;});
