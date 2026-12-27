// Compare a full page replacement with a local update on actual CLI output.
// Both samples include running the extension's lq adapter. The DOM is
// jsdom, without Electron IPC, browser layout or painting.
const { resolve, join } = require("node:path");
const { copyFileSync, cpSync, mkdtempSync, mkdirSync, readFileSync, rmSync, writeFileSync } = require("node:fs");
const assert = require("node:assert/strict");
const { spawn } = require("node:child_process");
const { JSDOM } = require("../lyx_preview/node_modules/jsdom");
const { renderWebviewHtml } = require("../lyx_preview/out/webview");
const { runLivePreview } = require("../lyx_preview/out/lqRunner");
const { PreviewProcesses } = require("../lyx_preview/out/previewProcess");
const { pageUpdate } = require("../lyx_preview/out/previewUpdate");

const binary = resolve(process.argv[2] || "target/release/lq");
const paragraphs = Number(process.argv.find(arg => arg.startsWith("--paragraphs="))?.slice(13) ?? 5000);
assert.ok(Number.isSafeInteger(paragraphs) && paragraphs >= 6 && paragraphs % 2 === 0, "Use an even paragraph count of 6 or more.");
const split = process.argv.includes("--split");
// Alternate the first tracked replacement with accepting every pending change.
const review = process.argv.includes("--review");
// Accept or restore a replacement in the middle of an existing review.
const pending = process.argv.includes("--pending");
// Restyle a pending change without accepting it or changing its owner.
const restyle = process.argv.includes("--restyle");
const filtered = process.argv.includes("--filtered");
if (restyle) assert.ok(pending && !review, "Use --restyle with --pending alone.");
if (filtered) assert.ok(pending, "Use --filtered with --pending.");
if (pending) assert.ok(review || restyle, "Use --pending with --review or --restyle.");
const authors = filtered ? [] : null;
const styled = process.argv.includes("--styled");
const graphic = process.argv.includes("--graphic");
const guide = process.argv.includes("--guide");
const burst = process.argv.includes("--burst");
const freshIcons = process.argv.includes("--fresh-icons");
if (guide) assert.ok(!(review || restyle || split || styled || graphic), "Use --guide on its own.");
const median = xs => +xs.sort((a,b) => a-b)[xs.length >> 1].toFixed(2);
function open(render, page) {
  const html = renderWebviewHtml({ title:"Saved", render, authors, stale:false, pending:false, page, scriptNonce:"measure" });
  const { window } = new JSDOM(html, { runScripts:"outside-only" });
  let ready;
  window.acquireVsCodeApi = () => ({postMessage(msg) { if (msg.type === "ready") ready = msg.page; }});
  window.eval(window.document.querySelector("script").textContent);
  assert.equal(ready, String(page));
  return { window, bytes:Buffer.byteLength(html), ready:()=>ready };
}

async function measure() {
  const dir = mkdtempSync(resolve(__dirname,"../target/save-"));
  const file = guide ? join(dir, "fixtures/Help/UserGuide.lyx") : join(dir, "save.lyx");
  const processes = burst ? new PreviewProcesses() : undefined;
  const exits = [];
  let current, previousAssets;
  try {
    mkdirSync(join(dir,".lq"));
    writeFileSync(join(dir,".lq/config.json"), '{"refresh":"none"}');
    // Keep the manual and its relative references together. Edit inside
    // a nested list item immediately following a keyboard shortcut.
    let manual;
    if (guide) {
      cpSync(resolve(__dirname,"../tests/fixtures"),join(dir,"fixtures"),{recursive:true});
      manual = readFileSync(file,"utf8");
      assert.ok(manual.includes("changed the nesting depth"));
    }
    const paragraph = s => "\\begin_layout Standard\n" + s + "\n\\end_layout\n";
    const unchanged = paragraph((pending ? "\\change_inserted 1 1700000000\n" : "") +
      "A saved paragraph in a long document." + (pending ? "\n\\change_unchanged" : ""));
    const image = join(dir, "figure & #1.png");
    if (graphic) copyFileSync(resolve(__dirname,"../tests/fixtures/Synthetic/live-figure.png"),image);
    const figure = graphic ? paragraph("\\begin_inset Graphics\n\tfilename figure & #1.png\n\\end_inset") : "";
    function write(n) {
      if (guide) {
        writeFileSync(file, manual.replace("changed the nesting depth", "changed the nesting depth (revision " + n + ")"));
        return;
      }
      const changed = (restyle ? n%2 : styled) ? "text <\n\\emph on\n\\series bold\n"+n+"\n\\series default\n\\emph default\n> & more"
        : "text <" + n + "> & more";
      const deletion = review ? "\\change_deleted 1 1700000000\nold\n\\change_unchanged\n" : "";
      const edit = review && n%2 ? "accepted" :
        deletion + "\\change_inserted 1 1700000000\n" + changed + "\n\\change_unchanged";
      writeFileSync(file, "#LyX\n\\lyxformat 643\n\\begin_document\n\\begin_header\n" +
        "\\textclass article\n\\author 1 \"Alice\"\n\\end_header\n\\begin_body\n" +
        unchanged.repeat(paragraphs/2-Number(graphic)) + figure +
        (split && n%2 ? paragraph("Revised") + paragraph(edit) : paragraph("Revised\n" + edit)) +
        unchanged.repeat(paragraphs/2-2) + paragraph("End") + "\\end_body\n\\end_document\n");
    }
    let cliBytes = 0, launches = 0;
    async function read(previous) {
      const assetDir = mkdtempSync(join(dir,"render-"));
      cliBytes = 0;
      const render = await runLivePreview(binary, file, 30000, {
        assetDir, previousAssets, processes: previous && processes,
        previous: freshIcons ? {...previous, icons:undefined} : previous,
        spawnFn(...args) {
          launches++;
          const child = spawn(...args);
          exits.push(new Promise(done => child.once("close",done)));
          child.stdout.on("data", part => { cliBytes += Buffer.byteLength(part); });
          return child;
        },
      });
      previousAssets = assetDir;
      return render;
    }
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
        const next = await read(previous);
        const rendered = performance.now();
        let bytes;
        if (full) {
          const replacement = open(next, page);
          bytes = replacement.bytes;
          const old = current;
          current = replacement;
          old.window.close();
        } else {
          const update = pageUpdate(previous, next);
          assert.ok(update);
          assert.equal(!!update.paragraphs, review || restyle || split);
          const edits = update.edits.map(edit =>
            edit.image ? {...edit, src: require("node:url").pathToFileURL(edit.after).href} : edit);
          if (guide) assert.equal(edits.filter(edit => !edit.image).length,1);
          else assert.equal(edits.length, Number(!review && !restyle && !split) + Number(graphic));
          const data = {type:"refreshText", base: String(page-1), page: String(page), mode:"tracked", ...update, edits,
            selected:(update.reviewers || update.reviewerEdit) && authors, stale:false};
          bytes = Buffer.byteLength(JSON.stringify(data));
          const {window} = current;
          window.dispatchEvent(new window.MessageEvent("message",{data}));
        }
        const end = performance.now();
        assert.equal(current.ready(), String(page));
        const doc = current.window.document;
        const extra = Number(split && page%2 === 1);
        if (!guide) assert.equal(doc.getElementById("tok-"+(paragraphs+Number(graphic)+extra)).textContent,"End");
        if (guide) {
          assert.ok(doc.querySelector("article").textContent.includes("changed the nesting depth (revision "+page+")"));
        } else if (review && page%2) {
          if (!pending) {
            assert.equal(doc.getElementById("lyx-authors"),null);
            assert.equal(doc.querySelector("ins,del"),null);
          }
          assert.equal(doc.getElementById("tok-"+(paragraphs/2+1+Number(graphic))).textContent,split ? "Revised" : "Revisedaccepted");
        } else {
          const target = doc.getElementById("tok-"+(paragraphs/2+1+Number(graphic)+extra));
          assert.equal(target.querySelector("ins").textContent, "text <" + page + "> & more");
          if (review) assert.equal(doc.querySelector("del").textContent,"old");
          if (restyle ? page%2 : styled) assert.equal(target.querySelector("ins em strong").textContent,String(page));
          assert.equal(target.querySelector("ins").classList.contains("change-unchecked"),filtered);
          assert.equal(doc.querySelector("input[name=author]").value, "Alice");
        }
        if (pending) {
          const last = paragraphs - 2 - Number(graphic) + (restyle ? 1 : page%2 ? 0 : 2);
          assert.equal(doc.getElementById("change-"+last)?.textContent, "A saved paragraph in a long document.");
          assert.equal(doc.getElementById("change-"+(last+1)),null);
          const anchors = JSON.parse(doc.querySelector("input[name=author]").dataset.anchors);
          assert.equal(anchors.length, last);
          assert.equal(anchors.at(-1), last);
        }
        if (graphic) assert.equal(current.window.document.querySelector("img").dataset.filepath, image);
        if (round) rows.push({full, bytes, cliBytes, host:rendered-start, dom:end-rendered, total:end-start});
        previous = next;
      }
    }
    console.log(burst ? "Save burst" : "Fresh CLI", {launches, renders: 17});
    console.table([true,false].map(full => {
      const samples = rows.filter(row => row.full === full);
      const mid = k => median(samples.map(row=>row[k]));
      return {input:guide?"UserGuide":paragraphs, split, review, pending, restyle, filtered, styled, graphic, method:full?"full":"update", cliBytes:mid("cliBytes"), pageBytes:mid("bytes"),
        cliAndParseMs:mid("host"), pageMs:mid("dom"), combinedMs:mid("total")};
    }));
  } finally {
    processes?.dispose();
    current?.window.close();
    // The CLI holds the document directory as its cwd until it actually exits.
    await Promise.all(exits);
    rmSync(dir,{recursive:true,force:true,maxRetries:3});
  }
}
measure().catch(error => {console.error(error); process.exitCode = 1;});
