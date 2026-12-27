import { homedir } from "node:os";
import { dirname, join } from "node:path";
import { randomBytes } from "node:crypto";
import * as vscode from "vscode";
import { changeById } from "./previewChanges";
import { normalizeFsPath, sameFsPath } from "./fsPath";
import {
  formatChangeTime,
  type LiveChangeEntry,
  type LiveRender,
} from "./previewSession";
import { ensureCompanionLq } from "./lqClient";
import { PreviewDocument, previewProcesses } from "./previewDocument";
import {
  forgetOutline,
  getCachedNavigation,
  rememberOutline,
} from "./outlineProvider";
import { PreviewRoster } from "./previewRoster";
import { PreviewPanels } from "./previewPanels";
import { isChangeViewMode, parseAuthorFilterMessage, parseChangeViewMessage, retainAuthors, type AuthorFilter, type ChangeViewMode } from "./changeView";
import { LyxOpener } from "./lyxOpen";
import {
  locateOutline,
  scanLyxHeadingLines,
} from "./outlineNest";
import { LyxOutlineTreeProvider } from "./outlineTree";
import { escapeHostText, recoveryWarning, renderWebviewHtml } from "./webview";
import { decodePreviewText, type PageUpdate } from "./previewUpdate";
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
  private readonly preview: PreviewDocument;
  private get document(): vscode.TextDocument { return this.preview.document; }
  private get session() { return this.preview.session; }
  private disposed = false;
  private webviewReady = false;
  private deferredPaint = false;
  private assetRoot?: string;
  private page = 0;
  private htmlPage = 0;
  private textTimer?: ReturnType<typeof setTimeout>;
  private pendingScroll?: string;
  /** DL133 per-session view mode: default Tracked, reset when the panel closes. */
  private mode: ChangeViewMode = "tracked";
  private authors: AuthorFilter = null;
  /** Stable path identity for this preview (Windows-safe). */
  private readonly filePath: string;

  private constructor(
    private readonly panel: vscode.WebviewPanel,
    document: vscode.TextDocument,
    private readonly outlineTree: LyxOutlineTreeProvider,
    private readonly host: LiveSelectionHost,
    private readonly resourceRoots: vscode.Uri[],
    private readonly onChangeFocus?: (entry: LiveChangeEntry | undefined) => void,
    token?: vscode.CancellationToken,
  ) {
    this.filePath = normalizeFsPath(document.uri.fsPath);
    this.preview = LivePreviewPanel.find(this.filePath)?.preview ?? new PreviewDocument(document, host.selection);
    if (LivePreviewPanel.panels.add(this, this.filePath)) roster.open(this.filePath);
    if (panel.active) {
      LivePreviewPanel.panels.activate(this);
      roster.activatePreview(this.filePath);
    }
    if (token) this.disposables.push(token.onCancellationRequested(() => this.dispose()));
    this.panel.onDidDispose(() => this.dispose(), null, this.disposables);
    this.panel.onDidChangeViewState((e) => {
      if (e.webviewPanel.visible && this.deferredPaint) this.paint();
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
      // The previous webview can still post after repaint. Token IDs and
      // change ordinals describe the page that created them.
      if (this.disposed || this.deferredPaint || !msg || typeof msg !== "object" || !("page" in msg) || !("type" in msg)) return;
      if (msg.page !== String(this.page)) {
        // A reload starts with the last complete webview.html, before
        // subsequent text updates. Repaint with the latest saved page.
        if (msg.type === "ready" && msg.page === String(this.htmlPage)) this.paint();
        return;
      }
      if (msg.type === "repaint" && this.textTimer) {
        this.paint();
        return;
      }
      if (msg.type === "openOutlineGroup"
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
      if (msg.type === "ready") {
        // A mode change can cross the save that invalidated the old page.
        if (this.textTimer && "mode" in msg && isChangeViewMode(msg.mode)) this.mode = msg.mode;
        this.stopTextUpdate();
        this.webviewReady = true;
        if (this.pendingScroll && this.session.lastValid) {
          this.postScrollToId(this.pendingScroll);
          this.pendingScroll = undefined;
        }
        // A save may have started while the previous page was still loading.
        if (this.preview.pending && this.session.lastValid) {
          void this.panel.webview.postMessage({ type: "pending" });
        }
        return;
      }
      if (msg.type === "changeFocus") {
        const id = (msg as { id?: unknown }).id;
        const anchorId = typeof id === "string" && id ? id : undefined;
        const changes = this.session.lastValid?.changes;
        const entry = changes && anchorId ? changeById(changes, anchorId) : undefined;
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
        const previous = this.host.selection.get();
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
        // A late event from a replaced webview can refer to an unknown token.
        if (record !== previous) this.publishSelection(record);
      }
    }, null, this.disposables);

    this.disposables.push(this.preview.attach((event, first, update) => {
      if (this.disposed) return;
      const render = this.session.lastValid;
      if (event === "pending" && render) {
        if (first && host.selection.belongsToPreview(this.filePath)) {
          const record = host.selection.get();
          if (record && !record.stale && this.preview.savedSinceRender(record.file)) this.publishSelection(record);
        }
        if (this.webviewReady) void this.panel.webview.postMessage({ type: "pending" });
        return;
      }
      if (event === "failed" && render) {
        // Keep the page, its Outline and all disclosure and scroll state.
        if (this.webviewReady) {
          void this.panel.webview.postMessage({ type: "error", message: this.preview.error });
        } else {
          this.paint();
        }
        return;
      }
      if (event === "stale" && this.webviewReady) {
        void this.panel.webview.postMessage({ type: "stale" });
        return;
      }
      if (render && (event === "rendered" || event === "attached")) {
        // VS Code reloads webview content when localResourceRoots change.
        // Grant this document's private parent once for all generations.
        const root = this.preview.assetRoot;
        if (root && root !== this.assetRoot) {
          this.panel.webview.options = {
            enableScripts: true,
            localResourceRoots: [...this.resourceRoots, vscode.Uri.file(root)],
          };
          this.assetRoot = root;
        }
        this.authors = retainAuthors(this.authors, render.changes);
        if (first) {
          this.publishOutline(render);
          const selection = this.host.selection;
          if (!selection.get() || selection.belongsToPreview(this.filePath)) {
            this.publishSelection(selection.get());
          }
        } else if (event === "attached" && this.panel.active) {
          this.syncOutline();
        }
      } else if (first && event === "failed") {
        this.syncOutline();
      }
      if (update && this.canPatch()) this.updatePage(update);
      else this.paint();
    }, () => this.canPatch()));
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
    if (!this.webviewReady || !this.session.lastValid) {
      this.pendingScroll = id;
      return;
    }
    void this.panel.webview.postMessage({ type: "scrollToId", id });
  }

  private isOpenDocDirty(filePath = this.filePath): boolean {
    const open = vscode.workspace.textDocuments.find((d) => sameFsPath(d.uri.fsPath, filePath));
    return open?.isDirty ?? false;
  }

  private publishOutline(render: LiveRender): void {
    const { outline, navigate } = locateOutline(
      render.outline, render.navigate, () => this.document.getText().split(/\r?\n/),
    );
    rememberOutline(this.filePath, outline, navigate, render.changes);
    if (roster.showsOutline(this.filePath)) {
      this.outlineTree.refresh(this.filePath, outline, navigate, render.changes);
    }
  }

  /** A successful render owns its outline, including an empty one. */
  syncOutline(): void {
    if (!roster.showsOutline(this.filePath)) return;
    const cached = getCachedNavigation(this.filePath);
    if (cached) {
      this.outlineTree.refresh(this.filePath, cached.outline, cached.navigate, cached.changes);
    } else if (this.session.lastValid) {
      this.publishOutline(this.session.lastValid);
    } else {
      this.outlineTree.refresh(this.filePath, bufferHeadings(this.document));
    }
  }

  private publishSelection(record: LiveSelectionRecord | undefined): void {
    if (record && (this.preview.savedSinceRender(record.file) || this.isOpenDocDirty(record.file))) {
      record = this.host.selection.markStale(record.file);
    }
    this.host.onSelectionChange(record);
    this.host.persistSelection(record, this.filePath);
  }

  private canPatch(): boolean {
    return this.webviewReady && this.panel.visible !== false;
  }

  private updatePage(update: PageUpdate): void {
    const base = String(this.page);
    const page = ++this.page;
    this.webviewReady = false;
    // A successful post only confirms delivery to VS Code. Wait for
    // acknowledgement from the actual page before sending more updates.
    const fallback = () => {
      if (!this.disposed && this.page === page && !this.webviewReady) this.paint();
    };
    this.textTimer = setTimeout(fallback, 1500);
    void this.panel.webview.postMessage({
      type: "refreshText", base, page: String(page), mode: this.mode,
      ...update,
      selected: (update.reviewers || update.reviewerEdit) && this.authors,
      edits: update.edits.map(edit => edit.image ? {
        ...edit, src: this.panel.webview.asWebviewUri(vscode.Uri.file(edit.after)).toString(),
      } : edit),
      stale: this.session.stale, warning: recoveryWarning(this.session.lastValid),
    }).then(delivered => { if (!delivered) fallback(); }, fallback);
  }

  private stopTextUpdate(): void {
    clearTimeout(this.textTimer);
    this.textTimer = undefined;
  }

  private paint(): void {
    this.stopTextUpdate();
    this.webviewReady = false;
    this.panel.title = titleFor(this.document);
    if (this.panel.visible === false) {
      // A hidden split keeps its live page until that page needs replacing.
      // Release the old document once and paint the latest one on reveal.
      if (this.deferredPaint) return;
      this.deferredPaint = true;
      if (this.htmlPage) {
        this.panel.webview.html = `<!doctype html><meta http-equiv="Content-Security-Policy" content="default-src 'none'">`;
      }
      return;
    }
    this.deferredPaint = false;
    this.htmlPage = ++this.page;
    const html = this.session.lastValid
      ? rewriteLocalImages(this.session.lastValid.html, this.panel.webview)
      : undefined;
    const render = this.session.lastValid && html
      ? { ...this.session.lastValid, html }
      : this.session.lastValid;
    const nonce = randomBytes(16).toString("base64url");
    this.panel.webview.html = renderWebviewHtml({
      title: this.panel.title,
      stale: this.session.stale,
      pending: this.preview.pending,
      mode: this.mode,
      authors: this.authors,
      error: this.preview.error,
      render,
      imgCsp: `${this.panel.webview.cspSource} data:`,
      scriptNonce: nonce,
      page: this.page,
      scriptCsp: `'nonce-${nonce}'`,
    });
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
    this.stopTextUpdate();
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

function addLqCacheRoot(roots: Map<string, vscode.Uri>, dir: string): void {
  const lq = join(dir, ".lq");
  roots.set(lq, vscode.Uri.file(lq));
}

function rewriteLocalImages(html: string, webview: vscode.Webview): string {
  return html.replace(/<img\b[^>]*>/gi, (tag) => {
    const fp = /data-filepath="([^"]*)"/.exec(tag)?.[1];
    if (!fp) return tag;
    const decoded = decodePreviewText(fp);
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

const bufferCache = new WeakMap<vscode.TextDocument, {
  version: number;
  entries: ReturnType<typeof scanLyxHeadingLines>;
}>();

function bufferHeadings(doc: vscode.TextDocument) {
  const previous = bufferCache.get(doc);
  if (previous && previous.version === doc.version) return previous.entries;
  const entries = scanLyxHeadingLines(doc.getText());
  bufferCache.set(doc, { version: doc.version, entries });
  return entries;
}

function refreshOutlineForPath(
  outlineTree: LyxOutlineTreeProvider,
  filePath: string,
  doc?: vscode.TextDocument,
): void {
  const panel = LivePreviewPanel.find(filePath);
  if (panel) return panel.syncOutline();
  const document = doc ?? vscode.workspace.textDocuments.find(d =>
    sameFsPath(d.uri.fsPath, filePath)
  );
  if (document && document.fileName.toLowerCase().endsWith(".lyx")) {
    outlineTree.refresh(document.uri.fsPath, bufferHeadings(document));
  } else {
    outlineTree.clear();
  }
}

let selectionFiles: LiveSelectionPersister | undefined;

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
  selectionFiles = persister;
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
      const managed = e.affectsConfiguration("lyx-preview.lqPath");
      if (managed || e.affectsConfiguration("lyx-preview.unmanagedLqPath")) previewProcesses.close();
      if (managed) void ensureCompanionLq().catch(() => {});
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

export function deactivate(): Promise<void> | undefined {
  previewProcesses.dispose();
  const files = selectionFiles;
  selectionFiles = undefined;
  return files?.dispose();
}
