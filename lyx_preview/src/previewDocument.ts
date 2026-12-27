import { createHash } from "node:crypto";
import { createReadStream, mkdtempSync } from "node:fs";
import { rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { basename, dirname, join } from "node:path";
import * as vscode from "vscode";
import { fsPathKey, normalizeFsPath, sameFsPath } from "./fsPath";
import type { LiveSelectionStore } from "./liveSelection";
import { discoverLqBinary, ensureCompanionLq } from "./lqClient";
import { runLivePreview } from "./lqRunner";
import { PreviewProcesses } from "./previewProcess";
import { PreviewSession } from "./previewSession";
import { pageUpdate, type PageUpdate } from "./previewUpdate";

type Update = "attached" | "pending" | "stale" | "rendered" | "failed";
type Listener = (event: Update, first: boolean, update?: PageUpdate) => void;

export const previewProcesses = new PreviewProcesses();

const DISK_DEBOUNCE_MS = 150;

// Only reread the file for a possible echo of an earlier save or reload.
// Size and timestamps can match across external rewrites.
async function matchesSavedRevision(path: string, expected: string, signal: AbortSignal): Promise<boolean> {
  try {
    const hash = createHash("sha256");
    const bytes: AsyncIterable<Buffer> = createReadStream(path, { signal });
    for await (const chunk of bytes) hash.update(chunk);
    return hash.digest("hex") === expected;
  } catch {
    // Let the normal renderer report missing files and read errors.
    return false;
  }
}

function removeAssets(dir: string | undefined): void {
  if (dir) void rm(dir, { recursive: true, force: true, maxRetries: 3 }).catch(() => {});
}

/** All splits of a saved file share the reader, watcher, render and raster
 * directory. Each webview owns its view mode, filtering and DOM. */
export class PreviewDocument {
  readonly session = new PreviewSession();
  readonly filePath: string;
  private readonly listeners = new Map<Listener, () => boolean>();
  private readonly disposables: vscode.Disposable[] = [];
  private abort?: AbortController;
  // A save can change a selected child independently of its master. Keep
  // these identities until a successful render replaces the old page.
  private readonly saved = new Set<string>();
  private saveRefresh?: {time: number; done: Promise<void>};
  private diskCheck?: {controller: AbortController; reloaded: boolean};
  private diskTimer?: ReturnType<typeof setTimeout>;
  private root?: string;
  private assetDir?: string;
  private renderCount = 0;

  get assetRoot(): string | undefined { return this.root; }
  error?: string;

  constructor(public document: vscode.TextDocument, private readonly selection: LiveSelectionStore) {
    this.filePath = normalizeFsPath(document.uri.fsPath);
    if (document.isDirty) this.session.markStale();
    this.disposables.push(vscode.workspace.onDidSaveTextDocument(saved => {
      const file = saved.uri.fsPath;
      const master = sameFsPath(file, this.filePath);
      if (master) {
        this.document = saved;
      } else {
        const owner = selection.get();
        if (!owner || !selection.belongsToPreview(this.filePath) || !sameFsPath(file, owner.file)) return;
      }
      if (master) this.refreshMaster();
      else void this.refresh(file);
    }));
    this.disposables.push(vscode.workspace.onDidChangeTextDocument(change => {
      if (!sameFsPath(change.document.uri.fsPath, this.filePath)) return;
      this.document = change.document;
      if (!change.contentChanges.length) return;
      if (!change.document.isDirty) {
        if (this.session.stale) this.refreshMaster();
        else this.scheduleDiskCheck(true);
      } else if (!this.session.stale) {
        this.session.markStale();
        this.notify("stale");
      }
    }));
    const name = basename(this.filePath);
    // RelativePattern is a glob. A document such as "Section [A].lyx"
    // must match its literal filename, never the sibling "Section A.lyx".
    const pattern = /[*?{}[\]]/.test(name) ? "*" : name;
    const watcher = vscode.workspace.createFileSystemWatcher(
      new vscode.RelativePattern(vscode.Uri.file(dirname(this.filePath)), pattern),
    );
    this.disposables.push(watcher);
    const schedule = (uri: vscode.Uri) => {
      if (sameFsPath(uri.fsPath, this.filePath)) this.scheduleDiskCheck();
    };
    watcher.onDidChange(schedule, this, this.disposables);
    watcher.onDidCreate(schedule, this, this.disposables);
    watcher.onDidDelete(schedule, this, this.disposables);
  }

  savedSinceRender(file: string): boolean {
    return this.saved.has(fsPathKey(file));
  }

  get pending(): boolean { return this.abort !== undefined; }

  attach(listener: Listener, canPatch: () => boolean): vscode.Disposable {
    this.listeners.set(listener, canPatch);
    if (this.listeners.size === 1) void this.refresh();
    else listener("attached", false);
    return { dispose: () => {
      if (!this.listeners.delete(listener) || this.listeners.size) return;
      this.cancelDiskCheck();
      this.abort?.abort();
      if (this.root) previewProcesses.close(this.root);
      for (const disposable of this.disposables) disposable.dispose();
      this.release(this.assetDir);
    } };
  }

  // A cancelled process can still be finishing a write. Retire only
  // this generation until every process and the final panel are gone.
  private release(directory: string | undefined): void {
    removeAssets(this.renderCount || this.listeners.size ? directory : this.root);
  }

  private notify(event: Update, update?: PageUpdate): void {
    // Exactly one panel updates the shared outline and persisted selection.
    let first = true;
    for (const listener of this.listeners.keys()) {
      listener(event, first, update);
      first = false;
    }
  }

  private cancelDiskCheck(): void {
    clearTimeout(this.diskTimer);
    this.diskCheck?.controller.abort();
    this.diskCheck = undefined;
  }

  private refreshMaster(): void {
    const done = this.refresh();
    this.saveRefresh = {time: performance.now(), done};
  }

  private scheduleDiskCheck(editorReload = false): void {
    // A clean editor change confirms VS Code already reloaded the file.
    // A concurrent watcher notification should never delay that refresh.
    const reloaded = editorReload || !!this.diskCheck?.reloaded;
    this.cancelDiskCheck();
    const save = this.saveRefresh;
    // A reload supersedes an unfinished render. A raw watcher event
    // could be the start of the same write, so check it after completion.
    const echo = save && (this.pending ? !reloaded : performance.now() - save.time <= DISK_DEBOUNCE_MS);
    const controller = new AbortController();
    this.diskCheck = {controller, reloaded};
    const {signal} = controller;
    const verify = async () => {
      if (this.document.isDirty || signal.aborted) return;
      if (echo) {
        // A watcher echo can arrive before lq has even opened the file.
        // Let that save finish, then compare to the bytes it actually read.
        await save.done;
        if (this.document.isDirty || signal.aborted) return;
        const hash = this.session.lastValid?.source.diskHash;
        if (hash && !this.error && await matchesSavedRevision(this.filePath, hash, signal)) return;
      }
      if (!signal.aborted && !this.document.isDirty) this.refreshMaster();
    };
    const run = () => {
      void verify().finally(() => {
        if (this.diskCheck?.controller === controller) this.diskCheck = undefined;
      });
    };
    // Coalesce clean reloads with a same-turn save. Only raw file events
    // need the quiet period for writers that truncate, rename or recreate.
    if (reloaded) queueMicrotask(run);
    else this.diskTimer = setTimeout(run, DISK_DEBOUNCE_MS);
  }

  private async refresh(file = this.filePath): Promise<void> {
    this.saveRefresh = undefined;
    if (this.session.lastValid) this.saved.add(fsPathKey(file));
    this.cancelDiskCheck();
    const generation = this.session.nextGeneration();
    this.abort?.abort();
    const abort = new AbortController();
    this.abort = abort;
    this.error = undefined;
    this.notify("pending");
    const uri = this.document.uri;
    const timeoutMs = vscode.workspace.getConfiguration("lyx-preview", uri).get<number>("timeoutMs") ?? 30000;
    let directory: string | undefined;
    this.renderCount++;
    try {
      await ensureCompanionLq(uri);
      if (abort.signal.aborted) return;
      const path = discoverLqBinary(uri);
      this.root ??= mkdtempSync(join(tmpdir(), "lyx-preview-"));
      directory = mkdtempSync(join(this.root, "render-"));
      const prior = this.session.lastValid;
      const render = await runLivePreview(path, this.filePath, timeoutMs, {
        signal: abort.signal,
        assetDir: directory,
        previousAssets: this.assetDir,
        previous: prior,
        // Opening a document to read it should leave no idle CLI behind.
        processes: prior ? previewProcesses : undefined,
      });
      if (abort.signal.aborted || !this.session.applySuccess(generation, render)) return;
      // Retire the old directory only after every split has installed its replacement.
      const previous = this.assetDir;
      this.assetDir = directory;
      this.saved.clear();
      directory = previous;
      this.session.stale = this.document.isDirty;
      this.abort = undefined;
      const rematch = this.selection.belongsToPreview(this.filePath);
      // A hidden document still publishes a new outline and selection.
      // Skip the HTML comparison if no selection or visible page needs it.
      const update = prior && (rematch || [...this.listeners.values()].some(ready => ready()))
        ? pageUpdate(prior, render) : undefined;
      if (prior && rematch) {
        this.selection.rematch(prior, render, this.session.stale, update);
      }
      this.notify("rendered", update);
    } catch (error) {
      if (abort.signal.aborted || !this.session.applyFailure(generation)) return;
      this.abort = undefined;
      this.error = error instanceof Error ? error.message : String(error);
      this.notify("failed");
    } finally {
      // The runner waits for the process to close before returning on abort.
      this.renderCount--;
      this.release(directory);
    }
  }
}
