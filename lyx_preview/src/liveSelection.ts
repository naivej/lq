/** Preview selection record (DL134 / DL059). On-disk JSON only. */

import { randomUUID } from "node:crypto";
import { mkdir, readFile, rename, unlink, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { sameFsPath } from "./fsPath";
import { tokenById, type LiveTokens } from "./previewTokens";
import { isSavedSourceLine, type LiveToken, type LiveTokenBundle, type LiveTokenVia } from "./previewSession";

export const LQSEL_FILENAME = "lqsel.json";

export type LiveViewMode = "original" | "tracked" | "clean";

/** Published pointer. Not a mutation selector. */
export interface LiveSelectionRecord {
  file: string;
  diskHash: string;
  stale: boolean;
  mode: LiveViewMode;
  selector: string;
  selectedText: string;
  changeId: string | null;
  multi: boolean;
  capturedAt: string;
  /** One-based line in the saved revision identified by `diskHash`. */
  line?: number;
  /** Present when `file` is an included child shown via a parent Include (DL136). */
  via?: LiveTokenVia;
}

export interface SelectMessage {
  /** `null` = dismiss pointer (J4 C: focused click, no mapped owner). */
  id: string | null;
  selectedText: string;
  multi: boolean;
}

export function parseSelectMessage(msg: unknown): SelectMessage | undefined {
  if (msg === null || typeof msg !== "object") return undefined;
  const m = msg as Record<string, unknown>;
  if (m.type !== "select") return undefined;
  if (m.id === null) return { id: null, selectedText: "", multi: false };
  if (typeof m.id !== "string" || m.id.length === 0) return undefined;
  return {
    id: m.id,
    selectedText: typeof m.selectedText === "string" ? m.selectedText : "",
    multi: m.multi === true,
  };
}


/**
 * CommandInset tokens whose Preview pretty text is absent from `--text-only`
 * (marker-only). DL145 J2 / 1D-C: force empty selectedText → object read.
 */
export function isObjectOnlyCommandInsetSelector(selector: string): boolean {
  return /inset\[CommandInset\s+(citation|href|ref|pageref|vref|vpageref|formatted|eqref|nameref)\b/i
    .test(selector);
}

export function resolveSelection(
  tokens: LiveTokens,
  id: string,
  selectedText: string,
  multi: boolean,
  ctx: {
    file: string;
    diskHash: string;
    stale: boolean;
    mode: LiveViewMode;
    capturedAt?: string;
  },
): LiveSelectionRecord | undefined {
  const token = tokenById(tokens, id);
  if (!token) return undefined;
  const foreign = typeof token.bundle.file === "string" && token.bundle.file.length > 0;
  const file = foreign ? token.bundle.file! : ctx.file;
  const diskHash = foreign ? (token.bundle.diskHash ?? ctx.diskHash) : ctx.diskHash;
  // J3: stale tracks the edit-target file. Master dirtiness does not stale a child pointer.
  const stale = foreign ? false : ctx.stale;
  const text = isObjectOnlyCommandInsetSelector(token.bundle.selector) ? "" : selectedText;
  const record: LiveSelectionRecord = {
    file,
    diskHash,
    stale,
    mode: ctx.mode,
    selector: token.bundle.selector,
    selectedText: text,
    changeId: id.startsWith("change-") ? id : null,
    multi,
    capturedAt: ctx.capturedAt ?? new Date().toISOString(),
  };
  applyTokenLocation(record, token.bundle);
  return record;
}

function applyTokenLocation(record: LiveSelectionRecord, { line, via }: LiveTokenBundle): void {
  if (line === undefined) {
    delete record.line;
  } else {
    record.line = line;
  }
  if (via) {
    record.via = { file: via.file, selector: via.selector };
    if (via.line !== undefined) record.via.line = via.line;
  } else {
    delete record.via;
  }
}

function tokenEditFile(token: LiveToken, previewFile: string): string {
  return token.bundle.file ?? previewFile;
}

export function rematchSelection(
  previous: LiveSelectionRecord,
  tokens: LiveTokens,
  previewFile: string,
  previewDiskHash: string,
  stale: boolean,
): LiveSelectionRecord {
  const origin = previous.via;
  const sameOwner = (token: LiveToken) => {
    const { via } = token.bundle;
    // Change ordinals can be reused when a different child replaces an Include.
    // Match the target as well as the Include that exposed it.
    if (!sameFsPath(tokenEditFile(token, previewFile), previous.file)) return false;
    return !origin || Boolean(via && via.selector === origin.selector && sameFsPath(via.file, origin.file));
  };
  let match: LiveToken | undefined;
  if (previous.changeId) {
    const change = tokenById(tokens, previous.changeId);
    if (change && sameOwner(change)) match = change;
  } else {
    match = Array.isArray(tokens)
      ? tokens.find(t => t.bundle.selector === previous.selector && sameOwner(t))
      : tokens.findSelector(previous.selector, sameOwner);
  }
  if (!match) {
    const next = { ...previous, stale: true };
    delete next.line;
    if (previous.via) {
      const { file, selector } = previous.via;
      next.via = { file, selector };
    }
    return next;
  }
  const foreign = typeof match.bundle.file === "string" && match.bundle.file.length > 0;
  const file = foreign ? match.bundle.file! : previewFile;
  const diskHash = foreign ? (match.bundle.diskHash ?? previous.diskHash) : previewDiskHash;
  const next: LiveSelectionRecord = {
    ...previous,
    file,
    diskHash,
    stale: foreign ? false : stale,
    selector: match.bundle.selector,
    changeId: match.id.startsWith("change-") ? match.id : null,
  };
  applyTokenLocation(next, match.bundle);
  return next;
}

export class LiveSelectionStore {
  private current: { record: LiveSelectionRecord; previewFile: string } | undefined;

  get(): LiveSelectionRecord | undefined {
    return this.current?.record;
  }

  set(record: LiveSelectionRecord | undefined, previewFile?: string): void {
    this.current = record ? { record, previewFile: previewFile ?? record.via?.file ?? record.file } : undefined;
  }

  belongsToPreview(file: string): boolean {
    return this.current !== undefined && sameFsPath(this.current.previewFile, file);
  }

  get previewFile(): string | undefined {
    return this.current?.previewFile;
  }

  applySelect(
    tokens: LiveTokens,
    id: string,
    selectedText: string,
    multi: boolean,
    ctx: {
      file: string;
      diskHash: string;
      stale: boolean;
      mode: LiveViewMode;
      capturedAt?: string;
    },
  ): LiveSelectionRecord | undefined {
    const next = resolveSelection(tokens, id, selectedText, multi, ctx);
    if (next) this.set(next, ctx.file);
    return this.get();
  }

  /**
   * Mark stale when the previewed master buffer is dirty.
   * Foreign (included-child) pointers are left alone (DL136 J3).
   */
  markStale(previewFile?: string): LiveSelectionRecord | undefined {
    const current = this.current;
    if (!current) return undefined;
    if (!current.record.stale && (!previewFile || sameFsPath(current.record.file, previewFile))) {
      current.record = { ...current.record, stale: true };
    }
    return current.record;
  }

  rematch(
    tokens: LiveTokens,
    file: string,
    diskHash: string,
    stale: boolean,
  ): LiveSelectionRecord | undefined {
    const current = this.current;
    if (!current) return undefined;
    current.record = rematchSelection(current.record, tokens, file, diskHash, stale);
    return current.record;
  }

  clear(): void {
    this.current = undefined;
  }
}

export function formatLiveSelectionJson(record: LiveSelectionRecord): string {
  return `${JSON.stringify(record, null, 2)}\n`;
}

export function compactSelector(record: LiveSelectionRecord): string {
  let text = record.selector;
  if (record.multi) text += " +";
  if (record.via) text += " via";
  return text;
}

/** `lqsel.json` next to the previewed `.lyx` (DL146). Not under `.lq`, not globalStorage. */
export function resolveLiveSelectionPath(previewedLyxPath: string): string {
  return join(dirname(previewedLyxPath), LQSEL_FILENAME);
}

export function parseLiveSelectionJson(raw: string): LiveSelectionRecord | undefined {
  let parsed: unknown;
  try {
    parsed = JSON.parse(raw);
  } catch {
    return undefined;
  }
  if (parsed === null || typeof parsed !== "object") return undefined;
  const o = parsed as Record<string, unknown>;
  if (typeof o.file !== "string" || typeof o.diskHash !== "string") return undefined;
  if (typeof o.stale !== "boolean") return undefined;
  if (o.mode !== "original" && o.mode !== "tracked" && o.mode !== "clean") return undefined;
  if (typeof o.selector !== "string" || o.selector.length === 0) return undefined;
  if (typeof o.selectedText !== "string") return undefined;
  if (typeof o.multi !== "boolean" || typeof o.capturedAt !== "string") return undefined;
  const line = o.line;
  if (line !== undefined && !isSavedSourceLine(line)) return undefined;
  const changeId = o.changeId === null ? null : typeof o.changeId === "string" ? o.changeId : null;
  let via: LiveTokenVia | undefined;
  if (o.via !== null && o.via !== undefined) {
    if (typeof o.via !== "object") return undefined;
    const v = o.via as Record<string, unknown>;
    if (typeof v.file !== "string" || v.file.length === 0) return undefined;
    if (typeof v.selector !== "string" || v.selector.length === 0) return undefined;
    via = { file: v.file, selector: v.selector };
    if (v.line !== undefined) {
      if (!isSavedSourceLine(v.line)) return undefined;
      via.line = v.line;
    }
  }
  const record: LiveSelectionRecord = {
    file: o.file,
    diskHash: o.diskHash,
    stale: o.stale,
    mode: o.mode,
    selector: o.selector,
    selectedText: o.selectedText,
    changeId,
    multi: o.multi,
    capturedAt: o.capturedAt,
  };
  if (via) record.via = via;
  if (line !== undefined) record.line = line;
  return record;
}

export async function writeLiveSelectionFile(
  path: string,
  record: LiveSelectionRecord,
): Promise<void> {
  await mkdir(dirname(path), { recursive: true });
  // Readers should see either complete revision, even while a selection is changing.
  const temporary = path + "." + randomUUID() + ".tmp";
  try {
    await writeFile(temporary, formatLiveSelectionJson(record), { encoding: "utf8", flag: "wx" });
    await rename(temporary, path);
  } catch (error) {
    await deleteLiveSelectionFile(temporary);
    throw error;
  }
}

export async function deleteLiveSelectionFile(path: string): Promise<void> {
  try {
    await unlink(path);
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === "ENOENT") return;
    throw error;
  }
}

/** The extension publishes one selection, shared across all open previews.
 * Only the newest drag is pending, and a dismissal runs after any write in flight. */
export class LiveSelectionPersister {
  private timer?: ReturnType<typeof setTimeout>;
  private pending?: { path: string; record: LiveSelectionRecord };
  private published?: string;
  private writes = Promise.resolve();

  constructor(private readonly delayMs = 200) {}

  private enqueue(operation: () => Promise<void>): void {
    this.writes = this.writes.then(operation).catch((error: unknown) => {
      // A read-only directory must not prevent later selections in writable folders.
      console.warn("LyX Preview could not update lqsel.json. Check the document folder permissions.", error);
    });
  }

  persist(path: string, record: LiveSelectionRecord | undefined): void {
    this.cancelPending();
    const previous = this.published;
    if (previous && !sameFsPath(previous, path)) {
      this.published = undefined;
      this.enqueue(() => deleteLiveSelectionFile(previous));
    }
    if (!record) {
      this.published = undefined;
      this.enqueue(() => deleteLiveSelectionFile(path));
      return;
    }
    this.pending = { path, record };
    this.timer = setTimeout(() => { void this.flush(); }, this.delayMs);
  }

  private cancelPending(): void {
    clearTimeout(this.timer);
    this.timer = undefined;
    this.pending = undefined;
  }

  flush(): Promise<void> {
    if (this.pending) {
      const { path, record } = this.pending;
      this.cancelPending();
      this.published = path;
      this.enqueue(() => writeLiveSelectionFile(path, record));
    }
    return this.writes;
  }

  dispose(): Promise<void> {
    this.cancelPending();
    if (this.published) this.persist(this.published, undefined);
    return this.writes;
  }
}

export async function readLiveSelectionFile(path: string): Promise<LiveSelectionRecord | undefined> {
  try {
    const raw = await readFile(path, "utf8");
    return parseLiveSelectionJson(raw);
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === "ENOENT") return undefined;
    return undefined;
  }
}
