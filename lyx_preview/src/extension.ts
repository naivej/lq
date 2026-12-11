import { mkdtempSync } from "node:fs";
import { rm } from "node:fs/promises";
import { homedir, tmpdir } from "node:os";
import { basename, dirname, join } from "node:path";
import { randomBytes } from "node:crypto";
import * as vscode from "vscode";
import { normalizeFsPath, sameFsPath } from "./fsPath";
import {
  AdapterError,
  PreviewSession,
  formatChangeTime,
  type LiveChangeEntry,
} from "./previewSession";
import { discoverLqBinary, ensureCompanionLq } from "./lqClient";
import { runLivePreview } from "./lqRunner";
import {
  forgetOutline,
  getCachedChanges,
  getCachedNavigate,
  getCachedOutline,
  rememberOutline,
} from "./outlineProvider";
import { PreviewRoster } from "./previewRoster";
import { PreviewPanels } from "./previewPanels";
import { parseAuthorFilterMessage, parseChangeViewMessage, retainAuthors, type AuthorFilter, type ChangeViewMode } from "./changeView";
import { LyxOpener } from "./lyxOpen";
import {
  attachApproxLines,
  attachNavigateLines,
  dedupeNavigateLabels,
  scanLyxHeadingLines,
} from "./outlineNest";
import { LyxOutlineTreeProvider } from "./outlineTree";
import { escapeHostText, renderWebviewHtml } from "./webview";
import {
  LiveSelectionPersister,
  LiveSelectionStore,
  compactSelector,
  parseSelectMessage,
  resolveLiveSelectionPath,
  type LiveSelectionRecord,
} from "./liveSelection";

const VIEW_TYPE = "lyxPreview.live";

const roster = new PreviewRoster();
const DISK_FILE_REQUIRED = "Save this document as a .lyx file on disk to open LyX Preview.";

interface LiveSelectionHost {
  showOutlineGroup: (key: string) => Thenable<void> | undefined;
  selection: LiveSelectionStore;
  persistSelection: (record: LiveSelectionRecord | undefined, previewFile: string) => void;
  onSelectionChange: (record: LiveSelectionRecord | undefined) => void;
}

class LivePreviewPanel {
  private static readonly panels = new PreviewPanels<LivePreviewPanel>();
  private readonly disposables: vscode.Disposable[] = [];
  private readonly session = new PreviewSession();
  private pending = false;
  private disposed = false;
  private webviewReady = false;
  private abort: AbortController | undefined;
  private assetDir: string | undefined;
  private diskTimer: ReturnType<typeof setTimeout> | undefined;
  /** DL133 per-session view mode: default Tracked, reset when the panel closes. */
  private mode: ChangeViewMode = "tracked";
  private authors: AuthorFilter = null;
  /** Stable path identity for this preview (Windows-safe). */
  private readonly filePath: string;

  private constructor(
    private readonly panel: vscode.WebviewPanel,
    private document: vscode.TextDocument,
    private readonly outlineTree: LyxOutlineTreeProvider,
    private readonly host: LiveSelectionHost,
    private readonly resourceRoots: vscode.Uri[],
    private readonly onChangeFocus?: (entry: LiveChangeEntry | undefined) => void,
    token?: vscode.CancellationToken,
  ) {
    this.filePath = normalizeFsPath(document.uri.fsPath);
    if (LivePreviewPanel.panels.add(this, this.filePath)) roster.open(this.filePath);
    if (panel.active) {
      LivePreviewPanel.panels.activate(this);
      roster.activatePreview(this.filePath);
    }
    if (document.isDirty) this.session.markStale();
    if (token) this.disposables.push(token.onCancellationRequested(() => this.dispose()));
    this.panel.onDidDispose(() => this.dispose(), null, this.disposables);
    this.panel.onDidChangeViewState((e) => {
      if (e.webviewPanel.active) {
        LivePreviewPanel.panels.activate(this);
        roster.activatePreview(this.filePath);
        this.syncOutline();
      } else {
        LivePreviewPanel.panels.deactivate(this);
        roster.markPreviewInactive(this.filePath);
      }
    }, null, this.disposables);
    this.panel.webview.onDidReceiveMessage(async (msg: unknown) => {
      if (msg && typeof msg === "object" && "type" in msg && msg.type === "openOutlineGroup"
        && "group" in msg && typeof msg.group === "string") {
        if (!roster.showsOutline(this.filePath)) {
          roster.activatePreview(this.filePath);
          this.syncOutline();
        }
        try {
          await this.host.showOutlineGroup(msg.group);
        } catch {
          void vscode.window.showWarningMessage("Could not open the Outline group. Open LyX Outline in the Explorer to browse this document.");
        }
        return;
      }
      const mode = parseChangeViewMessage(msg);
      if (mode) {
        this.setMode(mode);
        return;
      }
      const authors = parseAuthorFilterMessage(msg);
      if (authors !== undefined) {
        this.authors = retainAuthors(authors, this.session.lastValid?.changes ?? []);
        return;
      }
      if (msg !== null && typeof msg === "object" && (msg as { type?: unknown }).type === "ready") {
        this.webviewReady = true;
        return;
      }
      if (msg !== null && typeof msg === "object" && (msg as { type?: unknown }).type === "changeFocus") {
        const id = (msg as { id?: unknown }).id;
        const anchorId = typeof id === "string" && id ? id : undefined;
        const entry = anchorId
          ? this.session.lastValid?.changes.find((c) => c.anchorId === anchorId)
          : undefined;
        this.onChangeFocus?.(entry);
      }
      const select = parseSelectMessage(msg);
      if (select) {
        if (select.id === null) {
          this.host.selection.clear();
          this.publishSelection(undefined);
          return;
        }
        const render = this.session.lastValid;
        if (!render) return;
        const record = this.host.selection.applySelect(
          render.tokens,
          select.id,
          select.selectedText,
          select.multi,
          {
            file: this.filePath,
            diskHash: render.source.diskHash,
            stale: this.session.stale || this.document.isDirty,
            mode: this.mode,
          },
        );
        this.publishSelection(record);
      }
    }, null, this.disposables);

    this.disposables.push(vscode.workspace.onDidSaveTextDocument((saved) => {
      const file = saved.uri.fsPath;
      if (sameFsPath(file, this.filePath)) {
        this.document = saved;
      } else {
        const selection = this.host.selection;
        const owner = selection.get();
        if (!owner || !selection.belongsToPreview(this.filePath) || !sameFsPath(file, owner.file)) return;
      }
      void this.refresh();
    }));

    this.disposables.push(vscode.workspace.onDidChangeTextDocument((change) => {
      if (!sameFsPath(change.document.uri.fsPath, this.filePath)) return;
      this.document = change.document;
      if (change.contentChanges.length === 0) return;
      if (!change.document.isDirty) {
        if (this.session.stale) void this.refresh();
        return;
      }
      this.session.markStale();
      // DL132 P2: update the stale banner without rebuilding the whole webview.
      if (this.webviewReady) {
        void this.panel.webview.postMessage({ type: "stale" });
      } else {
        this.paint();
      }
    }));

    const watcher = vscode.workspace.createFileSystemWatcher(
      new vscode.RelativePattern(vscode.Uri.file(dirname(this.filePath)), basename(this.filePath)),
    );
    this.disposables.push(watcher);
    const scheduleDiskRefresh = () => {
      if (this.diskTimer) clearTimeout(this.diskTimer);
      this.diskTimer = setTimeout(() => {
        this.diskTimer = undefined;
        if (this.isOpenDocDirty()) return;
        void this.refresh();
      }, 150);
    };
    watcher.onDidChange(scheduleDiskRefresh, this, this.disposables);
    watcher.onDidCreate(scheduleDiskRefresh, this, this.disposables);
    watcher.onDidDelete(scheduleDiskRefresh, this, this.disposables);

    this.paint();
    void this.refresh();
  }

  static resolve(
    document: vscode.TextDocument,
    panel: vscode.WebviewPanel,
    outlineTree: LyxOutlineTreeProvider,
    host: LiveSelectionHost,
    onChangeFocus?: (entry: LiveChangeEntry | undefined) => void,
    token?: vscode.CancellationToken,
  ): void {
    if (token?.isCancellationRequested) return;
    if (document.uri.scheme !== "file") {
      panel.title = titleFor(document);
      panel.webview.html = renderWebviewHtml({
        title: panel.title, stale: false, pending: false, error: DISK_FILE_REQUIRED,
      });
      return;
    }
    const roots = new Map<string, vscode.Uri>();
    for (const folder of vscode.workspace.workspaceFolders ?? []) {
      roots.set(folder.uri.toString(), folder.uri);
      addLqCacheRoot(roots, folder.uri.fsPath);
    }
    const docDir = dirname(document.uri.fsPath);
    roots.set(document.uri.toString(), vscode.Uri.file(docDir));
    addLqCacheRoot(roots, docDir);
    let walk = docDir;
    for (let i = 0; i < 8; i++) {
      const parent = dirname(walk);
      if (parent === walk) break;
      walk = parent;
      addLqCacheRoot(roots, walk);
    }
    addLqCacheRoot(roots, homedir());
    const resourceRoots = [...roots.values()];
    panel.webview.options = { enableScripts: true, localResourceRoots: resourceRoots };
    new LivePreviewPanel(panel, document, outlineTree, host, resourceRoots, onChangeFocus, token);
  }

  static find(path: string): LivePreviewPanel | undefined {
    return LivePreviewPanel.panels.find(path);
  }

  static active(): LivePreviewPanel | undefined { return LivePreviewPanel.panels.active(); }

  get documentUri(): vscode.Uri { return this.document.uri; }

  static modePanel(): LivePreviewPanel | undefined {
    const target = roster.modeTarget();
    return LivePreviewPanel.active() ?? (target ? LivePreviewPanel.find(target) : undefined);
  }

  /** Scroll the preview for the file the outline is showing (focus unchanged). */
  static scrollToId(id: string, filePath: string | undefined): void {
    if (!filePath) return;
    LivePreviewPanel.find(filePath)?.postScrollToId(id);
  }

  /** Switch the focused panel's view mode without re-running lq (DL133). */
  static setMode(mode: ChangeViewMode, target = LivePreviewPanel.modePanel()): void {
    target?.setMode(mode);
  }

  /**
   * Scroll a visible .lyx editor to `line` without focusing it.
   * Never calls showTextDocument / never sets selection (both steal focus).
   */
  static revealSourceLine(line: number | undefined, filePath: string | undefined): void {
    if (!filePath || typeof line !== "number" || !Number.isFinite(line)) return;
    const visible = vscode.window.visibleTextEditors.find((ed) =>
      sameFsPath(ed.document.uri.fsPath, filePath)
    );
    if (!visible) return;
    const doc = visible.document;
    const safe = Math.max(0, Math.min(Math.floor(line), Math.max(0, doc.lineCount - 1)));
    const range = doc.lineAt(safe).range;
    visible.revealRange(range, vscode.TextEditorRevealType.InCenterIfOutsideViewport);
  }

  private postScrollToId(id: string): void {
    if (!id) return;
    void this.panel.webview.postMessage({ type: "scrollToId", id });
  }

  private isOpenDocDirty(filePath = this.filePath): boolean {
    const open = vscode.workspace.textDocuments.find((d) => sameFsPath(d.uri.fsPath, filePath));
    return open?.isDirty ?? false;
  }

  private publishOutline(
    entries: { level: number; number: string; text: string; id: string }[],
    navigate?: import("./previewSession").LiveNavigate,
    changes?: LiveChangeEntry[],
  ): void {
    const lines = this.document.getText().split(/\r?\n/);
    const withLines = attachApproxLines(entries, lines);
    const rawNav = navigate ?? this.session.lastValid?.navigate;
    const nav = rawNav
      ? attachNavigateLines(dedupeNavigateLabels(rawNav), lines)
      : undefined;
    const cachedChanges = changes ?? this.session.lastValid?.changes;
    rememberOutline(this.filePath, entries, nav, cachedChanges);
    if (roster.showsOutline(this.filePath)) {
      this.outlineTree.refresh(this.filePath, withLines, nav, cachedChanges);
    }
  }

  /** Push this file’s outline into the tree (this panel is the outline target). */
  syncOutline(): void {
    const render = this.session.lastValid;
    if (render) {
      this.publishOutline(render.outline, render.navigate, render.changes);
      return;
    }
    this.publishOutline(scanLyxHeadingLines(this.document.getText().split(/\r?\n/)), undefined);
  }

  private async refresh(): Promise<void> {
    if (this.disposed) return;
    const generation = this.session.nextGeneration();
    this.abort?.abort();
    const abort = new AbortController();
    this.abort = abort;
    this.pending = true;
    this.paint();
    const timeoutMs = vscode.workspace.getConfiguration("lyx-preview", this.document.uri).get<number>("timeoutMs") ?? 30000;
    let assetDir: string | undefined;
    let previousAssetDir: string | undefined;
    try {
      await ensureCompanionLq(this.document.uri);
      if (this.disposed || abort.signal.aborted) return;
      const lqPath = discoverLqBinary(this.document.uri);
      assetDir = mkdtempSync(join(tmpdir(), "lyx-preview-"));
      const render = await runLivePreview(
        lqPath, this.filePath, timeoutMs, abort.signal, undefined, undefined, undefined, assetDir,
      );
      if (abort.signal.aborted || generation !== this.session.generation) return;
      if (!this.session.applySuccess(generation, render)) return;
      previousAssetDir = this.assetDir;
      this.assetDir = assetDir;
      this.panel.webview.options = {
        enableScripts: true,
        localResourceRoots: [...this.resourceRoots, vscode.Uri.file(assetDir)],
      };
      this.authors = retainAuthors(this.authors, render.changes);
      // A successful render reflects the saved file; keep the banner when the
      // editor buffer still differs (edits during the render) — DL132 P2.
      this.session.stale = this.document.isDirty;
      this.publishOutline(render.outline, render.navigate, render.changes);
      const rec = this.host.selection.get();
      if (!rec || this.host.selection.belongsToPreview(this.filePath)) {
        this.publishSelection(
          rec
            ? this.host.selection.rematch(
              render.tokens,
              this.filePath,
              render.source.diskHash,
              this.session.stale,
            )
            : undefined,
        );
      }
      this.pending = false;
      this.paint();
    } catch (error) {
      if (abort.signal.aborted || generation !== this.session.generation) return;
      if (!this.session.applyFailure(generation)) return;
      this.pending = false;
      // Still populate Explorer outline from the buffer when lq fails.
      this.publishOutline(scanLyxHeadingLines(this.document.getText().split(/\r?\n/)), undefined);
      const message = error instanceof AdapterError
        ? error.message
        : error instanceof Error ? error.message : String(error);
      this.paint(message);
    } finally {
      if (this.abort === abort) this.abort = undefined;
      removePreviewAssets(previousAssetDir);
      if (assetDir !== this.assetDir) removePreviewAssets(assetDir);
    }
  }

  private publishSelection(record: LiveSelectionRecord | undefined): void {
    if (record && this.isOpenDocDirty(record.file)) {
      record = this.host.selection.markStale(record.file);
    }
    this.host.onSelectionChange(record);
    this.host.persistSelection(record, this.filePath);
  }

  private paint(error?: string): void {
    this.webviewReady = false;
    this.panel.title = titleFor(this.document);
    const html = this.session.lastValid
      ? rewriteLocalImages(this.session.lastValid.html, this.panel.webview)
      : undefined;
    const render = this.session.lastValid && html
      ? { ...this.session.lastValid, html }
      : this.session.lastValid;
    const bust = render?.source.diskHash ?? `err-${Date.now()}`;
    const nonce = randomBytes(16).toString("base64url");
    this.panel.webview.html = renderWebviewHtml({
      title: this.panel.title,
      stale: this.session.stale,
      pending: this.pending,
      mode: this.mode,
      authors: this.authors,
      error,
      render,
      imgCsp: `${this.panel.webview.cspSource} data:`,
      scriptNonce: nonce,
      scriptCsp: `'nonce-${nonce}'`,
    }).replace("<head>", `<head>\n<!-- lyx-live ${bust} -->`);
  }

  private setMode(mode: ChangeViewMode): void {
    if (this.disposed) return;
    this.mode = mode;
    if (this.webviewReady) {
      void this.panel.webview.postMessage({ type: "setMode", mode });
    } else {
      // Panel is still pending/repainting — the next paint bakes this mode.
      this.paint();
    }
  }

  private dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    if (this.diskTimer) clearTimeout(this.diskTimer);
    this.abort?.abort();
    this.abort = undefined;
    removePreviewAssets(this.assetDir);
    this.assetDir = undefined;
    const wasActive = LivePreviewPanel.active() === this;
    const ownedOutline = roster.showsOutline(this.filePath);
    const lastPanel = LivePreviewPanel.panels.remove(this);
    const ed = vscode.window.activeTextEditor;
    const activeLyx = ed?.document.fileName.toLowerCase().endsWith(".lyx")
      ? ed.document.uri.fsPath
      : undefined;
    const next = lastPanel ? roster.close(this.filePath, activeLyx) : undefined;
    if (lastPanel) forgetOutline(this.filePath);
    const rec = this.host.selection.get();
    if (lastPanel && (!rec || this.host.selection.belongsToPreview(this.filePath))) {
      this.host.selection.clear();
      this.host.persistSelection(undefined, this.filePath);
      this.host.onSelectionChange(undefined);
    }
    if (wasActive || ownedOutline) this.onChangeFocus?.(undefined);
    if (!lastPanel) {
      if (roster.showsOutline(this.filePath)) LivePreviewPanel.find(this.filePath)?.syncOutline();
      for (const d of this.disposables) d.dispose();
      return;
    }
    if (next) {
      const other = LivePreviewPanel.find(next.path);
      if (other) other.syncOutline();
      else refreshOutlineForPath(this.outlineTree, next.path);
    } else {
      this.outlineTree.clear();
    }
    for (const d of this.disposables) d.dispose();
  }
}

function removePreviewAssets(dir: string | undefined): void {
  if (dir) void rm(dir, { recursive: true, force: true, maxRetries: 3 }).catch(() => {});
}

function addLqCacheRoot(roots: Map<string, vscode.Uri>, dir: string): void {
  const lq = join(dir, ".lq");
  roots.set(lq, vscode.Uri.file(lq));
}

const ESCAPED_IMAGE_PATH_CHARACTERS: Record<string, string> = {
  "&amp;": "&", "&lt;": "<", "&gt;": ">", "&quot;": '"', "&#39;": "'",
};

function rewriteLocalImages(html: string, webview: vscode.Webview): string {
  return html.replace(/<img\b[^>]*>/gi, (tag) => {
    const fp = /data-filepath="([^"]*)"/.exec(tag)?.[1];
    if (!fp) return tag;
    const decoded = fp.replace(/&(?:amp|lt|gt|quot|#39);/g, entity => ESCAPED_IMAGE_PATH_CHARACTERS[entity]);
    const uri = webview.asWebviewUri(vscode.Uri.file(decoded)).toString();
    const src = ` src="${escapeHostText(uri)}"`;
    if (/\ssrc="/.test(tag)) return tag.replace(/\ssrc="[^"]*"/, () => src);
    return tag.replace(/^<img/i, opening => opening + src);
  });
}

function titleFor(document: vscode.TextDocument): string {
  const name = document.fileName.split(/[/\\]/).pop() ?? document.fileName;
  return `LyX Preview: ${name}`;
}

/** Prefer the invoking editor's resource; never use the outline's sticky focus. */
function commandDocumentUri(uri?: vscode.Uri): vscode.Uri | undefined {
  if (uri instanceof vscode.Uri) return uri;
  const input = vscode.window.tabGroups.activeTabGroup.activeTab?.input;
  if (input instanceof vscode.TabInputText) return input.uri;
  if (input instanceof vscode.TabInputCustom && input.viewType === VIEW_TYPE) return input.uri;
  return LivePreviewPanel.active()?.documentUri;
}

function refreshOutlineForPath(
  outlineTree: LyxOutlineTreeProvider,
  filePath: string,
  doc?: vscode.TextDocument,
): void {
  const document = doc ?? vscode.workspace.textDocuments.find((d) =>
    sameFsPath(d.uri.fsPath, filePath)
  );
  if (document && document.fileName.toLowerCase().endsWith(".lyx")) {
    const lines = document.getText().split(/\r?\n/);
    const live = getCachedOutline(document.uri.fsPath);
    const outline = live && live.length > 0
      ? attachApproxLines(live, lines)
      : scanLyxHeadingLines(lines);
    const cachedNav = getCachedNavigate(document.uri.fsPath);
    const navigate = cachedNav
      ? attachNavigateLines(dedupeNavigateLabels(cachedNav), lines)
      : undefined;
    outlineTree.refresh(
      document.uri.fsPath,
      outline,
      navigate,
      getCachedChanges(document.uri.fsPath),
    );
    return;
  }
  const live = getCachedOutline(filePath);
  if (live && live.length > 0) {
    outlineTree.refresh(
      filePath,
      live,
      getCachedNavigate(filePath),
      getCachedChanges(filePath),
    );
    return;
  }
  outlineTree.clear();
}

export function activate(context: vscode.ExtensionContext): void {
  const outlineTree = new LyxOutlineTreeProvider();
  const treeView = vscode.window.createTreeView("lyxPreview.outline", {
    treeDataProvider: outlineTree,
    showCollapseAll: true,
  });
  const changeStatus = vscode.window.createStatusBarItem(vscode.StatusBarAlignment.Right, 100);
  const selectStatus = vscode.window.createStatusBarItem(vscode.StatusBarAlignment.Right, 101);
  const selection = new LiveSelectionStore();
  const persister = new LiveSelectionPersister();
  const persistSelection = (
    record: LiveSelectionRecord | undefined,
    previewFile: string,
  ): void => {
    persister.persist(resolveLiveSelectionPath(previewFile), record);
  };
  const onSelectionChange = (record: LiveSelectionRecord | undefined): void => {
    if (!record) {
      selectStatus.hide();
      return;
    }
    selectStatus.text = `Selection: ${compactSelector(record)}`;
    selectStatus.tooltip = record.selector;
    selectStatus.show();
  };
  const host: LiveSelectionHost = {
    selection, persistSelection, onSelectionChange,
    showOutlineGroup(key) {
      const group = outlineTree.rootGroup(key);
      return group && treeView.reveal(group, { focus: true, select: true, expand: 1 });
    },
  };
  context.subscriptions.push(vscode.workspace.onDidChangeTextDocument((change) => {
    const previewFile = selection.previewFile;
    if (!previewFile || change.contentChanges.length === 0) return;
    const previous = selection.get();
    const record = selection.markStale(change.document.uri.fsPath);
    if (record && record !== previous) {
      onSelectionChange(record);
      persistSelection(record, previewFile);
    }
  }));
  const lyxOpener = new LyxOpener({
    readSetting: () => vscode.workspace.getConfiguration("lyx-preview").get<string>("lyxPath") ?? "",
    pickExecutable: async () => {
      const picked = await vscode.window.showOpenDialog({
        title: "Select the LyX application", openLabel: "Use LyX",
        canSelectMany: false, canSelectFiles: true, canSelectFolders: process.platform === "darwin",
        ...(process.platform === "win32" ? { filters: { "LyX executable": ["exe"] } } : {}),
      });
      return picked?.[0]?.fsPath;
    },
    rememberExecutable: (path) => vscode.workspace.getConfiguration("lyx-preview")
      .update("lyxPath", path, vscode.ConfigurationTarget.Global),
  });
  const onLiveChangeFocus = (entry: LiveChangeEntry | undefined): void => {
    if (!entry) {
      changeStatus.hide();
      return;
    }
    const time = formatChangeTime(entry.ts);
    changeStatus.text = `Changed by ${entry.author}${time ? ` on ${time}` : ""}`;
    changeStatus.show();
  };

  /** Prefer Preview outline/navigate ids (match preview HTML); fall back to buffer scan. */
  const refreshTreeForDoc = (doc: vscode.TextDocument | undefined) => {
    if (!doc || !doc.fileName.toLowerCase().endsWith(".lyx")) return;
    refreshOutlineForPath(outlineTree, doc.uri.fsPath, doc);
  };

  context.subscriptions.push(
    treeView,
    changeStatus,
    selectStatus,
    vscode.window.registerCustomEditorProvider(VIEW_TYPE, {
      resolveCustomTextEditor: (document, panel, token) => {
        LivePreviewPanel.resolve(document, panel, outlineTree, host, onLiveChangeFocus, token);
      },
    }, { webviewOptions: { retainContextWhenHidden: true, enableFindWidget: true } }),
    vscode.workspace.onDidChangeConfiguration((e) => {
      if (e.affectsConfiguration("lyx-preview.lyxPath")) lyxOpener.invalidate();
      if (e.affectsConfiguration("lyx-preview.lqPath")) {
        void ensureCompanionLq().catch(() => {});
      }
    }),
    vscode.commands.registerCommand("lyx-preview.open", async (uri?: vscode.Uri) => {
      const target = commandDocumentUri(uri);
      if (!target || !target.fsPath.toLowerCase().endsWith(".lyx")) {
        void vscode.window.showWarningMessage("Open a .lyx document before opening LyX Preview.");
        return;
      }
      if (target.scheme !== "file") {
        void vscode.window.showWarningMessage(DISK_FILE_REQUIRED);
        return;
      }
      await vscode.commands.executeCommand("vscode.openWith", target, VIEW_TYPE, { viewColumn: vscode.ViewColumn.Active });
    }),
    vscode.commands.registerCommand("lyx-preview.openInLyx", async (uri?: vscode.Uri) => {
      try {
        const target = commandDocumentUri(uri);
        if (!target) {
          void vscode.window.showWarningMessage("Open a .lyx document or LyX Preview before opening it in LyX.");
          return;
        }
        if (target.scheme !== "file" || vscode.env.uiKind !== vscode.UIKind.Desktop || Boolean(vscode.env.remoteName)) {
          throw new Error("Open in LyX requires desktop VS Code with a local document. Save a local .lyx copy to use this action.");
        }
        const document = await vscode.workspace.openTextDocument(target);
        await lyxOpener.open(document);
      } catch (error) {
        void vscode.window.showErrorMessage(error instanceof Error ? error.message : String(error));
      }
    }),
    vscode.commands.registerCommand("lyx-preview.viewOriginal", () => {
      LivePreviewPanel.setMode("original");
    }),
    vscode.commands.registerCommand("lyx-preview.viewTracked", () => {
      LivePreviewPanel.setMode("tracked");
    }),
    vscode.commands.registerCommand("lyx-preview.viewClean", () => {
      LivePreviewPanel.setMode("clean");
    }),
    vscode.commands.registerCommand("lyx-preview.changeView", async () => {
      // Compatibility for existing shortcuts; the visible control is inside Preview.
      const target = LivePreviewPanel.modePanel();
      const picked = await vscode.window.showQuickPick(
        [
          { label: "Original", description: "Show the document before the changes", mode: "original" },
          { label: "Tracked", description: "Show insertions and deletions with markup (default)", mode: "tracked" },
          { label: "Clean", description: "Show the document after accepting all changes", mode: "clean" },
        ] as (vscode.QuickPickItem & { mode: ChangeViewMode })[],
        { placeHolder: "Tracked-change view" },
      );
      if (picked) LivePreviewPanel.setMode(picked.mode, target);
    }),
    vscode.commands.registerCommand(
      "lyx-preview.revealOutline",
      async (id: string, line?: number) => {
        roster.beginOutlineClick();
        try {
          const target = roster.scrollTarget();
          LivePreviewPanel.scrollToId(id, target);
          LivePreviewPanel.revealSourceLine(line, target);
          // TreeItem commands can still move focus; put it back on LyX Outline.
          await vscode.commands.executeCommand("lyxPreview.outline.focus");
        } finally {
          setTimeout(() => roster.endOutlineClick(), 0);
        }
      },
    ),
    vscode.window.onDidChangeActiveTextEditor((ed) => {
      if (!ed || !ed.document.fileName.toLowerCase().endsWith(".lyx")) return;
      if (!roster.activateEditor(ed.document.uri.fsPath)) return;
      refreshTreeForDoc(ed.document);
    }),
  );

  refreshTreeForDoc(vscode.window.activeTextEditor?.document);
  // Missing lq is shown when Preview renders; external Open in LyX works independently.
  void ensureCompanionLq().catch(() => {});
}

export function deactivate(): void {
  // Webview panels dispose through VS Code.
}
