/** Process-generation and last-valid-render state for the Preview adapter. */

import { createHash } from "node:crypto";
import { ChangeIndex, type LiveChanges } from "./previewChanges";
import { COLUMN_FORMAT, TokenIndex, type TokenColumns, type LiveTokens } from "./previewTokens";
export type { LiveToken, LiveTokenBundle, LiveTokenVia } from "./previewTokens";

export const LIVE_CONTRACT = "lyx-preview/live-1";

/** Preview capability flags. `outline: true` since DL131 Phase B (M2.7); `mapping: true` since DL134. */
export const LIVE_CAPABILITIES = {
  review: false,
  mapping: true,
  outline: true,
  editing: false,
  sourceReveal: false,
} as const;

export interface LiveSourceIdentity {
  path: string;
  hashAlgorithm: "sha256";
  hashInput: "raw-file-bytes";
  diskHash: string;
  lineEnding: "lf" | "crlf" | "mixed";
  lineCount: number;
  fresh: true;
}

export interface LiveDiagnostic {
  code: string;
  message: string;
}

export interface LiveOutlineEntry {
  /** Zero-based raw-editor line in the master document. */
  line?: number;
  level: number;
  number: string;
  text: string;
  id: string;
}

export interface LiveNavEntry {
  kind: string;
  number: string;
  text: string;
  id: string;
  name?: string;
  /** Zero-based raw-editor line in the master document. */
  line?: number;
  /** Nested Navigate rows (subfloats under a parent float, DL152 J5-B). */
  children?: LiveNavEntry[];
}

/** One rendered tracked-change region (DL133). */
export interface LiveChangeEntry {
  ordinal: number;
  type: "inserted" | "deleted";
  author: string;
  ts: string;
  anchorId: string;
  snippet: string;
  paragraph_break?: boolean;
}

export interface LiveNavigate {
  figures: LiveNavEntry[];
  tables: LiveNavEntry[];
  equations: LiveNavEntry[];
  labels: LiveNavEntry[];
  listings: LiveNavEntry[];
  algorithms: LiveNavEntry[];
}

export interface ToolbarImage {
  key?: string;
  src: string;
}

export interface LiveRender {
  contract: typeof LIVE_CONTRACT;
  projection: "live";
  html: string;
  source: LiveSourceIdentity;
  capabilities: typeof LIVE_CAPABILITIES;
  diagnostics: LiveDiagnostic[];
  outline: LiveOutlineEntry[];
  navigate: LiveNavigate;
  changes: LiveChanges;
  /** Read-first mapping tokens (DL134). HTML `id`/`data-ref` equals `token.id`. */
  tokens: LiveTokens;
  warnings?: string[];
  /** SHA-256 checks of small PNGs fully decoded for this session. */
  rasterChecks?: string;
  /** Validated toolbar images shared across all buttons on this page. */
  icons?: ToolbarImage[];
}

export function emptyNavigate(): LiveNavigate {
  return {
    figures: [],
    tables: [],
    equations: [],
    labels: [],
    listings: [],
    algorithms: [],
  };
}

export function isSavedSourceLine(value: unknown): value is number {
  return typeof value === "number" && Number.isInteger(value) && value > 0 && value <= 0xffff_ffff;
}

export type AdapterFailureCode =
  | "MISSING_BINARY"
  | "TIMEOUT"
  | "CANCELLED"
  | "OUTPUT_LIMIT"
  | "MALFORMED_JSON"
  | "PARSE_ERROR"
  | "PROCESS_ERROR"
  | "CONTRACT";

export class AdapterError extends Error {
  constructor(
    readonly code: AdapterFailureCode,
    message: string,
  ) {
    super(message);
    this.name = "AdapterError";
  }
}

/** Next step appended to MALFORMED_JSON and CONTRACT banners (DL036). */
export const LIVE_MISMATCH_HINT =
  " This lq does not match LyX Preview — set lyx-preview.lqPath to download the latest, or rebuild the local binary.";

function malformedJson(message: string): never {
  throw new AdapterError("MALFORMED_JSON", `${message}${LIVE_MISMATCH_HINT}`);
}

function contract(message: string): never {
  throw new AdapterError("CONTRACT", `${message}${LIVE_MISMATCH_HINT}`);
}

/** Top-level response keys not yet on the wire. Must be omitted. */
const DEFERRED = ["editTargets", "reviewRegions", "mode"];

function object(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

function optionalEditorLine(value: unknown): boolean {
  return value === undefined || (typeof value === "number" && Number.isInteger(value)
    && value >= 0 && value < 0xffff_ffff);
}

function validateNavigation(rows: unknown[], key: string): void {
  const pending = [rows];
  while (pending.length) {
    for (const row of pending.pop()!) {
      if (!object(row) || typeof row.id !== "string" || typeof row.kind !== "string" ||
          typeof row.text !== "string" || typeof row.number !== "string" ||
          (row.name !== undefined && typeof row.name !== "string") || !optionalEditorLine(row.line)) {
        contract("Invalid entry in navigate." + key + ".");
      }
      if (row.children !== undefined) {
        if (!Array.isArray(row.children)) contract("Navigation children must be an array.");
        pending.push(row.children);
      }
    }
  }
}

function validateOrigin(b: Record<string, unknown>, required: boolean): void {
  if (required || b.file != null) {
    if (typeof b.file !== "string" || !b.file) {
      contract("token.bundle.file must be a non-empty string when present.");
    }
    if (typeof b.diskHash !== "string" || !b.diskHash) {
      contract("token.bundle.diskHash must be a non-empty string when file is set.");
    }
  }
  if (required || b.via != null) {
    const v = b.via;
    if (!object(v)) contract("token.bundle.via must be an object when present.");
    if (typeof v.file !== "string" || !v.file) {
      contract("token.bundle.via.file must be a non-empty string.");
    }
    if (typeof v.selector !== "string" || !v.selector) {
      contract("token.bundle.via.selector must be a non-empty string.");
    }
    if (v.line !== undefined && !isSavedSourceLine(v.line)) {
      contract("token.bundle.via.line must be an integer from 1 to 4,294,967,295.");
    }
  }
}

function validateOwner(
  id: unknown, selector: unknown, line: unknown, seen: Set<string>,
): void {
  if (typeof id !== "string" || !id) contract("token.id must be a non-empty string.");
  if (seen.has(id)) contract("token.id '" + id + "' is not unique.");
  seen.add(id);
  if (typeof selector !== "string" || !selector) contract("token.bundle.selector must be a non-empty string.");
  if (line !== undefined && !isSavedSourceLine(line)) {
    contract("token.bundle.line must be an integer from 1 to 4,294,967,295.");
  }
}

function validateTokens(tokens: unknown): void {
  if (!Array.isArray(tokens)) contract("lq preview omitted tokens.");
  const seen = new Set<string>();
  for (const t of tokens) {
    if (!object(t)) contract("each token must be an object.");
    if (!object(t.bundle)) contract("token.bundle must be an object.");
    const b = t.bundle;
    validateOwner(t.id, b.selector, b.line, seen);
    validateOrigin(b, false);
    // DL138 J3 override: leftover coords are ignored, not part of the contract.
    if ("coords" in b) delete b.coords;
  }
}

function indexColumns(tokens: unknown): TokenIndex {
  if (!object(tokens)) contract("lq preview omitted token columns.");
  const {ids, selectors, lines, includes} = tokens;
  if (!Array.isArray(ids) || !Array.isArray(selectors) || !Array.isArray(includes) ||
      selectors.length !== ids.length ||
      (lines !== undefined && (!Array.isArray(lines) || lines.length !== ids.length))) {
    contract("Preview token columns have inconsistent lengths.");
  }
  if (lines && !lines.every(line => line === null || isSavedSourceLine(line))) {
    contract("Invalid saved token line.");
  }
  let previous = 0;
  for (const range of includes) {
    if (!object(range) || typeof range.start !== "number" || !Number.isInteger(range.start) ||
        typeof range.end !== "number" || !Number.isInteger(range.end) ||
        range.start < previous || range.end <= range.start || range.end > ids.length) {
      contract("Preview Include ranges must identify distinct owners.");
    }
    validateOrigin(range, true);
    previous = range.end;
  }
  return new TokenIndex(tokens as unknown as TokenColumns, contract);
}

export type PreviousRender = Partial<Pick<LiveRender, "tokens" | "changes" | "icons" | "rasterChecks">>;

interface IndexKey {
  key: string;
  bytes: number;
}

// These are the same arrays held by the validated indexes. Only fingerprint
// them when a later save can actually use them. A key must not keep a
// previous document or index alive.
const indexes = new WeakMap<object, {columns: unknown; saved?: IndexKey}>();

function indexKey(index?: object): IndexKey | undefined {
  const source = index && indexes.get(index);
  if (!source) return;
  if (!source.saved) {
    const text = JSON.stringify(source.columns);
    source.saved = {key: createHash("sha256").update(text).digest("hex"), bytes: Buffer.byteLength(text)};
  }
  return source.saved;
}

export function indexRequest(previous?: PreviousRender): string {
  const tokens = indexKey(previous?.tokens);
  const changes = indexKey(previous?.changes);
  return "keys-1:" + (tokens?.key ?? "") + ":" + (changes?.key ?? "");
}

interface Offer {
  sources: ReadonlyMap<string, string>;
  remaining: number;
  previous?: PreviousRender;
}

function receiveIndex<T extends object>(
  value: unknown, prior: T | undefined, offer: Offer | undefined, decode: (data: unknown) => T,
): T {
  if (!object(value) || !("reuse" in value)) {
    const index = decode(value);
    if (offer) indexes.set(index, {columns: value});
    return index;
  }
  const saved = prior && indexes.get(prior)?.saved;
  if (!offer || !saved || !prior || saved.key !== value.reuse || saved.bytes !== value.bytes ||
      Object.keys(value).length !== 2) {
    contract("Preview referred to an unavailable index.");
  }
  offer.remaining -= saved.bytes;
  if (offer.remaining < 0) {
    throw new AdapterError("OUTPUT_LIMIT", "The preview and its indexes exceed the output limit. Try a smaller document.");
  }
  return prior;
}

// Only accept references we offered to this exact process. Count reused
// bytes too, so a tiny response cannot expand into an unbounded page.
function toolbarImages(value: unknown, offer?: Offer): ToolbarImage[] {
  if (!Array.isArray(value)) contract("Invalid Preview toolbar table.");
  const seen = new Map<string, string>();
  return value.map(row => {
    if (!object(row)) contract("Invalid Preview toolbar image.");
    const {key, src} = row;
    if (key !== undefined && (typeof key !== "string" || !/^[a-f0-9]{64}$/.test(key))) {
      contract("Invalid Preview toolbar key.");
    }
    const prior = key && offer?.sources.get(key);
    if (src === undefined) {
      if (!offer || !key || !prior) contract("Preview referred to an unavailable toolbar image.");
      offer.remaining -= prior.length;
      if (offer.remaining < 0) {
        throw new AdapterError("OUTPUT_LIMIT", "The preview and its toolbar images exceed the output limit. Try a smaller document.");
      }
      return {key,src:prior};
    }
    if (typeof src !== "string" || !/^data:image\/(?:png|svg\+xml);base64,[A-Za-z0-9+/]+={0,2}$/.test(src)) {
      contract("Invalid Preview toolbar image source.");
    }
    if (key) {
      const known = prior ?? seen.get(key);
      if (known !== undefined && known !== src) contract("Conflicting Preview toolbar images.");
      seen.set(key,src);
      return {key,src};
    }
    return {src};
  });
}

export function parseLiveStdout(stdout: string, article?: string, offer?: Offer): LiveRender {
  let parsed: unknown;
  try {
    parsed = JSON.parse(stdout);
  } catch {
    malformedJson("lq returned invalid JSON.");
  }
  if (parsed === null || typeof parsed !== "object") {
    malformedJson("lq returned a non-object JSON payload.");
  }
  const obj = parsed as Record<string, unknown>;
  if (typeof obj.code === "string") {
    const message = typeof obj.message === "string" ? obj.message : obj.code;
    throw new AdapterError(obj.code === "PARSE_ERROR" ? "PARSE_ERROR" : "PROCESS_ERROR", message);
  }
  const compact = obj.contract === COLUMN_FORMAT;
  if ((!compact && obj.contract !== LIVE_CONTRACT) || obj.projection !== "live" || typeof obj.html !== "string") {
    contract("lq preview returned an incompatible preview contract.");
  }
  if (article !== undefined || "htmlBytes" in obj) {
    if (!compact || obj.html !== "" || !article?.startsWith("<article ") ||
        !article.endsWith("</article>") || Buffer.byteLength(article) !== obj.htmlBytes) {
      contract("The saved preview page is incomplete or does not match its metadata.");
    }
    obj.html = article;
    delete obj.htmlBytes;
  }
  if (obj.icons !== undefined) {
    if (!article) contract("Preview toolbar images require a streamed page.");
    obj.icons = toolbarImages(obj.icons, offer);
  }
  const checks = obj.rasterChecks;
  if (checks !== undefined && (article === undefined || typeof checks !== "string" ||
      checks.length > 8192 || checks.length % 64 !== 0 || !/^[a-f0-9]+$/.test(checks))) {
    contract("Preview returned invalid image checks.");
  }
  for (const field of DEFERRED) {
    if (field in obj) {
      contract(`lq preview emitted deferred field '${field}'.`);
    }
  }
  const source = obj.source;
  if (!object(source) || typeof source.path !== "string" || !source.path ||
      source.hashAlgorithm !== "sha256" || source.hashInput !== "raw-file-bytes" ||
      typeof source.diskHash !== "string" || !/^[a-f0-9]{64}$/.test(source.diskHash) ||
      (source.lineEnding !== "lf" && source.lineEnding !== "crlf" && source.lineEnding !== "mixed") ||
      !isSavedSourceLine(source.lineCount) || source.fresh !== true) {
    contract("lq preview returned an invalid saved file identity.");
  }
  if (!Array.isArray(obj.diagnostics) || !obj.diagnostics.every(d =>
      object(d) && typeof d.code === "string" && typeof d.message === "string")) {
    contract("Preview diagnostics must have a code and message.");
  }
  if (obj.warnings !== undefined && (!Array.isArray(obj.warnings) ||
      !obj.warnings.every(w => typeof w === "string"))) {
    contract("Preview warnings must be an array of strings.");
  }
  const caps = obj.capabilities;
  if (caps === null || typeof caps !== "object") {
    contract("lq preview omitted capabilities.");
  }
  const c = caps as Record<string, unknown>;
  for (const key of Object.keys(LIVE_CAPABILITIES) as (keyof typeof LIVE_CAPABILITIES)[]) {
    if (c[key] !== LIVE_CAPABILITIES[key]) {
      contract(`capabilities.${key} must be ${LIVE_CAPABILITIES[key]}.`);
    }
  }
  if (!Array.isArray(obj.outline)) {
    contract("lq preview omitted outline.");
  }
  for (const entry of obj.outline) {
    if (entry === null || typeof entry !== "object") {
      contract("outline entries must be objects.");
    }
    const e = entry as Record<string, unknown>;
    if (
      !Number.isSafeInteger(e.level) || !optionalEditorLine(e.line) ||
      typeof e.number !== "string" ||
      typeof e.text !== "string" ||
      typeof e.id !== "string"
    ) {
      contract("outline entry needs level/number/text/id.");
    }
  }
  if (obj.navigate === null || typeof obj.navigate !== "object") {
    contract("lq preview omitted navigate.");
  }
  const nav = obj.navigate as Record<string, unknown>;
  for (const key of ["figures", "tables", "equations", "labels", "listings", "algorithms"]) {
    if (!Array.isArray(nav[key])) {
      contract(`navigate.${key} must be an array.`);
    }
    validateNavigation(nav[key], key);
  }
  if (compact && !Array.isArray(obj.changes)) {
    obj.changes = receiveIndex<LiveChanges>(obj.changes, offer?.previous?.changes, article ? offer : undefined,
      data => new ChangeIndex(data, contract));
  } else {
    if (!Array.isArray(obj.changes)) {
      contract("lq preview omitted changes.");
    }
    for (const entry of obj.changes) {
      if (entry === null || typeof entry !== "object") {
        contract("change entries must be objects.");
      }
      const e = entry as Record<string, unknown>;
      if (
        !isSavedSourceLine(e.ordinal) ||
        (e.type !== "inserted" && e.type !== "deleted") ||
        typeof e.author !== "string" ||
        typeof e.ts !== "string" ||
        typeof e.anchorId !== "string" || !e.anchorId ||
        typeof e.snippet !== "string"
      ) {
        contract("change entry needs ordinal/type/author/ts/anchorId/snippet.");
      }
      if (e.paragraph_break !== undefined && typeof e.paragraph_break !== "boolean") {
        contract("change paragraph_break must be a boolean.");
      }
    }
  }
  if (compact) {
    obj.tokens = receiveIndex<LiveTokens>(obj.tokens, offer?.previous?.tokens, article ? offer : undefined, indexColumns);
    obj.contract = LIVE_CONTRACT;
  } else {
    validateTokens(obj.tokens);
  }
  return obj as unknown as LiveRender;
}

/** Format a LyX change timestamp (unix seconds) as local `YYYY-MM-DD HH:MM`. */
export function formatChangeTime(ts: string): string {
  if (!/^\d+$/.test(ts)) return "";
  const n = Number(ts);
  if (!Number.isSafeInteger(n) || n <= 0) return "";
  const d = new Date(n * 1000);
  if (!Number.isFinite(d.getTime())) return "";
  const pad = (x: number): string => String(x).padStart(2, "0");
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

export class PreviewSession {
  generation = 0;
  lastValid: LiveRender | undefined;
  stale = false;

  nextGeneration(): number {
    this.generation += 1;
    return this.generation;
  }

  markStale(): void {
    this.stale = true;
  }

  applySuccess(generation: number, render: LiveRender): boolean {
    if (generation !== this.generation) return false;
    this.lastValid = render;
    this.stale = false;
    return true;
  }

  applyFailure(generation: number): boolean {
    return generation === this.generation;
  }
}
