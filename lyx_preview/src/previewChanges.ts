import type { LiveChangeEntry } from "./previewSession";

export type LiveChanges = LiveChangeEntry[] | ChangeIndex;

interface Columns {
  authors: string[];
  by: number[];
  ts: string[];
  snippets: string[];
  breaks?: number[];
  markedDisclosures?: boolean;
}

function strings(field: unknown): field is string[] {
  return Array.isArray(field) && field.every(value => typeof value === "string");
}

/** Change ordinals, DOM anchors and paragraph breaks all use one-based
 * positions. The sign of the author slot distinguishes deletion from
 * insertion. Different child documents can assign the same name to
 * different slots, so the UI groups the resolved names. */
export class ChangeIndex {
  private readonly columns: Columns;
  private readonly breaks = new Set<number>();
  readonly groups = new Map<string, number[]>();

  constructor(value: unknown, fail: (message: string) => never) {
    if (!value || typeof value !== "object") fail("Missing change columns.");
    const columns = value as Columns;
    const { authors, by, ts, snippets, breaks } = columns;
    if (!Array.isArray(by) || !strings(authors) || !strings(ts) || !strings(snippets) ||
        ts.length !== by.length || snippets.length !== by.length ||
        (breaks !== undefined && !Array.isArray(breaks))) {
      fail("Changes need matching author, time, and snippet columns.");
    }
    this.columns = columns;
    let last = 0;
    for (const n of breaks ?? []) {
      if (!Number.isInteger(n) || n <= last || n > by.length) fail("Invalid paragraph break ordinal.");
      this.breaks.add(n);
      last = n;
    }
    for (let i = 0; i < by.length; i++) {
      const slot = by[i];
      if (!Number.isInteger(slot) || slot === 0 || Math.abs(slot) > authors.length) {
        fail("Invalid change author slot.");
      }
      append(this.groups, this.author(i), i);
    }
  }

  get markedDisclosures(): boolean { return this.columns.markedDisclosures === true; }
  get length(): number { return this.columns.by.length; }

  author(index: number): string {
    return this.columns.authors[Math.abs(this.columns.by[index]) - 1];
  }

  sameAuthors(next: ChangeIndex): boolean {
    return this.length === next.length && this.columns.by.every((_, i) => this.author(i) === next.author(i));
  }

  at(i: number): LiveChangeEntry | undefined {
    if (i < 0) i += this.length;
    if (!Number.isInteger(i) || i < 0 || i >= this.length) return;
    const ordinal = i + 1;
    const entry: LiveChangeEntry = {
      ordinal, anchorId: "change-" + ordinal, author: this.author(i),
      type: this.columns.by[i] < 0 ? "deleted" : "inserted",
      ts: this.columns.ts[i], snippet: this.columns.snippets[i],
    };
    if (this.breaks.has(ordinal)) entry.paragraph_break = true;
    return entry;
  }

  get(id: string): LiveChangeEntry | undefined {
    if (/^change-[1-9]\d*$/.test(id)) return this.at(Number(id.slice(7)) - 1);
    return undefined;
  }
}

export function changeById(changes: LiveChanges, id: string): LiveChangeEntry | undefined {
  return Array.isArray(changes) ? changes.find(c => c.anchorId === id) : changes.get(id);
}

export function sameChangeOwners(a: LiveChanges, b: LiveChanges): boolean {
  if (a === b) return true;
  if (!Array.isArray(a) && !Array.isArray(b)) return a.sameAuthors(b);
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) {
    const left = a.at(i)!, right = b.at(i)!;
    if (left.author !== right.author || left.anchorId !== right.anchorId || left.ordinal !== right.ordinal) return false;
  }
  return true;
}

function append(groups: Map<string, number[]>, name: string, i: number) {
  const group = groups.get(name);
  if (group) group.push(i);
  else groups.set(name, [i]);
}

export function changesByAuthor(changes: LiveChanges): Map<string, number[]> {
  if (!Array.isArray(changes)) return changes.groups;
  const groups = new Map<string, number[]>();
  changes.forEach((entry, i) => {
    if (entry && typeof entry.anchorId === "string" && entry.anchorId) append(groups, entry.author, i);
  });
  return groups;
}

// Preserve the exact anchor for producers that use custom live-1 IDs.
export function changeAnchors(changes: LiveChanges, entries: number[]): (number | string)[] {
  return entries.map(index => {
    if (!Array.isArray(changes)) return index + 1;
    const { anchorId, ordinal } = changes[index];
    return anchorId === "change-" + ordinal ? ordinal : anchorId;
  });
}

export interface AuthorRow {
  name: string;
  anchors: (string | number)[];
}

// When an acceptance shifts later IDs, the current author checklist already
// holds all unaffected names. Transfer only the local replacement, after
// proving the rest of the checklist will still refer to the same authors.
export interface ReviewerEdit {
  length: number;
  offset: number;
  remove: number;
  names: string[];
}

export function reviewerEdit(
  previous: LiveChanges, next: LiveChanges, before: string[], after: string[], tail: number,
): ReviewerEdit | undefined {
  const offset = previous.length-before.length-tail;
  if (offset < 0 || offset+after.length+tail !== next.length) return;
  const consecutive = (id: string, i: number) => id === "change-"+(offset+i+1);
  if (!before.every(consecutive) || !after.every(consecutive)) return;
  function canonical(changes: LiveChanges) {
    return !Array.isArray(changes) ||
      changes.every((row,i) => row.ordinal === i+1 && row.anchorId === "change-"+(i+1));
  }
  if (!canonical(previous) || !canonical(next)) return;
  function name(rows: LiveChanges, index: number): string {
    return Array.isArray(rows) ? rows[index].author : rows.author(index);
  }
  for (let i=0; i<offset; i++) {
    if (name(previous,i) !== name(next,i)) return;
  }
  for (let i=0; i<tail; i++) {
    if (name(previous,previous.length-tail+i) !== name(next,next.length-tail+i)) return;
  }
  const names = after.map((_,i) => name(next,offset+i));
  return {length:previous.length, offset, remove:before.length, names};
}
