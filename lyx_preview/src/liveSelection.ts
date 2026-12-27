/** Preview selection record (DL134 / DL059). On-disk JSON only. */

import { randomUUID } from "node:crypto";
import { mkdir, readFile, rename, unlink, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { confirmsParagraph, unchangedOwner, type PageUpdate } from "./previewUpdate";
import type { ParagraphUpdate } from "./paragraphUpdate";
import { sameFsPath } from "./fsPath";
import { tokenById, type LiveTokens } from "./previewTokens";
import { isSavedSourceLine, type LiveRender, type LiveToken, type LiveTokenVia } from "./previewSession";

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

type PreviewIdentity = Pick<LiveSelectionRecord, "file" | "diskHash" | "stale">;
interface SelectionContext extends PreviewIdentity {
  mode: LiveViewMode;
  capturedAt?: string;
}

// Use the token's current location both for a new selection and after
// a save. Never retain a line that the new revision no longer supplies.
function recordFor(
  token: LiveToken,
  master: PreviewIdentity,
  capture: Pick<LiveSelectionRecord, "mode" | "capturedAt" | "selectedText" | "multi">,
): LiveSelectionRecord {
  const {file, diskHash, selector, line, via} = token.bundle;
  const record: LiveSelectionRecord = {
    file: file ?? master.file,
    diskHash: file ? diskHash! : master.diskHash,
    // Dirtiness of the master does not make a saved child stale (DL136).
    stale: file ? false : master.stale,
    mode: capture.mode,
    selector,
    selectedText: isObjectOnlyCommandInsetSelector(selector) ? "" : capture.selectedText,
    changeId: token.id.startsWith("change-") ? token.id : null,
    multi: capture.multi,
    capturedAt: capture.capturedAt,
  };
  if (line !== undefined) record.line = line;
  if (via) {
    record.via = {file:via.file, selector:via.selector};
    if (via.line !== undefined) record.via.line = via.line;
  }
  return record;
}

export function resolveSelection(
  tokens: LiveTokens,
  id: string,
  selectedText: string,
  multi: boolean,
  ctx: SelectionContext,
): LiveSelectionRecord | undefined {
  const token = tokenById(tokens, id);
  if (!token) return undefined;
  return recordFor(token, ctx, {
    mode: ctx.mode, selectedText, multi,
    capturedAt: ctx.capturedAt ?? new Date().toISOString(),
  });
}

function sameOrigin(previous: LiveSelectionRecord, token: LiveToken, previewFile: string): boolean {
  const origin = previous.via;
  const { file, via } = token.bundle;
  return sameFsPath(file ?? previewFile, previous.file) &&
    (!origin || Boolean(via && via.selector === origin.selector && sameFsPath(via.file, origin.file)));
}

function matchToken(previous: LiveSelectionRecord, tokens: LiveTokens, file: string, id?: string): LiveToken | undefined {
  const sameOwner = (token: LiveToken) => sameOrigin(previous, token, file) &&
    token.bundle.selector === previous.selector && (!!previous.changeId || !token.id.startsWith("change-"));
  if (previous.changeId) {
    const change = tokenById(tokens, previous.changeId);
    return change && sameOwner(change) ? change : undefined;
  }
  if (id && !Array.isArray(tokens)) {
    const sameId = tokens.get(id);
    if (sameId && sameOwner(sameId)) return sameId;
  }
  return Array.isArray(tokens)
    ? tokens.find(sameOwner)
    : tokens.findSelector(previous.selector, sameOwner);
}

function refreshRecord(previous: LiveSelectionRecord, token: LiveToken | undefined, master: PreviewIdentity) {
  if (token) return recordFor(token, master, previous);
  const next = { ...previous, stale: true };
  delete next.line;
  if (previous.via) {
    const { file, selector } = previous.via;
    next.via = { file, selector };
  }
  return next;
}

export function rematchSelection(
  previous: LiveSelectionRecord,
  tokens: LiveTokens,
  previewFile: string,
  previewDiskHash: string,
  stale: boolean,
): LiveSelectionRecord {
  return refreshRecord(previous, matchToken(previous, tokens, previewFile),
    {file:previewFile, diskHash:previewDiskHash, stale});
}

// A paragraph split reuses positional selectors for different text. Follow
// an owner only through an unchanged suffix verified by paragraphUpdate.
// Inside the splice the original selection may no longer have one owner.
function movedOwner(id: string | undefined, update: ParagraphUpdate | undefined): string | null | undefined {
  if (!update || !id) return;
  if (update.changes && /^change-[1-9]\d*$/.test(id)) {
    const {first, count, by} = update.changes;
    const ordinal = Number(id.slice(7));
    if (ordinal >= first && ordinal < first+count) return "change-"+(ordinal+by);
  }
  if (update.before.length === update.after.length) return;
  const index = update.before.findIndex(p => p.id === id);
  if (index !== -1) {
    return JSON.stringify(update.before[index]) === JSON.stringify(update.after[index]) ? undefined : null;
  }
  if (!update.tail || !/^tok-[1-9]\d*$/.test(id)) return;
  const start = Number(update.before[0].id.slice(4));
  const offset = Number(id.slice(4)) - start - update.before.length;
  if (offset >= 0 && offset < update.tail) return "tok-" + (start + update.after.length + offset);
  return;
}

export class LiveSelectionStore {
  private current: { record: LiveSelectionRecord; previewFile: string; id?: string; detached?: boolean } | undefined;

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
    ctx: SelectionContext,
  ): LiveSelectionRecord | undefined {
    const next = resolveSelection(tokens, id, selectedText, multi, ctx);
    if (next) this.current = { record: next, id, previewFile: ctx.file };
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
    previous: Pick<LiveRender, "html">,
    render: Pick<LiveRender, "html" | "tokens" | "source">,
    stale: boolean,
    update?: PageUpdate,
  ): LiveSelectionRecord | undefined {
    const current = this.current;
    if (!current || current.detached) return current?.record;
    const { tokens, html, source: { diskHash } } = render;
    const { record, id, previewFile: file } = current;
    const moved = movedOwner(id, update?.paragraphs);
    let token: LiveToken | undefined;
    if (moved === undefined) {
      token = matchToken(record, tokens, file, id);
      if (id && token && previous.html !== html) {
        const confirmed = !update && /layout\[Standard\]:nth-match\(\d+\)$/.test(record.selector)
          ? confirmsParagraph(previous.html, id, html, token.id, record.selectedText)
          : id === token.id && unchangedOwner(previous.html, html, id, update);
        if (!confirmed) token = undefined;
      }
    } else if (moved) {
      const candidate = tokenById(tokens, moved);
      if (candidate && sameOrigin(record, candidate, file)) token = candidate;
    }
    // A later save can reuse the old selector. Wait for an explicit
    // selection before publishing a fresh pointer to an ambiguous edit.
    current.detached = !token;
    current.id = token?.id;
    current.record = refreshRecord(record, token, {file, diskHash, stale});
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
