import { mkdtempSync } from "node:fs";
import { rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { basename, dirname, join } from "node:path";
import * as vscode from "vscode";
import { fsPathKey, normalizeFsPath, sameFsPath } from "./fsPath";
import type { LiveSelectionStore } from "./liveSelection";
import { discoverLqBinary, ensureCompanionLq } from "./lqClient";
import { runLivePreview } from "./lqRunner";
import { PreviewSession } from "./previewSession";

type Update = "attached" | "pending" | "stale" | "rendered" | "failed";
type Listener = (event: Update, first: boolean) => void;

function removeAssets(dir: string | undefined): void {
  if (dir) void rm(dir, { recursive: true, force: true, maxRetries: 3 }).catch(() => {});
}

/** All splits of a saved file share the reader, watcher, render and raster
 * directory. Each webview owns its view mode, filtering and DOM. */
export class PreviewDocument {
  readonly session = new PreviewSession();
  readonly filePath: string;
  private readonly listeners = new Set<Listener>();
  private readonly disposables: vscode.Disposable[] = [];
  private abort?: AbortController;
  // A save can change a selected child independently of its master. Keep
  // these identities until a successful render replaces the old page.
  private readonly saved = new Set<string>();
  private diskTimer?: ReturnType<typeof setTimeout>;
  assetDir?: string;
  error?: string;

  constructor(public document: vscode.TextDocument, selection: LiveSelectionStore) {
    this.filePath = normalizeFsPath(document.uri.fsPath);
    if (document.isDirty) this.session.markStale();
    this.disposables.push(vscode.workspace.onDidSaveTextDocument(saved => {
      const file = saved.uri.fsPath;
      if (sameFsPath(file, this.filePath)) {
        this.document = saved;
      } else {
        const owner = selection.get();
        if (!owner || !selection.belongsToPreview(this.filePath) || !sameFsPath(file, owner.file)) return;
      }
      void this.refresh(file);
    }));
    this.disposables.push(vscode.workspace.onDidChangeTextDocument(change => {
      if (!sameFsPath(change.document.uri.fsPath, this.filePath)) return;
      this.document = change.document;
      if (!change.contentChanges.length) return;
      if (!change.document.isDirty) {
        if (this.session.stale) void this.refresh();
      } else if (!this.session.stale) {
        this.session.markStale();
        this.notify("stale");
      }
    }));
    const watcher = vscode.workspace.createFileSystemWatcher(
      new vscode.RelativePattern(vscode.Uri.file(dirname(this.filePath)), basename(this.filePath)),
    );
    this.disposables.push(watcher);
    const schedule = () => {
      clearTimeout(this.diskTimer);
      this.diskTimer = setTimeout(() => {
        if (!this.document.isDirty) void this.refresh();
      }, 150);
    };
    watcher.onDidChange(schedule, this, this.disposables);
    watcher.onDidCreate(schedule, this, this.disposables);
    watcher.onDidDelete(schedule, this, this.disposables);
  }

  savedSinceRender(file: string): boolean {
    return this.saved.has(fsPathKey(file));
  }

  get pending(): boolean { return this.abort !== undefined; }

  attach(listener: Listener): vscode.Disposable {
    this.listeners.add(listener);
    if (this.listeners.size === 1) void this.refresh();
    else listener("attached", false);
    return { dispose: () => {
      if (!this.listeners.delete(listener) || this.listeners.size) return;
      clearTimeout(this.diskTimer);
      this.abort?.abort();
      for (const disposable of this.disposables) disposable.dispose();
      removeAssets(this.assetDir);
    } };
  }

  private notify(event: Update): void {
    // Exactly one panel updates the shared outline and persisted selection.
    let first = true;
    for (const listener of this.listeners) {
      listener(event, first);
      first = false;
    }
  }

  private async refresh(file = this.filePath): Promise<void> {
    if (this.session.lastValid) this.saved.add(fsPathKey(file));
    clearTimeout(this.diskTimer);
    const generation = this.session.nextGeneration();
    this.abort?.abort();
    const abort = new AbortController();
    this.abort = abort;
    this.error = undefined;
    this.notify("pending");
    const uri = this.document.uri;
    const timeoutMs = vscode.workspace.getConfiguration("lyx-preview", uri).get<number>("timeoutMs") ?? 30000;
    let directory: string | undefined;
    try {
      await ensureCompanionLq(uri);
      if (abort.signal.aborted) return;
      const path = discoverLqBinary(uri);
      directory = mkdtempSync(join(tmpdir(), "lyx-preview-"));
      const render = await runLivePreview(
        path, this.filePath, timeoutMs, abort.signal, undefined, undefined, undefined, directory,
      );
      if (abort.signal.aborted || !this.session.applySuccess(generation, render)) return;
      // Retire the old directory only after every split has installed its replacement.
      const previous = this.assetDir;
      this.assetDir = directory;
      this.saved.clear();
      directory = previous;
      this.session.stale = this.document.isDirty;
      this.abort = undefined;
      this.notify("rendered");
    } catch (error) {
      if (abort.signal.aborted || !this.session.applyFailure(generation)) return;
      this.abort = undefined;
      this.error = error instanceof Error ? error.message : String(error);
      this.notify("failed");
    } finally {
      // The runner waits for the process to close before returning on abort.
      removeAssets(directory);
    }
  }
}
