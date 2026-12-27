// From a completed disk write to a render ready for the panels. VS Code
// supplies notifications in production. Only those events and executable
// discovery are simulated here. The extension runs the real CLI.
const assert = require("node:assert/strict");
const {mkdtempSync, mkdirSync, rmSync, writeFileSync} = require("node:fs");
const {spawn} = require("node:child_process");
const Module = require("node:module");
const {join, resolve} = require("node:path");
const {setTimeout: pause} = require("node:timers/promises");

if (!process.argv[2] || !process.argv[3]) {
  throw Error("Usage: node tools/measure-reload.cjs path/to/lq [path/to/previous/out] lyx_preview/out");
}
const binary = resolve(process.argv[2]);

function channel() {
  let handler;
  return {
    listen(cb) { handler = cb; return {dispose() { handler = undefined; }}; },
    fire(e) { handler?.(e); },
  };
}

async function measure(out, count) {
  const saved = channel(), reloaded = channel(), disk = channel();
  const api = {
    Uri: {file: fsPath => ({fsPath})}, RelativePattern: class {},
    workspace: {
      onDidChangeTextDocument: reloaded.listen,
      onDidSaveTextDocument: saved.listen,
      getConfiguration: () => ({get() {}}),
      createFileSystemWatcher: () => ({
        onDidChange:disk.listen, onDidCreate:channel().listen, onDidDelete:channel().listen, dispose() {},
      }),
    },
  };
  const exits = [];
  function launch(...args) {
    const child = spawn(...args);
    exits.push(new Promise(done => child.once("close", done)));
    return child;
  }
  const runner = require(resolve(out,"lqRunner"));
  const originalLoad = Module._load;
  let PreviewDocument;
  try {
    Module._load = function(name, ...args) {
      if (name === "vscode") return api;
      if (name === "./lqRunner") return {
        runLivePreview: (exe, path, ms, options) => runner.runLivePreview(exe, path, ms, {...options, spawnFn:launch}),
      };
      if (name === "./lqClient") return {ensureCompanionLq: async () => {}, discoverLqBinary: () => binary};
      return originalLoad.call(this, name, ...args);
    };
    const entry = require.resolve(resolve(out, "previewDocument"));
    delete require.cache[entry];
    ({PreviewDocument} = require(entry));
  } finally {
    Module._load = originalLoad;
  }
  const {LiveSelectionStore} = require(resolve(out, "liveSelection"));
  const dir = mkdtempSync(resolve(__dirname, "../target/reload-"));
  const file = join(dir, "sample.lyx");
  let subscription;
  try {
    mkdirSync(join(dir, ".lq"));
    const document = {uri:api.Uri.file(file), isDirty:false};
    const preview = new PreviewDocument(document, new LiveSelectionStore());
    const paragraph = text => "\\begin_layout Standard\n" + text + "\n\\end_layout\n";
    const head = "#LyX\n\\lyxformat 643\n\\begin_document\n\\begin_header\n\\textclass article\n" +
      "\\end_header\n\\begin_body\n" + paragraph("An ordinary paragraph in a saved file.").repeat(count - 1);
    const times = [];
    let renders = 0, complete;
    for (let n = 0; n <= 9; ++n) {
      const value = "Latest revision " + n;
      writeFileSync(file, head + paragraph(value) + "\\end_body\n\\end_document\n");
      const start = performance.now();
      await new Promise((resolve, reject) => {
        const timeout = setTimeout(() => reject(Error("No render after reload")), 5000);
        complete = (event) => {
          if (event === "failed") { clearTimeout(timeout); reject(Error(preview.error)); }
          if (event === "rendered") {
            ++renders;
            clearTimeout(timeout);
            resolve();
          }
        };
        if (!n) {
          subscription = preview.attach(event => complete(event), () => true);
          return;
        }
        // Flip the order of clean editor and file watcher notifications.
        if (n % 2) disk.fire(document.uri);
        reloaded.fire({document, contentChanges:[{text:value}]});
        if (!(n % 2)) disk.fire(document.uri);
      });
      if (n > 2) times.push(performance.now() - start);
      assert.ok(preview.session.lastValid.html.includes(value));
      await pause(20);
    }
    await pause(200);
    assert.equal(renders, 10);
    return {out, paragraphs:count, renders, launches: exits.length, reloadMs:+times.sort((a,b) => a-b)[3].toFixed(2)};
  } finally {
    subscription?.dispose();
    // A stopped child briefly retains the document directory on Windows.
    await Promise.all(exits);
    rmSync(dir, {recursive:true, force:true, maxRetries:10});
  }
}

(async () => {
  const rows = [];
  for (const count of [10,5000]) {
    for (const path of process.argv.slice(3)) rows.push(await measure(path, count));
  }
  console.table(rows);
})().catch(err => { console.error(err); process.exitCode = 1; });
