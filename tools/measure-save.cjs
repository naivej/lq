// Compare a full page replacement with a text update on actual CLI output.
// Both samples include running the extension's lq adapter. The DOM is
// jsdom, without Electron IPC, browser layout or painting.
const { resolve, join } = require("node:path");
const { copyFileSync, mkdtempSync, mkdirSync, rmSync, writeFileSync } = require("node:fs");
const assert = require("node:assert/strict");
const { JSDOM } = require("../lyx_preview/node_modules/jsdom");
const { renderWebviewHtml } = require("../lyx_preview/out/webview");
const { runLivePreview } = require("../lyx_preview/out/lqRunner");
const { pageUpdate } = require("../lyx_preview/out/previewUpdate");

const binary = resolve(process.argv[2] || "target/release/lq");
const paragraphs = 5000;
const styled = process.argv.includes("--styled");
const graphic = process.argv.includes("--graphic");
const median = xs => +xs.sort((a,b) => a-b)[xs.length >> 1].toFixed(2);
function open(render, page) {
  const html = renderWebviewHtml({ title:"Saved", render, stale:false, pending:false, page, scriptNonce:"measure" });
  const { window } = new JSDOM(html, { runScripts:"outside-only" });
  let ready;
  window.acquireVsCodeApi = () => ({postMessage(msg) { if (msg.type === "ready") ready = msg.page; }});
  window.eval(window.document.querySelector("script").textContent);
  assert.equal(ready, String(page));
  return { window, bytes:Buffer.byteLength(html), ready:()=>ready };
}

async function measure() {
  const dir = mkdtempSync(resolve(__dirname,"../target/save-"));
  const file = join(dir, "save.lyx");
  let current;
  try {
    mkdirSync(join(dir,".lq"));
    writeFileSync(join(dir,".lq/config.json"), '{"refresh":"none"}');
    const paragraph = s => "\\begin_layout Standard\n" + s + "\n\\end_layout\n";
    const unchanged = paragraph("A saved paragraph in a long document.");
    const image = join(dir, "figure & #1.png");
    if (graphic) copyFileSync(resolve(__dirname,"../tests/fixtures/Synthetic/live-figure.png"),image);
    const figure = graphic ? paragraph("\\begin_inset Graphics\n\tfilename figure & #1.png\n\\end_inset") : "";
    function write(n) {
      writeFileSync(file, "#LyX\n\\lyxformat 643\n\\begin_document\n\\begin_header\n" +
        "\\textclass article\n\\author 1 \"Alice\"\n\\end_header\n\\begin_body\n" +
        unchanged.repeat(paragraphs/2-Number(graphic)) + figure +
        paragraph("Revised\n\\change_inserted 1 1700000000\n" +
          (styled ? "text <\n\\emph on\n\\series bold\n"+n+"\n\\series default\n\\emph default\n> & more"
            : "text <" + n + "> & more") + "\n\\change_unchanged") +
        unchanged.repeat(paragraphs/2-1) + "\\end_body\n\\end_document\n");
    }
    const read = () => runLivePreview(binary, file, 30000, undefined, undefined, undefined, undefined, dir);
    write(0);
    let previous = await read();
    current = open(previous, 0);
    const rows = [];
    for (let round = 0; round < 8; round++) {
      // Alternate which path receives the first render of each pair.
      for (let i = 0; i < 2; i++) {
        const full = (i + round) % 2 === 0;
        const page = round * 2 + i + 1;
        write(page);
        await new Promise(setImmediate);
        global.gc?.();
        const start = performance.now();
        const next = await read();
        const rendered = performance.now();
        let bytes;
        if (full) {
          const replacement = open(next, page);
          bytes = replacement.bytes;
          const old = current;
          current = replacement;
          old.window.close();
        } else {
          const edits = pageUpdate(previous, next)?.edits.map(edit =>
            edit.image ? {...edit, src: require("node:url").pathToFileURL(edit.after).href} : edit);
          assert.equal(edits?.length, 1 + Number(graphic));
          const data = {type:"refreshText", base: String(page-1), page: String(page), edits, stale:false};
          bytes = Buffer.byteLength(JSON.stringify(data));
          const {window} = current;
          window.dispatchEvent(new window.MessageEvent("message",{data}));
        }
        const end = performance.now();
        assert.equal(current.ready(), String(page));
        assert.equal(current.window.document.getElementById("change-1").textContent, "text <" + page + "> & more");
        if (graphic) assert.equal(current.window.document.querySelector("img").dataset.filepath, image);
        if (styled) assert.equal(current.window.document.querySelector("#change-1 em strong").textContent, String(page));
        if (round) rows.push({full, bytes, host:rendered-start, dom:end-rendered, total:end-start});
        previous = next;
      }
    }
    console.table([true,false].map(full => {
      const samples = rows.filter(row => row.full === full);
      const mid = k => median(samples.map(row=>row[k]));
      return {paragraphs, styled, graphic, method:full?"full":"update", pageBytes:mid("bytes"),
        cliAndParseMs:mid("host"), pageMs:mid("dom"), combinedMs:mid("total")};
    }));
  } finally {
    current?.window.close();
    rmSync(dir,{recursive:true,force:true,maxRetries:3});
  }
}
measure().catch(error => {console.error(error); process.exitCode = 1;});
