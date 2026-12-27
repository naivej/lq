// node --expose-gc tools/measure-tokens.cjs [--paragraphs=N] path/to/out=path/to/lq [...]
//
// Actual extension runner with an isolated working directory and local files.
// Capture byte counts on the same stdout stream the adapter consumes.
const { spawn } = require("node:child_process");
const fs = require("node:fs");
const path = require("node:path");
const assert = require("node:assert/strict");
const median = times => Number(times.sort((a, b) => a - b)[times.length >> 1].toFixed(3));
const args = process.argv.slice(2);
const sizes = args.filter(arg => arg.startsWith("--paragraphs=")).map(arg => Number(arg.slice(13)));
const builds = args.filter(arg => !arg.startsWith("--paragraphs="));
assert.ok(sizes.every(n => Number.isSafeInteger(n) && n > 0), "Pass a positive paragraph count");
assert.ok(global.gc && builds.length, "Pass --expose-gc and at least one compiled directory and binary pair");

async function measure(build, file) {
  const [dir, binary] = build.split("=");
  const { runLivePreview } = require(path.resolve(dir, "lqRunner.js"));
  const { resolveSelection } = require(path.resolve(dir, "liveSelection.js"));
  const cwd = path.dirname(file);
  const ctx = {file, mode: "tracked", stale: false, diskHash: "sample", capturedAt: "now"};
  let bytes = 0;
  const spawnFn = (cmd, args, options) => {
    const child = spawn(cmd, args, {
      ...options, env: { ...options.env, HOME: cwd, USERPROFILE: cwd },
    });
    child.stdout.on("data", chunk => { bytes += Buffer.byteLength(chunk); });
    return child;
  };
  // Older builds use positional parameters after timeoutMs.
  const refresh = () => runLivePreview.length > 3
    ? runLivePreview(path.resolve(binary), file, 30000, undefined, undefined, undefined, spawnFn, cwd)
    : runLivePreview(path.resolve(binary), file, 30000, {spawnFn, assetDir: cwd});
  await refresh();
  const times = [], lookups = [], focus = [], heap = [];
  let count;
  for (let n = 0; n < 7; n++) {
    // Let the previous child streams and completed promise leave the turn.
    await new Promise(setImmediate);
    global.gc();
    const base = process.memoryUsage().heapUsed;
    bytes = 0;
    const start = performance.now();
    let render = await refresh();
    times.push(performance.now() - start);
    await new Promise(setImmediate);
    global.gc();
    const used = process.memoryUsage().heapUsed;
    // Count the token index's typed arrays separately. Process-wide
    // arrayBuffers includes unrelated, retired child-process pipe buffers.
    const indexBytes = Array.isArray(render.tokens) ? 0 : Object.values(render.tokens)
      .reduce((sum, field) => sum + (ArrayBuffer.isView(field) ? field.byteLength : 0), 0);
    heap.push((used - base + indexBytes) / 1048576);
    count = render.tokens.length;
    const { id } = render.tokens.at(-1);
    const t = performance.now();
    let record;
    for (let i = 0; i < 100; i++) record = resolveSelection(render.tokens, id, "end", false, ctx);
    lookups.push(performance.now() - t);
    assert.ok(record?.selector);
    if (render.changes.length) {
      const anchor = "change-" + render.changes.length;
      const started = performance.now();
      let change;
      for (let i = 0; i < 100; i++) change = Array.isArray(render.changes)
        ? render.changes.find(c => c.anchorId === anchor) : render.changes.get(anchor);
      focus.push(performance.now() - started);
      assert.equal(change.anchorId, anchor);
    }
    render = undefined;
  }
  return {build, file: path.basename(file), count, bytes, refreshMs: median(times),
    retainedMiB: median(heap), last100Ms: median(lookups), focus100Ms: focus.length ? median(focus) : undefined};
}

async function main() {
  const root = fs.mkdtempSync(path.resolve(__dirname, "../target/token-"));
  try {
    fs.mkdirSync(path.join(root, ".lq"));
    fs.writeFileSync(path.join(root, ".lq/config.json"), '{"sourceLines":true}');
    const create = (name, body) => {
      const file = path.join(root, name);
      fs.writeFileSync(file, "#LyX\n\\lyxformat 643\n\\begin_document\n\\begin_header\n" +
        "\\textclass article\n\\end_header\n\\begin_body\n" + body + "\\end_body\n\\end_document\n");
      return file;
    };
    const paragraph = "\\begin_layout Standard\nAn ordinary paragraph.\n\\end_layout\n";
    const include = "\\begin_layout Standard\n\\begin_inset CommandInset include\n" +
      "LatexCommand input\nfilename \"shared.lyx\"\n\\end_inset\n\\end_layout\n";
    create("shared.lyx", paragraph.repeat(150));
    const tracked = "\\begin_layout Standard\n" + Array.from({length:20000}, (_, i) =>
      "\\change_" + (i % 3 ? "inserted" : "deleted") + " " + (i % 40) + " " + (1700000000+i) +
      "\nold\n\\change_unchanged\n.\n").join("") + "\\end_layout\n";
    // An owner can have a varying rank in the middle of its selector.
    const foot = "\\begin_layout Standard\nBefore\n\\begin_inset Foot\nstatus open\n\n" +
      "\\begin_layout Plain Layout\nNote\n\\end_layout\n\\end_inset\nAfter\n\\end_layout\n";
    const column = '<column alignment="left">\n';
    const cell = '<cell alignment="left">\n\\begin_inset Text\n' +
      "\\begin_layout Plain Layout\nItem\n\\end_layout\n\\end_inset\n</cell>\n";
    const table = "\\begin_layout Standard\n\\begin_inset Tabular\n" +
      '<lyxtabular version="3" rows="1024" columns="8">\n<features>\n' +
      column.repeat(8) + ("<row>\n" + cell.repeat(8) + "</row>\n").repeat(1024) +
      "</lyxtabular>\n\\end_inset\n\\end_layout\n";
    const rows = [];
    const files = sizes.length
      ? sizes.map(n => create(n + "-paragraphs.lyx", paragraph.repeat(n)))
      : [create("paragraphs.lyx", paragraph.repeat(20000)), create("master.lyx", include.repeat(80)),
        create("changes.lyx", tracked), create("notes.lyx", foot.repeat(8000)), create("table.lyx", table)];
    for (const file of files) {
      for (const build of builds) {
        try {
          rows.push(await measure(build, file));
        } catch (error) {
          // A requested size can cross the adapter's real guard. Do not
          // relax the limit or report partial bytes as a successful render.
          if (!sizes.length || error.code !== "OUTPUT_LIMIT") throw error;
          rows.push({build, file: path.basename(file), count: error.code});
        }
      }
    }
    console.table(rows);
  } finally {
    fs.rmSync(root, {recursive: true, force: true, maxRetries: 3});
  }
}
main().catch(e => { console.error(e); process.exitCode = 1; });
