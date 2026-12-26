/** Pure outline nesting + LyX-source heading scan (no vscode import — unit-testable). */

import {
  emptyNavigate,
  type LiveChangeEntry,
  type LiveNavEntry,
  type LiveNavigate,
} from "./previewSession";
import { changesByAuthor } from "./changeView";

export interface OutlineEntryLike {
  level: number;
  number: string;
  text: string;
  id: string;
  /** 0-based line in the .lyx buffer when known. */
  line?: number;
}

export interface NestedOutline {
  entry: OutlineEntryLike;
  name: string;
  children: NestedOutline[];
}

export function nestOutlineEntries(entries: OutlineEntryLike[]): NestedOutline[] {
  const roots: NestedOutline[] = [];
  const stack: NestedOutline[] = [];
  for (const e of entries) {
    const name = e.number ? `${e.number} ${e.text}`.trim() : e.text || e.id;
    const node: NestedOutline = { entry: e, name, children: [] };
    while (stack.length > 0) {
      const top = stack[stack.length - 1];
      if (!top || top.entry.level < e.level) break;
      stack.pop();
    }
    const parent = stack[stack.length - 1];
    if (!parent) roots.push(node);
    else parent.children.push(node);
    stack.push(node);
  }
  return roots;
}

const LAYOUT_LEVEL: Record<string, number> = {
  Part: -1,
  Chapter: 0,
  Section: 1,
  Subsection: 2,
  Subsubsection: 3,
  Paragraph: 4,
  Subparagraph: 5,
};

function headingLevel(line: string): number | undefined {
  const m = /^\\begin_layout\s+(\w+)\*?\s*$/.exec(line);
  const level = m && LAYOUT_LEVEL[m[1]];
  return typeof level === "number" ? level : undefined;
}

function* sourceLines(source: string | string[]): Iterable<string> {
  if (typeof source !== "string") {
    yield* source;
    return;
  }
  let start = 0;
  for (;;) {
    const end = source.indexOf("\n", start);
    if (end < 0) {
      yield source.slice(start);
      return;
    }
    yield source.slice(start, source[end - 1] === "\r" ? end - 1 : end);
    start = end + 1;
  }
}

/** Scan raw headings when no Preview is available. Keep short titles and
 * other inset bodies out of the title and make repeated tree IDs unique. */
export function scanLyxHeadingLines(source: string | string[]): OutlineEntryLike[] {
  const out: OutlineEntryLike[] = [];
  const ids = new Map<string, number>();
  let current: { line: number; level: number; parts: string[] } | undefined;
  const finish = () => {
    if (!current) return;
    const { level, line, parts } = current;
    current = undefined;
    const text = parts.join(" ").replace(/\s+/g, " ").trim();
    if (!text) return;
    const slug = text.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "").slice(0, 40);
    const base = "sec-" + (slug || "x");
    let id = base, n = ids.get(base) ?? 0;
    while (ids.has(id)) id = base + "-" + (++n);
    ids.set(base, n || 1);
    if (id !== base) ids.set(id, 1);
    out.push({ level, number: "", text, id, line });
  };
  let line = -1, depth = 0;
  for (const raw of sourceLines(source)) {
    line++;
    if (!current) {
      const level = headingLevel(raw);
      if (level !== undefined) current = { line, level, parts: [] };
    } else if (/^\\begin_inset\b/.test(raw)) depth++;
    else if (depth && /^\\end_inset\s*$/.test(raw)) depth--;
    else if (!depth && /^\\end_layout\s*$/.test(raw)) finish();
    else if (!depth && !raw.startsWith("\\") && raw.trim()) current.parts.push(raw.trim());
  }
  finish();
  return out;
}

function addLocation<K>(locations: Map<K, number[]>, key: K, line: number): void {
  const existing = locations.get(key);
  if (existing) existing.push(line);
  else locations.set(key, [line]);
}

function nextLocation(locations: number[] | undefined, from: number): number | undefined {
  if (!locations) return undefined;
  let low = 0, high = locations.length;
  while (low < high) {
    const mid = Math.floor((low + high) / 2);
    if (locations[mid] < from) low = mid + 1;
    else high = mid;
  }
  return locations[low];
}

/** Old CLI output has rendered titles, which may span many source lines.
 * Prefer matching heading layouts over incidental mentions in the body. */
export function attachApproxLines(
  entries: OutlineEntryLike[],
  lines: string[],
): OutlineEntryLike[] {
  const wanted = new Set(entries.map(e => e.text.trim()));
  const titles = new Map<string, number[]>(), levels = new Map<number, number[]>();
  const plain = new Map<string, number[]>();
  for (const entry of scanLyxHeadingLines(lines)) {
    addLocation(titles, entry.text, entry.line!);
    addLocation(levels, entry.level, entry.line!);
  }
  lines.forEach((line, i) => {
    const text = line.trim();
    if (text && wanted.has(text)) addLocation(plain, text, i);
  });
  let from = 0;
  return entries.map(e => {
    const needle = e.text.trim();
    const at = e.line ?? nextLocation(titles.get(needle), from)
      ?? nextLocation(levels.get(e.level), from) ?? nextLocation(plain.get(needle), from);
    if (at === undefined) return { ...e, line: Math.min(from, Math.max(0, lines.length - 1)) };
    from = Math.max(from, at + 1);
    return e.line !== undefined ? e : { ...e, line: at };
  });
}

export interface NavEntryLike {
  kind: string;
  number: string;
  text: string;
  id: string;
  name?: string;
  line?: number;
  children?: NavEntryLike[];
}

export interface NavigateLike {
  figures: NavEntryLike[];
  tables: NavEntryLike[];
  equations: NavEntryLike[];
  labels: NavEntryLike[];
  listings: NavEntryLike[];
  algorithms: NavEntryLike[];
}

function attachList(
  entries: NavEntryLike[],
  locate: (e: NavEntryLike, from: number) => number,
): NavEntryLike[] {
  let from = 0;
  const walk = (list: NavEntryLike[]): NavEntryLike[] =>
    list.map((e) => {
      let next: NavEntryLike = { ...e };
      if (typeof e.line === "number") {
        from = Math.max(from, e.line + 1);
      } else {
        const at = locate(e, from);
        if (at >= 0) {
          next = { ...next, line: at };
          from = at + 1;
        }
      }
      if (e.children && e.children.length > 0) {
        next = { ...next, children: walk(e.children) };
      }
      return next;
    });
  return walk(entries);
}

/**
 * Drop Labels that already appear under Figures / Tables / Equations / listings / algorithms.
 * Safety net when Preview data is stale or unfiltered.
 *
 * Do not drop solely because `text` matches an Outline heading — leftover body labels often
 * inherited the enclosing section title before Preview stopped doing that, which hid real Labels.
 */
export function dedupeNavigateLabels(
  navigate: NavigateLike,
): NavigateLike {
  if (navigate.labels.length === 0) return navigate;
  const eqNames = new Set(
    navigate.equations.map((e) => e.name).filter((n): n is string => !!n),
  );
  const eqIds = new Set(navigate.equations.map((e) => e.id));
  const floatEntries = [
    ...navigate.figures,
    ...navigate.tables,
    ...navigate.listings,
    ...navigate.algorithms,
  ];
  const flatFloats: NavEntryLike[] = [];
  const walkFloats = (list: NavEntryLike[]) => {
    for (const e of list) {
      flatFloats.push(e);
      if (e.children) walkFloats(e.children);
    }
  };
  walkFloats(floatEntries);
  const floatIds = new Set(flatFloats.map((e) => e.id));
  const floatTexts = new Set(
    flatFloats.map((e) => e.text.trim()).filter(Boolean),
  );
  const floatNums = new Set(
    flatFloats.map((e) => e.number.trim()).filter(Boolean),
  );
  const labels = navigate.labels.filter((l) => {
    if (l.name && eqNames.has(l.name)) return false;
    if (eqIds.has(l.id) || floatIds.has(l.id)) return false;
    const title = l.text.trim();
    if (title && floatTexts.has(title)) return false;
    // Bare numbered float markers with no extra title.
    if (!title && l.number.trim() && floatNums.has(l.number.trim())) return false;
    return true;
  });
  return labels.length === navigate.labels.length ? navigate : { ...navigate, labels };
}

/** Index older renders by key (labels are sorted) or by the next matching
 * inset in document order. A caption can only belong to its own float. */
export function attachNavigateLines(
  navigate: NavigateLike,
  lines: string[],
): NavigateLike {
  const labels = new Map<string, number>(), equations = new Map<string, number>();
  const starts = new Map<string, number[]>(), ends = new Map<number, number>();
  const stack: (number | undefined)[] = [];
  let label: number | undefined;
  lines.forEach((line, i) => {
    if (line.startsWith("\\begin_inset ")) {
      label = /^\\begin_inset CommandInset label\s*$/.test(line) ? i : undefined;
      const match = /^\\begin_inset (?:(?:Float|Wrap) (figure|table|algorithm)\b|(listings|Formula)\b)/.exec(line);
      if (match) addLocation(starts, match[1] || match[2], i);
      stack.push(match ? i : undefined);
    } else if (line.startsWith("\\end_inset")) {
      label = undefined;
      const start = stack.pop();
      if (start !== undefined) ends.set(start, i);
    } else if (label !== undefined) {
      const name = /^name\s+"(.*)"\s*$/.exec(line)?.[1];
      if (name && !labels.has(name)) labels.set(name, label);
    }
    if (line.includes("\\label{")) {
      for (const m of line.matchAll(/\\label\{([^}]+)\}/g)) {
        if (!equations.has(m[1])) equations.set(m[1], i);
      }
    }
  });
  const floatLocate = (kind: string) => (e: NavEntryLike, from: number) => {
    const locations = starts.get(kind);
    const start = nextLocation(locations, from);
    if (start === undefined) return -1;
    const caption = e.text.trim();
    if (caption) {
      const end = Math.min(ends.get(start) ?? lines.length, nextLocation(locations, start + 1) ?? lines.length);
      for (let i = start + 1; i < end; i++) {
        if (lines[i].includes(caption)) return i;
      }
    }
    return start;
  };
  return {
    figures: attachList(navigate.figures, floatLocate("figure")),
    tables: attachList(navigate.tables, floatLocate("table")),
    algorithms: attachList(navigate.algorithms, floatLocate("algorithm")),
    listings: attachList(navigate.listings, (_, from) => nextLocation(starts.get("listings"), from) ?? -1),
    equations: attachList(navigate.equations, (e, from) => {
      const name = e.name?.trim() ?? "";
      return equations.get(name) ?? labels.get(name) ?? nextLocation(starts.get("Formula"), from) ?? -1;
    }),
    labels: attachList(navigate.labels, e => labels.get(e.name?.trim() ?? "") ?? -1),
  };
}

function located(entry: NavEntryLike): boolean {
  return entry.line !== undefined && (!entry.children || entry.children.every(located));
}

/** Modern lq supplies raw-editor locations. Read and split the full document
 * only for older versions and any entries without a saved location. */
export function locateOutline(
  entries: OutlineEntryLike[],
  navigate: NavigateLike | undefined,
  readLines: () => string[],
): { outline: OutlineEntryLike[]; navigate?: NavigateLike } {
  let buffer: string[] | undefined;
  const lines = () => buffer ??= readLines();
  const outline = entries.every(e => e.line !== undefined) ? entries : attachApproxLines(entries, lines());
  if (!navigate) return { outline };
  const nav = dedupeNavigateLabels(navigate);
  const complete = nav.figures.every(located) && nav.tables.every(located) && nav.equations.every(located)
    && nav.labels.every(located) && nav.listings.every(located) && nav.algorithms.every(located);
  return { outline, navigate: complete ? nav : attachNavigateLines(nav, lines()) };
}

/** Explorer "LyX Outline" tree node union (pure part — no vscode import). */
export type NavNode =
  | { type: "group"; key: string; label: string; children: NavNode[] }
  | { type: "heading"; entry: OutlineEntryLike; nested: NestedOutline }
  | { type: "item"; entry: LiveNavEntry }
  | { type: "change"; entry: LiveChangeEntry };

function group(key: string, label: string, children: NavNode[]): NavNode | undefined {
  if (children.length === 0) return undefined;
  return { type: "group", key, label, children };
}

function asNavArray(v: LiveNavEntry[] | undefined): LiveNavEntry[] {
  return Array.isArray(v) ? v.filter((e) => e && typeof e.id === "string") : [];
}

function normalizeNavigate(navigate: LiveNavigate | undefined): LiveNavigate {
  if (!navigate) return emptyNavigate();
  return {
    figures: asNavArray(navigate.figures),
    tables: asNavArray(navigate.tables),
    equations: asNavArray(navigate.equations),
    labels: asNavArray(navigate.labels),
    listings: asNavArray(navigate.listings),
    algorithms: asNavArray(navigate.algorithms),
  };
}

function normalizeChanges(changes: LiveChangeEntry[] | undefined): LiveChangeEntry[] {
  return Array.isArray(changes)
    ? changes.filter((e) => e && typeof e.anchorId === "string" && e.anchorId.length > 0)
    : [];
}

/**
 * Explorer root groups: Table of Contents, Changes (DL133), then Figures/Tables/
 * Equations/Listings/Algorithms/Labels and References. Rows carry their reveal
 * command data through the tree item in outlineTree.ts.
 */
export function buildNavigateRoots(
  outline: OutlineEntryLike[] | undefined,
  navigate: LiveNavigate | undefined,
  changes?: LiveChangeEntry[],
): NavNode[] {
  const headings = Array.isArray(outline) ? outline.filter(Boolean) : [];
  const headingRoots = nestOutlineEntries(headings).map((n): NavNode => ({
    type: "heading",
    entry: n.entry,
    nested: n,
  }));
  const item = (e: LiveNavEntry): NavNode => ({ type: "item", entry: e });
  const roots: NavNode[] = [];
  const outlineGroup = group("outline", "Table of Contents", headingRoots);
  if (outlineGroup) roots.push(outlineGroup);
  const changeGroup = group(
    "changes",
    "Changes",
    Array.from(changesByAuthor(normalizeChanges(changes)), ([author, entries]): NavNode => ({
      type: "group",
      key: `changes/author/${author}`,
      label: `${author} (${entries.length})`,
      children: entries.map(entry => ({ type: "change", entry })),
    })),
  );
  if (changeGroup) roots.push(changeGroup);
  const nav = normalizeNavigate(navigate);
  for (
    const g of [
      group("figures", "Figures", nav.figures.map(item)),
      group("tables", "Tables", nav.tables.map(item)),
      group("equations", "Equations", nav.equations.map(item)),
      group("listings", "Listings", nav.listings.map(item)),
      group("algorithms", "Algorithms", nav.algorithms.map(item)),
      group("labels", "Labels and References", nav.labels.map(item)),
    ]
  ) {
    if (g) roots.push(g);
  }
  return roots;
}
