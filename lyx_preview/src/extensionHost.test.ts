import assert from "node:assert/strict";
import fc from "fast-check";
import { createHash } from "node:crypto";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { tmpdir } from "node:os";
import { setTimeout as delay } from "node:timers/promises";
import { afterEach, describe, it } from "node:test";
import type * as vscode from "vscode";
import type { LiveRender } from "./previewSession";
import { LyxOpener, type LyxOpenDeps } from "./lyxOpen";
import * as liveSelection from "./liveSelection";
import { getCachedOutline } from "./outlineProvider";
import { normalizeFsPath } from "./fsPath";

// Exercise the real activation/provider/command code, with only host and process I/O replaced.
function event() {
  const listeners = new Set<(value: any) => void>();
  return {
    listen(callback: (value: any) => void, _this?: unknown, disposables?: any[]) {
      listeners.add(callback);
      const disposable = { dispose: () => { listeners.delete(callback); } };
      disposables?.push(disposable);
      return disposable;
    },
    fire(value: any) { for (const callback of [...listeners]) callback(value); },
  };
}

class Uri {
  constructor(public scheme: string, public fsPath: string) {}
  static file(path: string) { return new Uri("file", path); }
  toString() { return `${this.scheme}://${this.fsPath}`; }
}
class TextInput { constructor(public uri: Uri) {} }
class CustomInput { constructor(public uri: Uri, public viewType: string) {} }
const A = join(tmpdir(), "lq-host-a.lyx"), B = join(tmpdir(), "lq-host-b.lyx");
const commands = new Map<string, (...args: any[]) => any>();
const executed: any[][] = [], opened: string[] = [], rendered: string[] = [], launched: string[] = [], persisted: string[] = [], errors: string[] = [];
const selectionWrites: { file: string; record: liveSelection.LiveSelectionRecord | undefined }[] = [];
const diskChanged = event();
let pattern: string | undefined;
const savedEvent = event(), changedEvent = event(), configEvent = event(), editorEvent = event();
const docs: any[] = [], panels: any[] = [];
const treeReveals: any[][] = [];
let outlineProvider: vscode.TreeDataProvider<vscode.TreeItem>;
let provider: vscode.CustomTextEditorProvider;
let providerOptions: any;
let pending: ((file: string, assetDir: string | undefined, previous?: string, checks?: string) => Promise<LiveRender>) | undefined;
const context = { subscriptions: [] as any[] };
const windowHost: any = {
  activeTextEditor: undefined,
  visibleTextEditors: [],
  tabGroups: { activeTabGroup: { activeTab: undefined } },
  registerCustomEditorProvider(_view: string, p: vscode.CustomTextEditorProvider, options: any) {
    provider = p; providerOptions = options; return { dispose() {} };
  },
  createTreeView: (_id: string, options: vscode.TreeViewOptions<vscode.TreeItem>) => {
    outlineProvider = options.treeDataProvider;
    return { dispose() {}, reveal: async (...args: any[]) => { treeReveals.push(args); } };
  },
  createStatusBarItem: () => ({ show() {}, hide() {}, dispose() {} }),
  showWarningMessage: async (s: string) => { errors.push(s); },
  showErrorMessage: async (s: string) => { errors.push(s); },
  showOpenDialog: async () => undefined,
  showQuickPick: async () => undefined,
  onDidChangeActiveTextEditor: editorEvent.listen,
};
const env = { uiKind: 1, remoteName: undefined as string | undefined };
let createdRows = 0;
const fakeVscode = {
  EventEmitter: class { private changed = event(); event = this.changed.listen; fire(value: any) { this.changed.fire(value); } },
  TreeItem: class { constructor(public label: string, public collapsibleState: number) { ++createdRows; } },
  TreeItemCollapsibleState: { None: 0, Collapsed: 1, Expanded: 2 },
  ThemeIcon: class { constructor(public id: string) {} },
  Uri, TabInputText: TextInput, TabInputCustom: CustomInput,
  ViewColumn: { Active: -1 }, TextEditorRevealType: { InCenterIfOutsideViewport: 2 },
  UIKind: { Desktop: 1 }, ConfigurationTarget: { Global: 1 }, StatusBarAlignment: { Right: 2 },
  RelativePattern: class { constructor(_base: any, name: string) { pattern = name; } },
  window: windowHost, env,
  commands: {
    registerCommand(name: string, callback: (...args: any[]) => any) { commands.set(name, callback); return { dispose() {} }; },
    executeCommand: async (...args: any[]) => { executed.push(args); },
  },
  workspace: {
    textDocuments: docs, workspaceFolders: [],
    getConfiguration: () => ({ get: () => undefined, update: async () => {} }),
    openTextDocument: async (uri: Uri) => { opened.push(uri.fsPath); return docs.find((d) => d.uri.fsPath === uri.fsPath); },
    onDidSaveTextDocument: savedEvent.listen, onDidChangeTextDocument: changedEvent.listen, onDidChangeConfiguration: configEvent.listen,
    createFileSystemWatcher: () => ({ onDidChange: diskChanged.listen, onDidCreate: event().listen, onDidDelete: event().listen, dispose() {} }),
  },
};

function render(file: string): LiveRender {
  return {
    contract: "lyx-preview/live-1", projection: "live", html: '<article class="lyx-live">Hello</article>',
    source: { path: file, hashAlgorithm: "sha256", hashInput: "raw-file-bytes", diskHash: "a".repeat(64), lineEnding: "lf", lineCount: 2, fresh: true },
    capabilities: { review: false, mapping: true, outline: true, editing: false, sourceReveal: false },
    outline: [], changes: [], tokens: [], diagnostics: [], navigate: { figures: [], tables: [], equations: [], labels: [], listings: [], algorithms: [] },
  };
}

const Module = require("node:module") as { _load(request: string, parent: any, isMain: boolean): any };
const originalLoad = Module._load;
let extension: typeof import("./extension");
try {
  Module._load = (request, parent, isMain) => {
    if (request === "vscode") return fakeVscode;
    if (request === "./lqClient") return { ensureCompanionLq: async () => {}, discoverLqBinary: () => "fake-lq" };
    if (request === "./lqRunner") return { runLivePreview: async (
      _exe: string, file: string, _timeout: number, options: import("./lqRunner").RunOptions,
    ) => {
      rendered.push(file);
      return pending ? pending(file, options.assetDir, options.previousAssets, options.previous?.rasterChecks) : render(file);
    } };
    if (request === "./liveSelection") return { ...liveSelection, LiveSelectionPersister: class {
      persist(file: string, record: liveSelection.LiveSelectionRecord | undefined) {
        persisted.push(file);
        selectionWrites.push({ file, record });
      }
    } };
    if (request === "./lyxOpen") return { LyxOpener: class extends LyxOpener {
      constructor(deps: LyxOpenDeps) { super({ ...deps, discover: () => join(tmpdir(), "LyX.exe"), isExecutable: () => true, launch: async (_exe, file) => { launched.push(file); } }); }
    } };
    return originalLoad(request, parent, isMain);
  };
  extension = require("./extension");
} finally { Module._load = originalLoad; }
extension.activate(context as vscode.ExtensionContext);

function document(file: string, dirty = false) {
  const doc = { uri: Uri.file(file), fileName: file, isDirty: dirty, getText: () => "Hello", save: async () => { doc.isDirty = false; savedEvent.fire(doc); return true; } };
  docs.push(doc);
  return doc;
}

function panel(active = false) {
  const disposed = event(), state = event(), message = event();
  const p: any = {
    active, title: "", onDidDispose: disposed.listen, onDidChangeViewState: state.listen,
    dispose() { disposed.fire(undefined); },
    activate() {
      for (const other of panels) { if (other.active) { other.active = false; other.state.fire({ webviewPanel: other }); } }
      p.active = true; state.fire({ webviewPanel: p });
    }, state,
    page: () => / data-page="([^"]+)"/.exec(p.webview.html)?.[1],
    message: { fire(msg: object) { message.fire({page: p.page(), ...msg}); } },
    webview: { options: undefined, html: "", cspSource: "vscode-webview:", onDidReceiveMessage: message.listen, messages: [] as any[],
      postMessage: async (msg: any) => { p.webview.messages.push(msg); return true; }, asWebviewUri: (uri: Uri) => uri,
    },
  };
  panels.push(p);
  return p;
}
const token = { isCancellationRequested: false, onCancellationRequested: event().listen };
async function resolve(doc: any, p: any, canceled = false) {
  await provider.resolveCustomTextEditor(doc, p, { ...token, isCancellationRequested: canceled } as vscode.CancellationToken);
  await new Promise<void>((done) => setImmediate(done));
}

async function waitUntilRemoved(dir: string): Promise<void> {
  const deadline = Date.now() + 2000;
  while (existsSync(dir) && Date.now() < deadline) await delay(20);
  assert.ok(!existsSync(dir), `Preview asset directory still exists: ${dir}`);
}

afterEach(() => {
  for (const p of panels) p.dispose();
  panels.length = 0; docs.length = 0;
  for (const calls of [executed, opened, rendered, launched, persisted, errors, selectionWrites, treeReveals]) calls.length = 0;
  pending = undefined; env.remoteName = undefined; env.uiKind = 1;
  windowHost.tabGroups.activeTabGroup.activeTab = undefined; windowHost.activeTextEditor = undefined;
  windowHost.visibleTextEditors = [];
  configEvent.fire({ affectsConfiguration: () => true });
});

describe("native Preview provider and commands", () => {
  it("reuses complete, empty and older renders while the editor and Preview trade focus", async () => {
    await fc.assert(fc.asyncProperty(
      fc.constantFrom("complete", "empty", "legacy"),
      fc.array(fc.boolean(), { minLength: 2, maxLength: 20 }),
      async (mode, focus) => {
        const doc = document(A), p = panel(true);
        let reads = 0;
        doc.getText = () => {
          reads++;
          return "intro\n\\begin_layout Section\nOnly heading\n\\end_layout";
        };
        pending = async file => ({
          ...render(file),
          outline: mode === "empty" ? [] : [{
            text: "Only heading", id: "sec-1", number: "1", level: 1,
            line: mode === "legacy" ? undefined : 1,
          }],
        });
        try {
          await resolve(doc, p);
          for (const preview of [true, false, ...focus]) {
            if (preview) p.activate();
            else editorEvent.fire({ document: doc });
            const roots = await outlineProvider.getChildren();
            assert.equal(roots!.length, mode === "empty" ? 0 : 1);
            if (mode !== "empty") assert.equal(getCachedOutline(A)![0].line, 1);
          }
          assert.equal(reads, mode === "legacy" ? 1 : 0);
        } finally {
          p.dispose();
          docs.pop();
          panels.pop();
        }
      },
    ), { numRuns: 18 });
  });

  it("rescans unrendered source only on a new buffer or a new version", () => {
    fc.assert(fc.property(fc.array(fc.boolean(), { minLength: 3, maxLength: 40 }), edits => {
      let reads = 0, expected = 0;
      for (let reopen = 0; reopen < 2; reopen++) {
        const doc = {
          uri: Uri.file(B), fileName: B, version: 1,
          getText() {
            reads++;
            return "\\begin_layout Section\nDraft " + this.version + "\n\\end_layout";
          },
        };
        expected++;
        editorEvent.fire({ document: doc });
        for (const changed of [false, ...edits]) {
          if (changed) { doc.version++; expected++; }
          editorEvent.fire({ document: doc });
          assert.equal(reads, expected);
        }
      }
    }));
  });

  it("names changed paragraph breaks in Changes and keeps the existing anchors", async () => {
    pending = async file => ({
      ...render(file),
      changes: [
        { ordinal: 1, type: "inserted", author: "Alice", ts: "0", anchorId: "change-1", snippet: "", paragraph_break: true },
        { ordinal: 2, type: "deleted", author: "Alice", ts: "0", anchorId: "change-2", snippet: "Gone", paragraph_break: true },
        { ordinal: 3, type: "inserted", author: "Alice", ts: "0", anchorId: "change-3", snippet: "Added" },
      ],
    });
    await resolve(document(A), panel(true));
    const changes = (await outlineProvider.getChildren())!.find(item => item.label === "Changes");
    assert.ok(changes);
    const [author] = (await outlineProvider.getChildren(changes))!;
    assert.equal(author!.label, "Alice (3)");
    const rows = (await outlineProvider.getChildren(author))!;
    assert.deepEqual(rows.map(row => row.label), ["1 Inserted — ¶", "2 Deleted — Gone ¶", "3 Inserted — Added"]);
    assert.match(String(rows[0]!.description), /^Alice\b/);
    assert.match(rows[0]!.accessibilityInformation!.label, /Inserted paragraph break/);
    assert.match(rows[1]!.accessibilityInformation!.label, /Deleted paragraph break/);
    assert.deepEqual(rows[0]!.command?.arguments, ["change-1"]);
  });

  it("reveals and expands the clicked document's Listings group and preserves its caption target", async () => {
    pending = async file => {
      const result = render(file);
      result.navigate.listings = [{ kind: "listing", id: "listing-101", number: "1", text: "Gauge", line: 126 }];
      return result;
    };
    const p = panel(true);
    await resolve(document(A), p);
    p.message.fire({ type: "openOutlineGroup", group: "listings" });
    const [group, options] = treeReveals[0]!;
    assert.deepEqual(options, { focus: true, select: true, expand: 1 });
    assert.ok((await outlineProvider.getChildren())!.includes(group));
    const [caption] = (await outlineProvider.getChildren(group))!;
    assert.equal(group.label, "Listings");
    assert.equal(caption!.description, undefined);
    assert.equal(await outlineProvider.getParent!(caption!), group);
    assert.deepEqual(caption!.command?.arguments, ["listing-101", 126]);
  });
  it("reuses saved editor lines without loading the buffer, including nested figures", async () => {
    await fc.assert(fc.asyncProperty(fc.uniqueArray(fc.integer({ min: 0, max: 100000 }), { minLength: 2, maxLength: 20 }), async lines => {
      const doc = document(A), p = panel(true);
      let reads = 0;
      doc.getText = () => { reads++; return "Wrong title"; };
      pending = async file => {
        const result = render(file);
        result.outline = lines.map((line, i) => ({ level: 1, id: "s-" + i, number: "", text: "Duplicate", line }));
        const child = { kind: "figure", number: "a", id: "sub", text: "Same", line: lines[1] };
        result.navigate.figures = [{ kind: "figure", number: "1", id: "parent", text: "Same", line: lines[0], children: [child] }];
        return result;
      };
      await resolve(doc, p);
      p.activate();
      const [toc, figures] = (await outlineProvider.getChildren())!;
      const rows = (await outlineProvider.getChildren(toc))!;
      assert.deepEqual(rows.map(row => [row.label, row.description, row.id, row.command?.arguments]),
        lines.map((line, i) => ["Duplicate", undefined, "h:s-" + i, ["s-" + i, line]]));
      const [figure] = (await outlineProvider.getChildren(figures))!;
      const [child] = (await outlineProvider.getChildren(figure))!;
      assert.equal(figure!.description, undefined);
      assert.equal(child!.description, undefined);
      assert.deepEqual(child!.command?.arguments, ["sub", lines[1]]);
      assert.equal(reads, 0);
      p.dispose();
    }), { numRuns: 16 });
  });

  it("uses the supplied panel/document and preserves an initial dirty banner", async () => {
    const doc = document(A, true), p = panel(true);
    await resolve(doc, p);
    assert.equal(providerOptions.webviewOptions.retainContextWhenHidden, true);
    assert.equal(providerOptions.webviewOptions.enableFindWidget, true);
    assert.equal(p.webview.options.enableScripts, true);
    assert.ok(p.webview.options.localResourceRoots.some((uri: Uri) => uri.fsPath === tmpdir()));
    assert.match(p.webview.html, /Unsaved edits/);
    assert.deepEqual(rendered, [normalizeFsPath(A)]);
  });

  it("does not initialize a canceled editor", async () => {
    const p = panel();
    await resolve(document(A), p, true);
    assert.equal(p.webview.html, "");
    assert.deepEqual(rendered, []);
  });

  it("does not run lq for a virtual document", async () => {
    const doc = document(A), p = panel(true);
    doc.uri = new Uri("git", A);
    await resolve(doc, p);
    assert.match(p.webview.html, /Save this document as a .lyx file on disk/);
    assert.deepEqual(rendered, []);

    await commands.get("lyx-preview.open")!(doc.uri);
    assert.deepEqual(executed, []);
    assert.match(errors[0], /file on disk/);
  });

  it("uses the original graphics filename when requesting a webview URI", async () => {
    const file = join(tmpdir(), "author's &quot; %26 # (é).png");
    const encoded = file.replace("'", "&#39;").replace("&quot;", "&amp;quot;");
    pending = async path => ({
      ...render(path),
      html: `<article class="lyx-live"><img data-filepath="${encoded}" src="wrong"></article>`,
    });
    const p = panel(true);
    const requested: string[] = [];
    p.webview.asWebviewUri = (uri: Uri) => {
      requested.push(uri.fsPath);
      return new Uri("https", "mapped/image%20%2526.png?a=1&b=2");
    };
    await resolve(document(A), p);
    assert.deepEqual(requested, [file]);
    assert.ok(p.webview.html.includes('src="https://mapped/image%20%2526.png?a=1&amp;b=2"'));
  });

  it("keeps displayed rasters through failed and concurrent renders, then retires them on replacement or close", async () => {
    const dirs: string[] = [];
    const sources: (string | undefined)[] = [];
    const checkHistory: (string | undefined)[] = [];
    pending = async (file, dir, previous, checks) => {
      checkHistory.push(checks);
      sources.push(previous);
      if (!dir) throw new Error("missing preview asset directory");
      dirs.push(dir);
      const asset = join(dir, "converted.png");
      writeFileSync(asset, "rendered asset");
      if (dirs.length === 3) throw new Error("render failed");
      return { ...render(file), rasterChecks: String(dirs.length).repeat(64), html: `<img data-filepath="${asset}">` };
    };
    const doc = document(A), first = panel(true), second = panel();
    await resolve(doc, first);
    await resolve(document(B), second);
    assert.equal(dirs.length, 2);
    assert.notEqual(dirname(dirs[0]), dirname(dirs[1]));

    const asset = join(dirs[0], "converted.png");
    const hasRoot = (p: ReturnType<typeof panel>, dir: string) =>
      p.webview.options.localResourceRoots.some((uri: Uri) => uri.fsPath === dir);
    assert.ok(hasRoot(first, dirname(dirs[0])));
    assert.ok(hasRoot(second, dirname(dirs[1])));
    assert.ok(!hasRoot(first, dirname(dirs[1])));
    const options = first.webview.options;
    assert.ok(first.webview.html.includes(asset));

    await doc.save();
    await new Promise<void>(done => setImmediate(done));
    assert.match(first.webview.html, /render failed/);
    assert.ok(first.webview.html.includes(asset));
    assert.ok(existsSync(asset));
    await waitUntilRemoved(dirs[2]);

    await doc.save();
    await new Promise<void>(done => setImmediate(done));
    assert.equal(first.webview.options, options);
    assert.deepEqual(sources, [undefined, undefined, dirs[0], dirs[0]]);
    assert.deepEqual(checkHistory, [undefined, undefined, "1".repeat(64), "1".repeat(64)]);
    assert.equal(dirname(dirs[3]),dirname(dirs[0]));
    assert.notEqual(dirs[3],dirs[0]);
    assert.ok(hasRoot(first, dirname(dirs[3])));
    assert.ok(!hasRoot(first, dirs[0]));
    assert.ok(first.webview.html.includes(join(dirs[3], "converted.png")));
    await waitUntilRemoved(dirs[0]);
    assert.ok(existsSync(dirs[1]));

    first.dispose();
    await waitUntilRemoved(dirname(dirs[3]));
    assert.ok(existsSync(dirs[1]));
    second.dispose();
    await waitUntilRemoved(dirname(dirs[1]));
  });

  it("remaps graphics through each split's own webview URI before retiring old rasters", async () => {
    await fc.assert(fc.asyncProperty(fc.integer({min:1,max:3}), fc.boolean(), async (count,converted) => {
      const doc = document(A);
      const paths:string[] = [], dirs:string[] = [];
      const views = Array.from({length:count}, (_, i) => panel(!i));
      pending = async (file,dir) => {
        assert.ok(dir);
        dirs.push(dir);
        const path = join(converted ? dir : tmpdir(),"art %26 # &quot; é.png");
        if (converted) writeFileSync(path, "fixture");
        paths.push(path);
        return {...render(file), html:`<article class="lyx-live"><img src="file://render" data-filepath="${path.replace("&","&amp;")}" id="tok-1" data-ref="tok-1" alt="art"><div id="tok-2" data-ref="tok-2">Save ${dirs.length}</div></article>`};
      };
      try {
        for (const [i,view] of views.entries()) {
          view.webview.asWebviewUri = (uri:Uri) => new Uri("https","local-"+i+"/"+encodeURIComponent(uri.fsPath));
          await resolve(doc,view);
          view.message.fire({type:"ready"});
        }
        const options = views.map(v => v.webview.options);
        await doc.save();
        await new Promise<void>(done=>setImmediate(done));
        assert.equal(dirs.length,2);
        for (const [i,view] of views.entries()) {
          const message = view.webview.messages.at(-1);
          assert.equal(message.type,"refreshText");
          const image = message.edits.find((edit:any)=>edit.image);
          assert.equal(image.id,"tok-1");
          assert.equal(image.before,paths[0]);
          assert.equal(image.after,paths[1]);
          assert.equal(image.src,"https://local-"+i+"/"+encodeURIComponent(paths[1]));
          assert.equal(view.webview.options, options[i]);
          assert.ok(view.webview.options.localResourceRoots.some((root:Uri)=>root.fsPath===dirname(dirs[1])));
          view.message.fire({type:"ready",page:message.page});
        }
        await waitUntilRemoved(dirs[0]);
        if (converted) assert.ok(existsSync(paths[1]));
      } finally { for (const view of views) view.dispose(); }
    }),{numRuns:8});
  });

  it("keeps the current page and matching outline when a refresh fails, and marks the saved selection stale", async () => {
    const tick = () => new Promise<void>(done => setImmediate(done));
    await fc.assert(fc.asyncProperty(fc.integer({min:1, max:5}), fc.integer({min:1, max:4}), async (splits, failures) => {
      let scans = 0, revision = 1;
      const doc = document(A);
      doc.getText = () => { scans++; return "Other heading"; };
      const current = async (path: string) => ({
        ...render(path),
        html: '<article>Revision '+revision+'<div class="standard" id="tok-1" data-ref="tok-1">chosen old page</div></article>',
        outline:[{number:"1", level:1, text:"Selected", id:"chosen", line:17}],
        tokens:[{id:"tok-1", bundle:{selector:"layout[Standard]:nth-match(1)", line:18}}],
      });
      pending = current;
      const views = Array.from({length:splits}, (_, i) => panel(!i));
      try {
        for (const view of views) {
          await resolve(doc, view);
          view.message.fire({type:"ready"});
        }
        views[0].message.fire({type:"select", id:"tok-1", selectedText:"chosen"});
        assert.equal(selectionWrites.at(-1)?.record?.stale, false);
        const html = views.map(p => p.webview.html);
        const previous = getCachedOutline(A);
        const message = "File <chapter> is missing.";
        pending = async () => { throw new Error(message); };
        for (let i = 0; i < failures; i++) {
          await doc.save();
          await tick();
          assert.equal(scans, 0);
          assert.equal(getCachedOutline(A), previous);
          assert.equal(selectionWrites.at(-1)?.record?.stale, true);
          for (const [index, view] of views.entries()) {
            assert.equal(view.webview.html, html[index]);
            assert.deepEqual(view.webview.messages.slice(-2), [{type:"pending"}, {type:"error", message}]);
          }
        }
        views[0].message.fire({type:"select", id:"tok-1", selectedText:"old page"});
        assert.equal(selectionWrites.at(-1)?.record?.stale, true);
        revision++;
        pending = current;
        await doc.save();
        await tick();
        assert.equal(selectionWrites.at(-1)?.record?.stale, false);
        for (const view of views) assert.match(view.webview.html, /Revision 2/);
      } finally {
        for (const view of views) view.dispose();
      }
    }), {numRuns: 10});
  });

  it("marks a selection stale only for its saved edit target until the next good render", async () => {
    await fc.assert(fc.asyncProperty(fc.boolean(), fc.integer({min:1,max:4}), async (saveChild, times) => {
      const p = panel(true), master = document(A), leaf = document(B);
      const via = {file:A, selector:"inset[CommandInset include]"};
      const bundle = {selector:"layout", file:B, diskHash:"leaf", via};
      const select = () => p.message.fire({type:"select", id:"tok-1", selectedText:"word"});
      const current = async (file: string) => ({...render(file), tokens:[{id:"tok-1", bundle}]});
      const tick = () => new Promise<void>(done => setImmediate(done));
      try {
        pending = current;
        await resolve(master, p);
        select();
        pending = async () => { throw new Error("Incomplete revision"); };
        for (let i = 0; i < times; i++) {
          await (saveChild ? leaf : master).save();
          await tick();
          assert.equal(selectionWrites.at(-1)?.record?.stale, saveChild);
          select();
          assert.equal(selectionWrites.at(-1)?.record?.stale, saveChild);
        }
        pending = current;
        await master.save();
        await tick();
        assert.equal(selectionWrites.at(-1)?.record?.stale, false);
      } finally { p.dispose(); }
    }), {numRuns:12});
  });

  it("removes a superseded or closed render's assets after its process finishes writing", async () => {
    const renders: { dir: string; finish: () => void }[] = [];
    pending = (file, dir) => new Promise<LiveRender>((resolveRender, reject) => {
      if (!dir) return reject(new Error("missing preview asset directory"));
      renders.push({ dir, finish: () => {
        writeFileSync(join(dir, "converted.png"), "rendered asset");
        resolveRender(render(file));
      } });
    });
    const doc = document(A), p = panel(true);
    await resolve(doc, p);
    await doc.save();
    await new Promise<void>(done => setImmediate(done));
    assert.equal(renders.length, 2);
    const root = dirname(renders[0].dir);
    assert.equal(dirname(renders[1].dir), root);
    assert.notEqual(root, tmpdir());
    renders[0].finish();
    await waitUntilRemoved(renders[0].dir);

    p.dispose();
    await new Promise<void>(done => setImmediate(done));
    assert.ok(existsSync(renders[1].dir));
    renders[1].finish();
    await waitUntilRemoved(root);
  });

  it("clears the unsaved-edits banner when undo returns to the saved document", async () => {
    const doc = document(A), p = panel(true);
    await resolve(doc, p);
    const change = { document: doc, contentChanges: [{ text: "changed" }] };
    doc.isDirty = true;
    changedEvent.fire(change);
    assert.match(p.webview.html, /id="lyx-banner" class="banner stale"/);
    doc.isDirty = false;
    changedEvent.fire(change);
    await new Promise<void>(done => setImmediate(done));
    assert.doesNotMatch(p.webview.html, /id="lyx-banner" class="banner stale"/);
  });

  it("ignores unknown owner IDs without copying another preview's selection", async () => {
    await fc.assert(fc.asyncProperty(fc.string({ minLength: 1 }), fc.boolean(), async (suffix, other) => {
      pending = async file => ({ ...render(file), tokens: [{ id: "valid", bundle: { selector: "layout" } }] });
      const first = panel(true), second = panel();
      try {
        await resolve(document(A), first);
        await resolve(document(B), second);
        first.message.fire({ type: "select", id: "valid", selectedText: "chosen" });
        assert.equal(selectionWrites.at(-1)?.record?.file, normalizeFsPath(A));
        const count = selectionWrites.length;
        (other ? second : first).message.fire({ type: "select", id: "invalid" + suffix, selectedText: "other" });
        assert.equal(selectionWrites.length, count);
      } finally {
        first.dispose();
        second.dispose();
      }
    }), { numRuns: 6 });
  });

  it("updates mapped prose once per ready split and fences late messages across text-only saves", async () => {
    const tick = () => new Promise<void>(done => setImmediate(done));
    await fc.assert(fc.asyncProperty(fc.integer({min:1,max:5}), fc.integer({min:1,max:5}), async (count, saves) => {
      const doc = document(A);
      let revision = 1;
      const views = Array.from({length:count}, (_, i) => panel(!i));
      pending = async file => ({
        ...render(file),
        html: `<article class="lyx-live"><div class="standard" id="tok-1" data-ref="tok-1">Rev &amp; ${revision}</div></article>`,
        tokens:[{id:"tok-1",bundle:{selector:"layout:nth-match("+revision+")"}}],
      });
      try {
        for (const view of views) {
          await resolve(doc, view);
          view.message.fire({type:"ready"});
        }
        const original = views.map(view => view.webview.html);
        const options = views.map(view => view.webview.options);
        const pages = views.map(view => view.page());
        for (let i = 0; i < saves; ++i) {
          revision++;
          await doc.save();
          await tick();
          for (const [index, view] of views.entries()) {
            const message = view.webview.messages.at(-1);
            assert.equal(message.type, "refreshText");
            assert.equal(message.base, pages[index]);
            assert.notEqual(message.page, message.base);
            assert.deepEqual(message.edits, [{id:"tok-1", before:"Rev & " + (revision-1), after:"Rev & " + revision}]);
            assert.equal(view.webview.html, original[index]);
            assert.equal(view.webview.options, options[index], "new resource roots trigger a VS Code webview reload");
            const before = selectionWrites.length;
            view.message.fire({page: message.base, type:"select", id:"tok-1", selectedText:"old"});
            assert.equal(selectionWrites.length, before);
            pages[index] = message.page;
            view.message.fire({page: message.page, type:"ready"});
            view.message.fire({page: message.page, type:"select", id:"tok-1", selectedText:"current"});
            assert.equal(selectionWrites.at(-1)?.record?.selector, "layout:nth-match("+revision+")");
          }
        }
        // A reloaded webview starts with the last full HTML. It must be
        // brought up to date before it can select a recycled token ID.
        views[0].message.fire({type:"ready"});
        assert.match(views[0].webview.html, new RegExp("Rev &amp; " + revision + "<"));
        assert.notEqual(views[0].page(), pages[0]);
      } finally { for (const view of views) view.dispose(); }
    }), {numRuns: 12});
  });

  function reviewPage(body:string, compact:boolean) {
    return compact ? '<article data-lq-dom="owners-1" class="lyx-live">' +
      body.replace(/ data-ref="(?:tok|change)-\d+"/g,"").replaceAll('class="standard"','class="standard lq-justify"') +
      "</article>" : '<article class="lyx-live">'+body+"</article>";
  }

  it("never publishes a recycled paragraph selector as fresh on a full repaint", async () => {
    await fc.assert(fc.asyncProperty(fc.integer({min:2,max:9}),
      fc.constantFrom("before","after","reordered","duplicate"), fc.boolean(), fc.boolean(), fc.boolean(),
      async (at, where, caret, partial, compact) => {
        const doc = document(A), view = panel(true);
        let changed = false;
        const selector = (i:number) => "layout[Standard]:nth-match(" + i + ")";
        pending = async path => {
          const rows = Array.from({length:12}, (_,i) => "Paragraph "+(i+1)+" &amp; 字");
          if (changed) {
            if (where === "reordered") rows.reverse();
            else rows.splice(where === "before" ? 0 : rows.length,0,where === "duplicate" ? rows[at-1] : "Extra");
          }
          const page = rows.map((text,i) => `<div class="standard" id="tok-${i+1}" data-ref="tok-${i+1}"><em>${text}</em></div>`).join("");
          return {...render(path),
            html:reviewPage(`<h1>${changed?"After":"Before"}</h1>${page}`,compact),
            tokens:rows.map((_,i) => ({id:"tok-"+(i+1),bundle:{selector:selector(i+1),line:3*i+11}}))};
        };
        try {
          await resolve(doc,view);
          view.message.fire({type:"ready"});
          const selectedText = caret ? "" : partial ? "Paragraph" : "Paragraph "+at+" & 字";
          view.message.fire({type:"select",id:"tok-"+at,selectedText});
          changed = true;
          await doc.save();
          await new Promise<void>(done => setImmediate(done));
          assert.ok(view.webview.html.includes("<h1>After</h1>"));
          const record = selectionWrites.at(-1)?.record;
          assert.equal(record?.selectedText,selectedText);
          const ambiguous = where !== "after" || caret;
          assert.equal(record?.stale,ambiguous);
          assert.equal(record?.line,ambiguous ? undefined : 3*(at-1)+11);
        } finally { view.dispose(); }
      }), {numRuns:48});
  });

  it("keeps changed selection owners stale through swaps, replacements and reversions", async () => {
    await fc.assert(fc.asyncProperty(fc.integer({min:2,max:8}), fc.boolean(), fc.boolean(),
      fc.constantFrom("plain","styled","change","parent","nested","format"), fc.constantFrom("all","word","caret"), fc.boolean(),
      async (at, swap, neighbor, kind, capture, compact) => {
        const doc = document(A), view = panel(true);
        let edited = false;
        const position = neighbor ? at-1 : at;
        const selector = (i:number) => "layout[Standard]:nth-match("+i+")";
        const owner = (kind === "change" ? "change-" : "tok-") + position;
        const marked = kind === "change" || kind === "parent";
        pending = async file => {
          const tokens: LiveRender["tokens"] = [];
          const rows = Array.from({length:10}, (_,j) => {
            const i = j+1;
            const value = edited && i === at ? (swap ? at+1 : 11) : edited && swap && i === at+1 ? at : i;
            const text = "Paragraph " + value + " &amp; Ω";
            const bundle = {selector:selector(i),line:5*i};
            tokens.push({id:"tok-"+i,bundle});
            let content = text;
            if (marked) {
              tokens.push({id:"change-"+i,bundle});
              content = `<ins class="change-inserted change-author-0" id="change-${i}" data-ref="change-${i}">${text}</ins>`;
            } else if (kind === "styled" || (kind === "format" && edited && i === at)) {
              content = `<em>${text}</em>`;
            } else if (kind === "nested") {
              content = `<div>fixed</div>${text}`;
            }
            return `<div class="standard" id="tok-${i}" data-ref="tok-${i}">${content}</div>`;
          });
          return {...render(file), tokens, html:reviewPage(rows.join(""),compact)};
        };
        try {
          await resolve(doc,view);
          let page = view.page();
          view.message.fire({type:"ready",page});
          const selectedText = capture === "caret" ? "" : capture === "word" ? "Paragraph" : "Paragraph "+position+" & Ω";
          view.message.fire({type:"select",page,id:owner,selectedText});
          assert.equal(selectionWrites.at(-1)?.record?.stale,false);
          for (const changed of [true,false]) {
            edited = changed;
            await doc.save();
            await new Promise<void>(done => setImmediate(done));
            const update = view.webview.messages.at(-1);
            assert.equal(update.type,"refreshText");
            page = update.page;
            view.message.fire({type:"ready",page});
            const record = selectionWrites.at(-1)?.record;
            assert.equal(record?.stale,!neighbor);
            assert.equal(record?.line,neighbor ? 5*position : undefined);
            assert.equal(record?.selectedText,selectedText);
          }
          view.message.fire({type:"select",page,id:owner,selectedText});
          assert.equal(selectionWrites.at(-1)?.record?.stale,false);
        } finally { view.dispose(); }
      }), {numRuns:60});
  });

  it("moves saved selections with the unchanged tail and leaves a cut owner stale until reselected", async () => {
    const tick = () => new Promise<void>(done => setImmediate(done));
    await fc.assert(fc.asyncProperty(fc.integer({min:2,max:9}), fc.integer({min:1,max:6}),
      fc.integer({min:2,max:13}), fc.boolean(), fc.boolean(), fc.boolean(), async (splitBy, start, suffix, merging, hide, compact) => {
        const doc = document(A), view = panel(true);
        let split = merging;
        const selector = (n:number) => "layout[Standard]:nth-match("+n+")";
        const position = () => start + (split ? splitBy : 0) + suffix;
        pending = async file => {
          const text = Array.from({length:start-1}, (_,i) => "first "+i)
            .concat(split ? Array.from({length:splitBy+1}, (_,i) => "part "+i) : ["joined"])
            .concat(Array.from({length:suffix+1}, (_,i) => "last "+i));
          const html = text.map((t,i) => `<div class="standard" id="tok-${i+1}" data-ref="tok-${i+1}">${t}</div>`).join("");
          return {...render(file), html:reviewPage(html, compact),
            tokens:text.map((_,i) => ({id:"tok-"+(i+1),bundle:{selector:selector(i+1),line:(i+1)*3}}))};
        };
        try {
          await resolve(doc,view);
          let page = view.page();
          view.message.fire({type:"ready",page});
          const selectedText = "last "+(suffix-1);
          view.message.fire({type:"select",id:"tok-"+position(),selectedText,page});
          async function save() {
            split = !split;
            if (hide) {
              view.visible = false;
              view.active = false;
              view.state.fire({webviewPanel:view});
            }
            await doc.save();
            await tick();
            if (hide) {
              assert.equal(view.page(), undefined);
              view.visible = true;
              view.activate();
              page = view.page();
              assert.ok(page);
            } else {
              const update = view.webview.messages.at(-1);
              assert.equal(update.type,"refreshText");
              page = update.page;
            }
            view.message.fire({type:"ready",page});
            return selectionWrites.at(-1)?.record;
          }
          for (let round=0; round<3; round++) {
            const next = await save();
            assert.equal(next?.selectedText,selectedText);
            assert.equal(next?.selector,selector(position()));
            assert.equal(next?.line,3*position());
            assert.equal(next?.stale,false);
          }
          view.message.fire({type:"select",id:"tok-"+start,selectedText:split ? "part 0" : "joined",page});
          for (let round=0; round<2; round++) {
            const cut = await save();
            assert.equal(cut?.stale,true);
            assert.ok(cut && !Object.hasOwn(cut,"line"));
          }
          view.message.fire({type:"select",id:"tok-"+position(),selectedText,page});
          assert.equal((await save())?.stale,false);
        } finally { view.dispose(); }
      }), {numRuns:28});
  });

  it("shares a tracked paragraph revision but keeps the surviving authors of each split", async () => {
    const modes = ["tracked","original","clean"];
    const choice = fc.option(fc.subarray(["Alice","Bob","Renée"]),{nil:null});
    await fc.assert(fc.asyncProperty(fc.array(choice,{minLength:2,maxLength:5}), async filters => {
      const doc = document(A);
      const views = filters.map((_,i) => panel(!i));
      let names = ["Alice","Bob","Renée"];
      pending = async file => {
        const changes = names.map((author,i) => ({
          type:"inserted" as const, author, ordinal:i+1, ts:"1", anchorId:"change-"+(i+1), snippet:"add "+author,
        }));
        const marks = changes.map(({anchorId,snippet},i) =>
          `<ins class="change-inserted change-author-${i}" id="${anchorId}" data-ref="${anchorId}">${snippet}</ins>`).join("");
        const html = `<article class="lyx-live"><div class="standard" id="tok-1" data-ref="tok-1">${marks}</div></article>`;
        return {...render(file), changes, html};
      };
      try {
        for (const [i,view] of views.entries()) {
          await resolve(doc,view);
          view.message.fire({type:"ready"});
          view.message.fire({type:"changeView", mode:modes[i%3]});
          view.message.fire({type:"changeAuthors", authors:filters[i]});
        }
        names = ["Renée","Vic","Alice","Vic"];
        await doc.save();
        await new Promise<void>(done => setImmediate(done));
        const first = views[0].webview.messages.at(-1);
        assert.ok(first.paragraphs);
        assert.deepEqual(first.reviewers,[
          {name:"Renée",anchors:[1]}, {name:"Vic",anchors:[2,4]}, {name:"Alice",anchors:[3]},
        ]);
        for (const [i,view] of views.entries()) {
          const update = view.webview.messages.at(-1);
          assert.equal(update.paragraphs, first.paragraphs);
          assert.equal(update.reviewers, first.reviewers);
          assert.equal(update.mode, modes[i%3]);
          assert.deepEqual(update.selected, filters[i]?.filter(n => names.includes(n)) ?? null);
          view.message.fire({type:"ready",page:update.page,mode:modes[(i+1)%3]});
          view.message.fire({type:"ready",page:"stale",mode:"original"});
        }
        await doc.save();
        await new Promise<void>(done => setImmediate(done));
        for (const [i,view] of views.entries()) {
          const update = view.webview.messages.at(-1);
          assert.equal(update.mode,modes[(i+1)%3]);
          view.message.fire({type:"ready",page:update.page});
        }
      } finally { views.forEach(view => view.dispose()); }
    }), {numRuns:10});
  });

  it("repaints when a text update is rejected, undeliverable or superseded", async () => {
    const tick = () => new Promise<void>(done => setImmediate(done));
    for (const failure of ["mismatch", "undeliverable", "rejected", "superseded"]) {
      const doc = document(A), view = panel(true);
      let revision = 1;
      pending = async file => ({
        ...render(file), tokens:[{id:"tok-1",bundle:{selector:"layout"}}],
        html: `<article class="lyx-live"><div id="tok-1" data-ref="tok-1">Text ${revision}</div></article>`,
      });
      try {
        await resolve(doc,view);
        view.message.fire({type:"ready"});
        const messages = view.webview.messages;
        view.webview.postMessage = async (msg: {type:string}) => {
          messages.push(msg);
          if (msg.type !== "refreshText") return true;
          if (failure === "rejected") throw new Error("closed");
          return failure !== "undeliverable";
        };
        revision++;
        await doc.save();
        await tick();
        const update = messages.at(-1);
        assert.equal(update.type, "refreshText");
        if (failure === "mismatch") view.message.fire({page:update.page,type:"repaint"});
        if (failure === "superseded") {
          revision++;
          await doc.save();
          await tick();
        }
        assert.ok(view.webview.html.includes("Text " + revision + "<"));
        const current = view.page();
        view.message.fire({page:update.page,type:"repaint"});
        assert.equal(view.page(), current);
      } finally { view.dispose(); }
    }
  });

  it("ignores late selections, dismissals and readiness from a replaced page with reused token IDs", async () => {
    await fc.assert(fc.asyncProperty(fc.integer({min: 1, max: 4}), fc.boolean(), async (saves, dismiss) => {
      const doc = document(A), p = panel(true);
      const tick = () => new Promise<void>(done => setImmediate(done));
      let count = 0;
      pending = async path => ({
        ...render(path), tokens: [{id:"tok-1", bundle:{selector:"layout:nth-match(" + (++count) + ")"}}],
      });
      try {
        await resolve(doc, p);
        const page = p.page();
        for (let i = 0; i < saves; i++) {
          await doc.save();
          await tick();
        }
        p.message.fire({type:"select", id:"tok-1", selectedText:"current"});
        const size = selectionWrites.length;
        assert.equal(selectionWrites.at(-1)?.record?.selector, "layout:nth-match(" + count + ")");
        p.message.fire({page, type:"select", id: dismiss ? null : "tok-1", selectedText:"old"});
        assert.equal(selectionWrites.length, size);
        p.message.fire({page, type:"ready"});
        await commands.get("lyx-preview.revealOutline")!("sec-a");
        await commands.get("lyx-preview.revealOutline")!("sec-b");
        assert.equal(p.webview.messages.length, 0);
        p.message.fire({type:"ready"});
        assert.deepEqual(p.webview.messages, [{type:"scrollToId", id:"sec-b"}]);
      } finally { p.dispose(); }
    }), {numRuns: 14});
  });

  it("refreshes nested Include locations in the capturing preview's selection file", async () => {
    const root = join(tmpdir(), "lq-host-root", "root.lyx");
    const leaf = join(tmpdir(), "lq-host-child", "leaf.lyx");
    const via = { file: join(tmpdir(), "lq-host-parent", "parent.lyx"), selector: "inset[CommandInset include]" };
    const bundle = { file: leaf, diskHash: "child-hash", selector: "layout[Standard]" };
    const withLines = (line: number, includeLine: number): LiveRender => ({
      ...render(root),
      tokens: [{ id: "tok-1", bundle: { ...bundle, line, via: { ...via, line: includeLine } } }],
    });

    pending = async () => withLines(7, 12);
    const doc = document(root), p = panel(true);
    await resolve(doc, p);
    p.message.fire({ type: "select", id: "tok-1", selectedText: "Hello", multi: false });
    const captured = selectionWrites.at(-1);
    assert.equal(captured?.file, liveSelection.resolveLiveSelectionPath(normalizeFsPath(root)));
    assert.equal(captured.record?.line, 7);
    assert.equal(captured.record?.via?.line, 12);

    const childDoc = document(leaf, true);
    changedEvent.fire({ document: childDoc, contentChanges: [{ text: "Draft" }] });
    const dirty = selectionWrites.at(-1);
    assert.equal(dirty?.file, captured.file);
    assert.equal(dirty.record?.stale, true);

    pending = async () => withLines(8, 13);
    savedEvent.fire(doc);
    await new Promise<void>((done) => setImmediate(done));
    assert.equal(selectionWrites.at(-1)?.record?.line, 8);
    assert.equal(selectionWrites.at(-1)?.record?.via?.line, 13);
    assert.equal(selectionWrites.at(-1)?.record?.stale, true);

    pending = async () => ({ ...render(root), tokens: [{ id: "tok-1", bundle: { ...bundle, via } }] });
    await childDoc.save();
    await new Promise<void>((done) => setImmediate(done));
    const off = selectionWrites.at(-1)?.record;
    assert.ok(off && !Object.hasOwn(off, "line"));
    assert.deepEqual(off.via, via);
    assert.equal(off.stale, false);
  });

  it("keeps split modes independent, refreshes both on save, and retains the surviving panel/cache", async () => {
    const doc = document(A), first = panel(true), second = panel();
    await resolve(doc, first); await resolve(doc, second);
    first.message.fire({ type: "changeView", mode: "original" });
    second.message.fire({ type: "changeView", mode: "clean" });
    assert.match(first.webview.html, /body data-mode="original"/);
    assert.match(second.webview.html, /body data-mode="clean"/);
    const before = rendered.length;
    second.message.fire({ type: "changeView", mode: "bad" });
    assert.equal(rendered.length, before);
    savedEvent.fire(doc);
    await new Promise<void>((done) => setImmediate(done));
    assert.equal(rendered.length, before + 1);
    assert.match(first.webview.html, /body data-mode="original"/);
    assert.match(second.webview.html, /body data-mode="clean"/);
    assert.ok(getCachedOutline(A));
    persisted.length = 0;
    first.dispose();
    assert.ok(getCachedOutline(A));
    assert.deepEqual(persisted, []);
    second.message.fire({ type: "ready" });
    second.message.fire({ type: "changeView", mode: "tracked" });
    assert.deepEqual(second.webview.messages.at(-1), { type: "setMode", mode: "tracked" });
    second.dispose();
    assert.equal(getCachedOutline(A), undefined);
  });

  it("publishes the latest saved page only when a hidden split becomes visible", async () => {
    const tick = () => new Promise<void>(done => setImmediate(done));
    await fc.assert(fc.asyncProperty(
      fc.integer({min:2, max:14}), fc.boolean(), fc.boolean(), fc.boolean(),
      async (saves, startsHidden, failed, hasNeighbor) => {
        const doc = document(A);
        const p = panel();
        p.visible = !startsHidden;
        const visible = hasNeighbor ? panel(true) : undefined;
        const pages: string[] = [];
        let html = "", call = 0;
        Object.defineProperty(p.webview, "html", {
          get() { return html; }, set(value: string) { html = value; pages.push(value); },
        });
        pending = async file => {
          call++;
          if (failed && call === saves + 1) throw new Error("Cannot read saved file");
          const id = "version-" + call;
          return { ...render(file), html: `<article class="lyx-live"><h1 id="${id}">${id}</h1></article>`,
            outline: [{id, line:call, text:id, number:"1", level:1}] };
        };
        try {
          await resolve(doc,p);
          if (visible) await resolve(doc,visible);
          if (!startsHidden) {
            assert.match(html, /version-1/);
            p.message.fire({type:"changeView", mode:"clean"});
            p.message.fire({type:"ready"});
            p.visible = false;
            p.state.fire({webviewPanel:p});
          }
          const firstCount = pages.length;
          const oldPage = p.page();
          for (let n=1; n<=saves; n++) {
            await doc.save();
            await tick();
            const current = "version-" + (failed && n === saves ? n : n+1);
            assert.equal(call, n+1, "all splits share one saved render");
            assert.equal(getCachedOutline(A)?.[0].text, current);
            if (visible) assert.ok(visible.webview.html.includes(current));
            assert.ok(!html.includes("version-"), "retired document is released while out of view");
            p.message.fire({page:oldPage, type:"ready"});
            p.message.fire({page:oldPage, type:"changeView", mode:"original"});
          }
          assert.ok(pages.length-firstCount <= 1, "no background page replacements");
          const beforeReveal = pages.length;
          p.visible = true;
          p.state.fire({webviewPanel:p});
          assert.equal(pages.length, beforeReveal+1);
          assert.ok(html.includes("version-" + (failed ? saves : saves+1)));
          assert.ok(html.includes('body data-mode="' + (startsHidden ? "tracked" : "clean") + '"'));
          assert.equal(html.includes("Cannot read saved file"), failed);
          p.activate();
          assert.equal(pages.length, beforeReveal+1);
          assert.equal(call, saves + 1, "revealing the split does not reread the file");
        } finally {
          visible?.dispose();
          p.dispose();
          docs.pop();
          panels.splice(-1-Number(!!visible));
        }
      },
    ), { numRuns: 22 });
  });

  it("shares pending, current and replacement renders until the last split closes", async () => {
    await fc.assert(fc.asyncProperty(fc.integer({ min: 2, max: 8 }), fc.boolean(), async (count, reverse) => {
      const doc = document(A);
      const splits = Array.from({ length: count }, (_, i) => panel(i === 0));
      const dirs: string[] = [];
      const finishes: (() => void)[] = [];
      const previous: (string | undefined)[] = [];
      pending = (file, dir, source) => new Promise<LiveRender>(done => {
        previous.push(source);
        dirs.push(dir!);
        const name = "revision " + dirs.length;
        finishes.push(() => {
          writeFileSync(join(dir!, "converted.png"), name);
          done({ ...render(file), html: "<article>" + name + "</article>" });
        });
      });
      try {
        for (const split of splits) await resolve(doc, split);
        assert.equal(dirs.length, 1);
        finishes[0]!();
        await new Promise<void>(done => setImmediate(done));
        for (const p of splits) {
          assert.match(p.webview.html, /revision 1/);
          assert.ok(p.webview.options.localResourceRoots.some((uri: Uri) => uri.fsPath === dirname(dirs[0])));
          if (p !== splits[0]) p.message.fire({ type: "ready" });
        }
        const before = splits[0]!.webview.html;
        await doc.save();
        await new Promise<void>(done => setImmediate(done));
        assert.equal(dirs.length, 2);
        assert.deepEqual(previous, [undefined, dirs[0]]);
        assert.equal(splits[0]!.webview.html, before, "keep the current webview during refresh");
        splits[0]!.message.fire({ type: "ready" });
        for (const p of splits) assert.deepEqual(p.webview.messages.at(-1), { type: "pending" });
        if (reverse) splits.reverse();
        splits.pop()!.dispose();
        assert.ok(existsSync(dirs[0]!));
        finishes[1]!();
        await waitUntilRemoved(dirs[0]!);
        for (const p of splits) {
          assert.match(p.webview.html, /revision 2/);
          assert.ok(existsSync(dirs[1]!));
          p.dispose();
        }
        await waitUntilRemoved(dirname(dirs[1]!));
      } finally {
        for (const p of splits) p.dispose();
      }
    }), { numRuns: 8 });
  });

  it("renders a clean editor reload in the same turn without depending on the watcher", async () => {
    const parent = mkdtempSync(join(tmpdir(), "preview-reload-"));
    const file = join(parent, "Chapter [two].lyx");
    const turn = () => new Promise<void>(resolve => setImmediate(resolve));
    try {
      await fc.assert(fc.asyncProperty(
        fc.integer({min:0, max:6}), fc.integer({min:0, max:6}), fc.integer({min:1, max:4}),
        fc.constantFrom("reload", "dirty", "close", "save"),
        async (before, after, count, action) => {
          const doc = document(file);
          const splits = Array.from({length:count}, (_, n) => panel(n === 0));
          const start = rendered.length;
          const write = (tag: string) => writeFileSync(file, "Saved chapter " + tag);
          const watch = (n: number) => {
            for (let i=0; i<n; i++) diskChanged.fire(doc.uri);
          };
          const changed = () => changedEvent.fire({document:doc, contentChanges:[{text:"Reloaded"}]});
          pending = async path => {
            const next = render(path);
            const data = readFileSync(path);
            next.source.diskHash = createHash("sha256").update(data).digest("hex");
            return {...next, html:"<article>" + data.toString() + "</article>"};
          };
          try {
            write("A");
            for (const p of splits) await resolve(doc, p);
            watch(before);
            write("B");
            changed();
            changed();
            watch(after);
            if (action === "close") for (const p of splits) p.dispose();
            if (action === "dirty") {
              doc.isDirty = true;
              changed();
            }
            if (action === "save") await doc.save();
            await turn();
            const reload = action === "reload" || action === "save";
            assert.equal(rendered.length - start, reload ? 2 : 1);
            if (action !== "close") {
              for (const p of splits) assert.ok(p.webview.html.includes(reload ? "Saved chapter B" : "Saved chapter A"));
            }
          } finally {
            for (const p of splits) p.dispose();
            docs.pop();
          }
        },
      ), {numRuns:20, examples:[[0,0,1,"reload"],[3,4,2,"reload"],[0,1,1,"save"]]});
    } finally {
      rmSync(parent, {recursive:true, force:true});
    }
  });

  it("supersedes an unfinished render when the editor loads a later disk revision", async () => {
    await fc.assert(fc.asyncProperty(fc.integer({min:1, max:6}), fc.boolean(), fc.boolean(),
      async (count, resolveInOrder, echo) => {
        const doc = document(A), p = panel(true);
        const turn = () => new Promise<void>(resolve => setImmediate(resolve));
        const finishes: (() => void)[] = [];
        try {
          await resolve(doc,p);
          pending = path => new Promise<LiveRender>(done => {
            const n = finishes.length;
            finishes.push(() => done({...render(path),html:"<article>Intermediate " + n + "</article>"}));
          });
          await doc.save();
          await turn();
          const reload = () => {
            changedEvent.fire({document:doc, contentChanges:[{text:"New revision"}]});
            if (echo) diskChanged.fire(doc.uri);
          };
          for (let i=1; i<count; ++i) {
            reload();
            await turn();
          }
          assert.equal(finishes.length, count);
          pending = async path => ({...render(path),html:"<article>Latest</article>"});
          reload();
          await turn();
          assert.match(p.webview.html, /<article>Latest<\/article>/);
          for (const finish of resolveInOrder ? finishes : finishes.slice().reverse()) {
            finish();
            await turn();
            assert.match(p.webview.html, /<article>Latest<\/article>/);
          }
        } finally {
          p.dispose();
          for (const finish of finishes) finish();
          docs.pop();
        }
      }), {numRuns:12});
  });

  it("coalesces watcher echoes of an editor save without missing a same-size external rewrite", async () => {
    const parent = mkdtempSync(join(tmpdir(), "preview-watch-"));
    const file = join(parent, "Chapter [one] # 文.lyx");
    const tick = () => new Promise<void>(done => setImmediate(done));
    const waitFor = async (condition: () => boolean) => {
      const deadline = Date.now() + 2000;
      while (!condition() && Date.now() < deadline) await delay(10);
      assert.ok(condition());
    };
    try {
      await fc.assert(fc.asyncProperty(fc.integer({min:1, max:8}), fc.boolean(), fc.boolean(),
        async (events, changing, close) => {
          const doc = document(file), p = panel(true);
          const revision = (name: string) => "文\r\n" + name.repeat(80000);
          const before = rendered.length;
          const current = async (path: string) => {
            const data = readFileSync(path);
            const live = render(path);
            live.source.diskHash = createHash("sha256").update(data).digest("hex");
            return {...live, html: "<article>" + data.at(-1) + "</article>"};
          };
          const change = () => {
            for (let i = 0; i < events; i++) diskChanged.fire(doc.uri);
          };
          try {
            writeFileSync(file, revision("a"));
            pending = current;
            await resolve(doc, p);
            assert.equal(rendered.length, before + 1);
            writeFileSync(file, revision("b"));
            change();
            await doc.save();
            change();
            await tick();
            assert.equal(rendered.length, before + 2);
            if (changing) writeFileSync(file, revision("c"));
            if (close) p.dispose();
            if (changing && !close) {
              await waitFor(() => rendered.length >= before + 3);
              assert.match(p.webview.html, /<article>99<\/article>/);
            } else {
              await delay(260);
              assert.equal(rendered.length, before + 2);
            }
          } finally { p.dispose(); }
        }), {numRuns: 5, examples: [[2,false,false],[2,true,false],[2,true,true]]});
    } finally { rmSync(parent, {recursive:true, force:true}); }
  });

  it("checks the final file after a slow save and ignores unrelated files in the watched folder", async () => {
    const parent = mkdtempSync(join(tmpdir(), "preview-save-"));
    const file = join(parent, "Chapter [one].lyx");
    const p = panel(true), doc = document(file);
    const result = () => {
      const next = render(file);
      next.source.diskHash = createHash("sha256").update(readFileSync(file)).digest("hex");
      return next;
    };
    try {
      writeFileSync(file, "first");
      pending = async () => result();
      await resolve(doc, p);
      assert.equal(pattern, "*");
      diskChanged.fire(Uri.file(join(parent, "Chapter o.lyx")));
      await delay(210);
      assert.equal(rendered.length, 1);
      writeFileSync(file, "second");
      let finish!: () => void;
      pending = () => new Promise<LiveRender>(done => {
        const saved = result();
        finish = () => done(saved);
      });
      await doc.save();
      await new Promise<void>(done => setImmediate(done));
      pending = async () => result();
      diskChanged.fire(doc.uri);
      await delay(210);
      assert.equal(rendered.length, 2);
      writeFileSync(file, "third");
      finish();
      const deadline = Date.now() + 2000;
      while (rendered.length < 3 && Date.now() < deadline) await delay(10);
      assert.equal(rendered.length, 3);
    } finally {
      p.dispose();
      rmSync(parent, {recursive:true, force:true});
    }
  });

  it("preserves each panel's author choices across mode switches, saves and author turnover", async () => {
    let names = ["Alice", "Bob"];
    pending = async file => ({
      ...render(file),
      changes: names.map((author, i) => ({
        author, ordinal: i + 1, anchorId: `change-${i + 1}`, type: "inserted", ts: "0", snippet: author,
      })),
    });
    const doc = document(A), first = panel(true), second = panel();
    await resolve(doc, first); await resolve(doc, second);
    const checkedAuthors = (p: typeof first) => Array.from(
      (p.webview.html as string).matchAll(/name="author" value="([^"]*)" data-anchors="[^"]*" checked/g), match => match[1],
    );
    const before = rendered.length;
    first.message.fire({ type: "changeAuthors", authors: ["Alice"] });
    first.message.fire({ type: "changeAuthors", authors: [42] });
    first.message.fire({ type: "changeView", mode: "original" });
    first.message.fire({ type: "changeView", mode: "tracked" });
    assert.deepEqual(checkedAuthors(first), ["Alice"]);
    assert.equal(rendered.length, before);
    names = ["Alice", "Carol"];
    await doc.save();
    await new Promise<void>(done => setImmediate(done));
    assert.deepEqual(checkedAuthors(first), ["Alice"]);
    assert.deepEqual(checkedAuthors(second), names);
    names = ["Bob", "Carol"];
    await doc.save();
    await new Promise<void>(done => setImmediate(done));
    assert.deepEqual(checkedAuthors(first), []);
    names = ["Alice"];
    await doc.save();
    await new Promise<void>(done => setImmediate(done));
    assert.deepEqual(checkedAuthors(first), []);
    assert.deepEqual(checkedAuthors(second), names);
  });

  it("preserves a mode selected during rendering and ignores a disposed render", async () => {
    let finish!: (value: LiveRender) => void;
    pending = () => new Promise<LiveRender>((done) => { finish = done; });
    const p = panel(true);
    await resolve(document(A), p);
    p.message.fire({ type: "changeView", mode: "clean" });
    finish(render(A));
    await new Promise<void>((done) => setImmediate(done));
    assert.match(p.webview.html, /body data-mode="clean"/);
    const canceled = panel();
    await resolve(document(B), canceled);
    canceled.dispose();
    const before = canceled.webview.html;
    finish(render(B));
    await new Promise<void>((done) => setImmediate(done));
    assert.equal(canceled.webview.html, before);
    assert.equal(getCachedOutline(B), undefined);
  });

  it("opens Preview through the registered editor instead of a standalone panel", async () => {
    const doc = document(A);
    windowHost.tabGroups.activeTabGroup.activeTab = { input: new TextInput(doc.uri) };
    await commands.get("lyx-preview.open")!();
    assert.deepEqual(executed, [["vscode.openWith", doc.uri, "lyxPreview.live", { viewColumn: -1 }]]);
  });

  it("opens the invoking Preview B rather than the raw editor A, and honors an explicit toolbar URI", async () => {
    const raw = document(A, true), preview = document(B, true), p = panel(true);
    await resolve(preview, p);
    windowHost.activeTextEditor = { document: raw };
    windowHost.tabGroups.activeTabGroup.activeTab = { input: new CustomInput(preview.uri, "lyxPreview.live") };
    await commands.get("lyx-preview.openInLyx")!();
    assert.deepEqual(opened, [B]); assert.deepEqual(launched, [B]);
    assert.equal(raw.isDirty, true); assert.equal(preview.isDirty, false);
    await commands.get("lyx-preview.openInLyx")!(raw.uri);
    assert.deepEqual(launched, [B, A]);
  });

  it("rejects remote/virtual targets without loading a document or launching", async () => {
    const doc = document(A);
    env.remoteName = "ssh-remote";
    await commands.get("lyx-preview.openInLyx")!(doc.uri);
    assert.deepEqual(opened, []); assert.deepEqual(launched, []);
    assert.match(errors[0], /local/);
    env.remoteName = undefined;
    await commands.get("lyx-preview.openInLyx")!(new Uri("untitled", A));
    assert.deepEqual(opened, []);
  });

  it("passes each original local path once through HTML escaping, including literal entity spellings", async () => {
    const name = fc.array(fc.constantFrom("a", " ", "字", "🧪", "%", "#", "&", "'", "&amp;", "&quot;", "%2f", "$&"),
      {minLength:1, maxLength:18}).map(parts => join(tmpdir(), parts.join("") + ".png"));
    const encode = (s: string) => s.replaceAll("&", "&amp;").replaceAll("'", "&#39;");
    await fc.assert(fc.asyncProperty(fc.array(name, {minLength: 1, maxLength: 9}), fc.boolean(), async (files, src) => {
      const p = panel(true);
      const requested: string[] = [];
      const uri = "mapped/%20%2526.png?v=$&z=&#39;";
      p.webview.asWebviewUri = (value: Uri) => {
        requested.push(value.fsPath);
        return new Uri("https", uri);
      };
      const images = files.map(file =>
        '<img data-filepath="' + encode(file) + '"' + (src ? ' src="old"' : "") + ' alt="caption">');
      pending = async path => ({...render(path), html:'<article>' + images.join("") + '</article>'});
      try {
        await resolve(document(A), p);
        assert.deepEqual(requested, files);
        const expected = 'src="https://' + encode(uri) + '"';
        assert.equal(p.webview.html.split(expected).length - 1, files.length);
        assert.ok(!p.webview.html.includes('src="old"'));
      } finally { p.dispose(); }
    }), {numRuns: 24});
  });

  it("uses the explicit URI or invoking tab despite a different active editor and rejects virtual targets", async () => {
    const source = fc.constantFrom("raw", "preview", "toolbar");
    await fc.assert(fc.asyncProperty(source, fc.boolean(), fc.boolean(), fc.boolean(), async (from, local, remote, dirty) => {
      const chosen = join(tmpdir(), "chosen # 文 " + docs.length + ".lyx");
      const other = document(A, true), target = document(chosen, dirty);
      const uri = local ? target.uri : new Uri("untitled", chosen);
      windowHost.activeTextEditor = {document:other};
      windowHost.tabGroups.activeTabGroup.activeTab = {
        input: from === "preview" ? new CustomInput(uri, "lyxPreview.live") :
          new TextInput(from === "raw" ? uri : other.uri),
      };
      env.remoteName = remote ? "remote" : undefined;
      const toolbar = from === "toolbar" ? uri : undefined;
      opened.length = launched.length = executed.length = errors.length = 0;
      await commands.get("lyx-preview.openInLyx")!(toolbar);
      const expected = local && !remote ? [chosen] : [];
      assert.deepEqual(opened, expected);
      assert.deepEqual(launched, expected);
      assert.equal(other.isDirty, true);
      assert.equal(target.isDirty, dirty && (!local || remote));
      await commands.get("lyx-preview.open")!(toolbar);
      assert.deepEqual(executed, local ? [["vscode.openWith", uri, "lyxPreview.live", {viewColumn:-1}]] : []);
    }));
  });
});

describe("Explorer tree identity", () => {
  const { LyxOutlineTreeProvider } = require("./outlineTree") as typeof import("./outlineTree");

  it("shows authored labels once and reveals the current target in both panes after a save", async () => {
    const doc = document(A), p = panel(true), revealed: number[] = [];
    windowHost.visibleTextEditors = [{
      document: { ...doc, lineCount: 50, lineAt: (line: number) => ({ range: line }) },
      revealRange: (line: number) => revealed.push(line),
    }];
    let line = 5;
    pending = async file => {
      const result = render(file);
      result.outline = [{ level: 1, number: "1", text: "Intro", id: "sec-1", line: 1 }];
      result.navigate.equations = [{ kind: "equation", number: "1", text: "x", name: "eq:x", id: "eq_x", line }];
      result.navigate.labels = [{ kind: "label", number: "", text: "", name: "note:one", id: "note_one", line: 40 }];
      return result;
    };
    await resolve(doc, p);
    line = 23;
    await doc.save();
    await new Promise<void>(done => setImmediate(done));
    p.message.fire({ type: "ready" });
    const groups = (await outlineProvider.getChildren())!;
    const rows = (await Promise.all(groups.map(group => outlineProvider.getChildren(group)))).flat();
    assert.deepEqual(rows.map(row => [row!.label, row!.description, row!.command?.arguments]), [
      ["1 Intro", undefined, ["sec-1", 1]],
      ["1 x", "eq:x", ["eq_x", 23]],
      ["note:one", undefined, ["note_one", 40]],
    ]);
    const reveal = rows[1]!.command!;
    await commands.get(reveal.command)!(...reveal.arguments!);
    assert.deepEqual(p.webview.messages.at(-1), { type: "scrollToId", id: "eq_x" });
    assert.deepEqual(revealed, [23]);
  });

  it("only constructs requested rows and reuses them when the same render regains focus", () => {
    fc.assert(fc.property(fc.integer({min: 2, max: 100}), fc.integer({min: 1, max: 12}), (count, branches) => {
      const provider = new LyxOutlineTreeProvider();
      const changes: LiveRender["changes"] = Array.from({length: count}, (_, i) => ({
        ordinal: i + 1, type: i % 2 ? "deleted" : "inserted", author: "A" + (i % branches),
        ts: "1720000000", anchorId: "c" + i, snippet: "body" + i, paragraph_break: i % 3 === 0,
      }));
      const headings: LiveRender["outline"] = [];
      createdRows = 0;
      provider.refresh(A, headings, undefined, changes);
      assert.equal(createdRows, 0);
      const group = provider.rootGroup("changes")!;
      assert.equal(createdRows, 1);
      const authors = provider.getChildren(group);
      assert.equal(createdRows, 1 + Math.min(count, branches));
      assert.equal(provider.getParent(authors[0]!), group);
      const rows = provider.getChildren(authors[0]!);
      const own = changes.filter(e => e.author === "A0");
      assert.deepEqual(rows.map(r => r.command?.arguments?.[0]), own.map(c => c.anchorId));
      assert.equal(createdRows, 1 + authors.length + own.length);
      for (const [i,row] of rows.entries()) {
        assert.equal(provider.getParent(row),authors[0]);
        assert.equal(Boolean(row.accessibilityInformation), own[i].paragraph_break);
      }
      provider.refresh(A, headings, undefined, changes);
      assert.equal(provider.getChildren(authors[0]!), rows);
      assert.equal(createdRows, 1 + authors.length + own.length);
    }));
  });

  it("resolves stale rows by ID after a heading moves, including before expansion", () => {
    fc.assert(fc.property(fc.integer({min:1,max:20}), fc.integer({min:0,max:50}), (siblings,line) => {
      const tree = new LyxOutlineTreeProvider();
      const heading = (id:string, level = 1) => ({id, level, number:"", text:id, line});
      tree.refresh(A,[heading("top"),heading("moved",2),heading("gone",3)]);
      const [top] = tree.getChildren(tree.rootGroup("outline"));
      const [moved] = tree.getChildren(top);
      const [gone] = tree.getChildren(moved);
      tree.refresh(A,[...Array.from({length: siblings}, (_,i) => heading("p"+i)),heading("moved",2),heading("new",3)]);
      const [child] = tree.getChildren(moved);
      assert.equal(child.id, "h:new");
      assert.equal(tree.getParent(moved)?.id, "h:p" + (siblings-1));
      assert.equal(tree.getParent(child)?.id, moved.id);
      assert.deepEqual(child.command?.arguments, ["new",line]);
      assert.equal(tree.getParent(gone),undefined);
      assert.deepEqual(tree.getChildren(gone),[]);
      tree.clear();
      assert.equal(tree.getParent(child), undefined);
      assert.deepEqual(tree.getChildren(moved), []);
    }));
  });
});
