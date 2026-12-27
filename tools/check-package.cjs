// Load the actual VSIX entry with a simulated VS Code API, run the real lq
// CLI on a private document, and exercise the bundled nonce-protected script.
// Requires tar.exe on Windows, unzip elsewhere, and the extension dev dependencies.
const assert = require("node:assert/strict");
const { execFileSync } = require("node:child_process");
const { createReadStream, copyFileSync, mkdtempSync, mkdirSync, readFileSync, rmSync, writeFileSync, existsSync } = require("node:fs");
const { tmpdir } = require("node:os");
const { join, resolve } = require("node:path");
const { setTimeout: delay } = require("node:timers/promises");
const { Readable } = require("node:stream");
const { pathToFileURL } = require("node:url");
const Module = require("node:module");
const { JSDOM } = require("../lyx_preview/node_modules/jsdom");
const [vsix, binary] = process.argv.slice(2);
if (!vsix || !binary) throw Error("Usage: node tools/check-package.cjs <local build.vsix> <lq executable>");
function readAsset(name) {
  const windows = process.platform === "win32";
  return execFileSync(windows ? "tar.exe" : "unzip",
    [windows ? "-xOf" : "-p", resolve(vsix), "extension/" + name], { windowsHide: true });
}
function event() {
  const handlers = new Set();
  return {
    listen(handler) { handlers.add(handler); return { dispose() { handlers.delete(handler); } }; },
    fire(value) { for (const handler of handlers) handler(value); },
  };
}
class Uri {
  static file(fsPath) { return new Uri(fsPath); }
  constructor(fsPath) { this.scheme = "file"; this.fsPath = fsPath; }
  toString() { return pathToFileURL(this.fsPath).href; }
}
const stub = { dispose() {} };
const commands = new Map();
let editor, tree;
const settings = { unmanagedLqPath: resolve(binary), lqPath: "" };
const errors = [];
const savedEvent = event(), configuration = event();
const host = {
  EventEmitter: class { event = event().listen; fire() {} },
  TreeItem: class { constructor(label) { this.label = label; } }, ThemeIcon: class {},
  TreeItemCollapsibleState: { None: 0, Collapsed: 1, Expanded: 2 },
  Uri, RelativePattern: class {}, StatusBarAlignment: { Right: 2 }, ProgressLocation: { Notification: 1 },
  commands: { async executeCommand() {}, registerCommand(name, callback) { commands.set(name, callback); return stub; } },
  window: {
    createTreeView(_, options) { tree = options.treeDataProvider; return stub; },
    createStatusBarItem: () => ({ ...stub, show() {}, hide() {} }),
    registerCustomEditorProvider(_, provider) { editor = provider; return stub; },
    onDidChangeActiveTextEditor: event().listen,
    withProgress: (_options, work) => work({ report() {} }),
    showInformationMessage() {}, showErrorMessage(message) { errors.push(message); },
  },
  workspace: {
    workspaceFolders: [], textDocuments: [],
    onDidChangeConfiguration: configuration.listen, onDidSaveTextDocument: savedEvent.listen,
    onDidChangeTextDocument: event().listen,
    getConfiguration: () => ({ get: key => settings[key] }),
    createFileSystemWatcher: () => ({ ...stub, onDidChange() {}, onDidCreate() {}, onDidDelete() {} }),
  },
};
async function until(test, describe) {
  const deadline = Date.now() + 12000;
  while (!test()) {
    if (errors.length || Date.now() > deadline) throw Error(describe() + "\n" + errors.join("\n"));
    await delay(20);
  }
}
async function run() {
  const root = mkdtempSync(join(tmpdir(), "lyx-package-"));
  const closed = event(), received = event();
  const fetch = globalThis.fetch, requests = [];
  const launched = [], live = new Set();
  const processes = require("node:child_process");
  const observed = {...processes, spawn(command, args, options) {
    const child = processes.spawn(command,args,options);
    if (args[0] === "preview") {
      launched.push(options.env.LQ_PREVIEW_SESSION);
      live.add(child);
      child.once("close", () => live.delete(child));
    }
    return child;
  }};
  let extension, dom, asset;
  try {
    if (process.argv.includes("--managed")) {
      // Exercise the actual release packer and the minified updater without
      // fetching or installing anything outside this private workspace.
      asset = require("../lyx_preview/out/lqPlatform").releaseAssetForPlatform();
      assert.ok(asset, "No managed release for this platform");
      const staging = join(root, "release");
      mkdirSync(staging);
      copyFileSync(binary,join(staging,asset));
      require("./prepare-release.cjs").prepareRelease(staging,[asset]);
      settings.unmanagedLqPath = "";
      settings.lqPath = join(root,"managed",process.platform === "win32" ? "lq.exe" : "lq");
      globalThis.fetch = async url => {
        const file = new URL(url).pathname.split("/").at(-1);
        assert.ok(file === "SHA256SUMS" || file === asset + ".br");
        requests.push(file);
        return new Response(Readable.toWeb(createReadStream(join(staging,file))));
      };
    }
    const manifest = JSON.parse(readAsset("package.json"));
    const main = join(root, "extension.js");
    writeFileSync(main, readAsset(manifest.main.replace(/^\.\//, "")));
    const load = Module._load;
    try {
      Module._load = function(request, ...args) {
        if (request === "node:child_process") return observed;
        return request === "vscode" ? host : load.call(this, request, ...args);
      };
      extension = require(main);
    } finally {
      Module._load = load;
    }
    extension.activate({ subscriptions: [] });
    for (const { command } of manifest.contributes.commands) assert.ok(commands.has(command), command);
    const file = join(root, "Παράδειγμα % #.lyx");
    mkdirSync(join(root, ".lq"));
    writeFileSync(join(root, ".lq", "config.json"), JSON.stringify({ refresh: "none" }));
    const image = join(root,"figure # & 1.png");
    copyFileSync(join(__dirname,"../tests/fixtures/Synthetic/live-figure.png"), image);
    let source = [
      "#LyX 2.5", "\\lyxformat 643", "\\begin_document", "\\begin_header",
      "\\textclass article", "\\author 1 \"Alice\"", "\\author 2 \"Bob & Carol\"", "\\end_header",
      "\\begin_body", "\\begin_layout Section", "Heading", "\\end_layout",
      "\\begin_layout Standard", "Sample words", "\\change_inserted 1 1700000000",
      "Edited", "\\change_unchanged", "\\end_layout",
      "\\begin_layout Standard", "\\begin_inset Graphics", "\tfilename figure # & 1.png",
      "\\end_inset", "\\end_layout", "\\begin_layout Standard", "LeftRight", "\\end_layout",
      "\\begin_layout Standard", "Last paragraph", "\\end_layout", "\\end_body", "\\end_document", "",
    ].join("\n");
    writeFileSync(file, source);
    const document = { uri: Uri.file(file), fileName: file, isDirty: false, getText: () => source };
    host.workspace.textDocuments.push(document);
    let mapping = 1;
    const webview = {
      html: "", cspSource: "vscode-webview:", onDidReceiveMessage: received.listen,
      asWebviewUri: uri => ({toString: () => "vscode-webview://assets/" + mapping + "/" + encodeURIComponent(uri.fsPath)}),
      async postMessage(data) {
        if (!dom) return false;
        dom.window.dispatchEvent(new dom.window.MessageEvent("message", { data }));
        return true;
      },
    };
    const panel = { active: true, webview, onDidDispose: closed.listen, onDidChangeViewState: event().listen };
    await editor.resolveCustomTextEditor(document, panel, { isCancellationRequested: false, onCancellationRequested: event().listen });
    await until(() => webview.html.includes("Sample words") || webview.html.includes("banner error"),
      () => "No render from packaged extension.");
    dom = new JSDOM(webview.html, { runScripts: "outside-only" });
    const { window } = dom;
    const doc = window.document;
    assert.equal(doc.querySelector(".banner.error")?.textContent, undefined);
    assert.ok(tree.getChildren().length > 0);
    const messages = [];
    window.acquireVsCodeApi = () => ({ postMessage(message) { messages.push(message); received.fire(message); } });
    const script = doc.querySelector("script");
    assert.ok(script.nonce && doc.querySelector("[http-equiv]").content.includes("'nonce-" + script.nonce + "'"));
    window.addEventListener("error", e => errors.push(e.message));
    window.eval(script.textContent);
    assert.equal(messages[0]?.type, "ready");
    const owner = doc.querySelector("article .standard");
    window.getSelection().selectAllChildren(owner);
    doc.dispatchEvent(new window.Event("selectionchange"));
    assert.match(messages.at(-1)?.selectedText, /Sample words/);
    const path = join(root, "lqsel.json");
    await until(() => existsSync(path), () => "Missing selection file.");
    const saved = () => JSON.parse(readFileSync(path, "utf8"));
    const captured = saved();
    assert.match(captured.selectedText, /Edited/);
    doc.querySelector('input[name="author"]').click();
    assert.ok(doc.querySelector("ins.change-unchecked"));
    assert.deepEqual(launched,[""]);
    assert.equal(live.size,0,"opening a preview left a CLI running");
    const first = webview.html;
    const options = webview.options;
    const assets = options.localResourceRoots.at(-1).fsPath;
    const figure = doc.querySelector("img[data-filepath]");
    assert.equal(figure.getAttribute("src"),webview.asWebviewUri(Uri.file(image)).toString());
    mapping++;
    const revision = doc.body.dataset.page;
    const edited = doc.querySelector("ins.change-unchecked");
    source = source.replace("Edited", "Edited twice <α> & again");
    writeFileSync(file, source);
    savedEvent.fire(document);
    await until(() => doc.body.dataset.page !== revision || webview.html !== first,
      () => "No response to a saved text edit.");
    assert.equal(webview.html === first, true, "replaced the entire page for a tracked text edit");
    assert.equal(webview.options,options,"changing localResourceRoots reloads the VS Code page");
    assert.equal(doc.querySelector("img[data-filepath]"),figure);
    assert.equal(figure.getAttribute("src"),webview.asWebviewUri(Uri.file(image)).toString());
    assert.equal(edited.textContent, "Edited twice <α> & again");
    assert.equal(edited.childElementCount, 0);
    assert.equal(doc.querySelector("ins.change-unchecked"), edited);
    assert.equal(doc.getElementById("lyx-banner")?.classList.contains("pending") ?? false, false);
    await until(() => saved().stale && !Object.hasOwn(saved(),"line"),
      () => "Edited selection owner still resolves as current.");
    assert.equal(saved().diskHash,captured.diskHash);
    assert.equal(saved().selectedText,captured.selectedText);
    // Add a second reviewer to the same paragraph. The panel's explicit
    // author selection stays in force and the new checkbox must work.
    const previous = doc.body.dataset.page;
    source = source.replace("\\change_unchanged", "\\change_deleted 2 1700000001\nRemoved\n\\change_unchanged");
    writeFileSync(file, source);
    savedEvent.fire(document);
    await until(() => doc.body.dataset.page !== previous || webview.html !== first,
      () => "No response when adding another reviewer.");
    assert.equal(webview.html === first,true,"replaced the page after a new tracked change");
    assert.equal(doc.querySelector("img[data-filepath]"),figure);
    assert.equal(doc.querySelector("del.change-unchecked").textContent,"Removed");
    const reviewers = [...doc.querySelectorAll('input[name="author"]')];
    assert.deepEqual(reviewers.map(box => box.value), ["Alice", "Bob & Carol"]);
    reviewers[1].click();
    assert.equal(doc.querySelector("del.change-unchecked"),null);
    assert.ok(doc.querySelector("ins.change-unchecked"));
    if (!process.argv.includes("--legacy")) {
      assert.deepEqual(launched,["","frames-1"],"the saves should share one CLI");
      assert.equal(live.size,1);
      const prior = [...live][0];
      configuration.fire({affectsConfiguration: name => name === "lyx-preview.lyxPath"});
      assert.equal(prior.killed,false);
      const alternate = join(root,process.platform === "win32" ? "another.exe" : "another");
      copyFileSync(binary,alternate);
      settings.unmanagedLqPath = alternate;
      configuration.fire({affectsConfiguration: name => name === "lyx-preview.unmanagedLqPath"});
      assert.equal(prior.killed,true,"left the old executable running after a settings change");
      await until(() => !live.size, () => "Failed to retire the old lq process.");
    }
    // The same visible paragraph and the selection sidecar must follow
    // the suffix even though both the HTML ID and selector have shifted.
    const last = doc.querySelector("article .standard:last-child");
    assert.equal(last.textContent,"Last paragraph");
    // Simulate clicking back into the document. Programmatic selection
    // alone leaves focus in the author menu in jsdom.
    reviewers[1].blur();
    window.getSelection().selectAllChildren(last);
    doc.dispatchEvent(new window.Event("selectionchange"));
    assert.equal(messages.at(-1)?.selectedText,last.textContent, JSON.stringify(messages.slice(-3)));
    await until(() => saved().selectedText === last.textContent, () => "Missing last paragraph selection. " + JSON.stringify(saved()));
    const prior = saved();
    const oldId = last.id;
    const beforeSplit = doc.body.dataset.page;
    source = source.replace("LeftRight", "Left\n\\end_layout\n\\begin_layout Standard\nRight");
    writeFileSync(file, source);
    savedEvent.fire(document);
    await until(() => doc.body.dataset.page !== beforeSplit || webview.html !== first,
      () => "No response when splitting the paragraph.");
    assert.equal(webview.html === first,true,"replaced the page after a paragraph split");
    assert.equal(last.isConnected,true);
    assert.notEqual(last.id,oldId);
    const compact = last.closest("article").dataset.lqDom === "owners-1";
    if (!process.argv.includes("--legacy")) assert.ok(compact,"the bundle did not request compact owners");
    assert.equal(last.dataset.ref,compact ? undefined : last.id);
    await until(() => !saved().stale && saved().diskHash !== prior.diskHash, () => "Stale selection after split.");
    const fresh = saved();
    assert.notEqual(fresh.selector,prior.selector);
    assert.equal(fresh.selectedText,prior.selectedText);
    const read = JSON.parse(execFileSync(resolve(binary),["read",file,fresh.selector,"--text-only"],
      { encoding:"utf8", windowsHide:true }));
    assert.ok(read.text.trimEnd().endsWith(fresh.selectedText), "Saved selector points to a different paragraph.");
    // A changed layout requires a new document and a new script nonce.
    source = source.replace("layout Standard", "layout Section");
    writeFileSync(file, source);
    savedEvent.fire(document);
    await until(() => webview.html !== first, () => "No full paint after a change to the layout.");
    assert.ok(webview.html.includes("Edited twice &lt;α&gt; &amp; again"));
    assert.ok(!webview.html.includes(script.nonce));
    assert.deepEqual(errors, []);
    if (asset) {
      assert.deepEqual(requests,["SHA256SUMS",asset+".br"]);
      assert.ok(readFileSync(settings.lqPath).equals(readFileSync(binary)));
      console.log("Verified managed install of",asset,"from a local compressed release.");
    }
    if (!process.argv.includes("--legacy")) {
      assert.deepEqual(launched,["","frames-1","frames-1"]);
      assert.equal(live.size,1);
      assert.equal([...live][0].spawnfile,settings.unmanagedLqPath);
    }
    closed.fire();
    await until(() => !live.size, () => "lq outlived the closed panel.");
    await until(() => !existsSync(path), () => "Selection outlived closed panel.");
    await until(() => !existsSync(assets), () => "Preview files outlived closed panel.");
    console.log("Verified packaged activation, commands, CLI render, outline, nonce, selection, author filters, text, paragraph and image updates, selection after a split, full repaint and close.");
  } finally {
    closed.fire();
    await extension?.deactivate();
    dom?.window.close();
    globalThis.fetch = fetch;
    rmSync(root, { recursive: true, force: true, maxRetries: 3 });
  }
}
void run().catch(error => { console.error(error); process.exitCode = 1; });
