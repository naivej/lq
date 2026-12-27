// A small set of ordinary LyX paragraphs can change their font runs or
// split on save. Describe those runs as text and style data. Unrecognized
// markup (including nested insets) needs a new page.
interface Tag { tag: string; children: Run[]; mark?: {id: string; slot: string} }
type Run = string | Tag;
interface Paragraph {
  id: string;
  align?: string;
  deleted: boolean;
  children: Run[];
}

export interface ParagraphUpdate {
  before: Paragraph[];
  after: Paragraph[];
  /** Unchanged following owners whose consecutive tok-N IDs moved. */
  tail?: number;
  /** An unchanged run of later tracked changes, in old ordinal order. */
  changes?: Shift;
}

// Only owners-1 articles omit a duplicate data-ref on ordinary Standard
// paragraphs and numbered reviewer marks. Expand the individual opening
// tag when inspecting an edit, keeping the rest of the page compact.
export function compactOwners(html: string): boolean {
  return html.startsWith('<article data-lq-dom="owners-1" ');
}

export function expandedOwner(tag: string): string {
  const p = /^<div class="standard( change-deleted)?(?: lq-(left|center|right|justify))?" id="(tok-[1-9]\d*)"( style="[^"<>]*")?>$/.exec(tag);
  if (p) {
    const [, deleted, align, id, style] = p;
    if (style && align) return tag;
    const attrs = align ? ` style="text-align: ${align}"` : style ?? "";
    return `<div class="standard${deleted ?? ""}" id="${id}" data-ref="${id}"${attrs}>`;
  }
  return tag.replace(/^(<(?:ins|del) class="change-(?:inserted|deleted) change-author-[0-7]" id="(change-[1-9]\d*)")>$/, '$1 data-ref="$2">');
}

const opening = /^<div class="standard( change-deleted)?" id="(tok-[1-9]\d*)" data-ref="\2"(?: style="text-align: (left|center|right|justify)")?>$/;

function readParagraphs(html: string, compact: boolean, text: (value: string) => string | undefined): Paragraph[] | undefined {
  const result: Paragraph[] = [];
  const stack: Tag[] = [];
  const seen = new Set<string>();
  const parts = html.split(/(<[^<>]*>)/);
  if (parts.length > 1025) return;
  for (let i = 0; i < parts.length; i++) {
    const part = compact && i%2 ? expandedOwner(parts[i]) : parts[i];
    if (!part) continue;
    const parent = stack.at(-1);
    if (!parent) {
      const match = opening.exec(part);
      if (!match || seen.has(match[2])) return;
      const [, deleted, id, align] = match;
      seen.add(id);
      const children: Run[] = [];
      result.push({id, align, children, deleted: !!deleted});
      stack.push({tag:"div", children});
    } else if (i % 2 === 0) {
      const value = text(part);
      if (value === undefined) return;
      parent.children.push(value);
    } else if (part === "</" + parent.tag + ">") {
      stack.pop();
    } else {
      const font = /^<(em|strong|s|u)>$/.exec(part);
      if (stack.length > 16) return;
      let child: Tag;
      if (font) {
        child = {tag:font[1], children:[]};
      } else {
        const mark = /^<(ins|del) class="change-(inserted|deleted) change-author-([0-7])" id="(change-[1-9]\d*)" data-ref="\4">$/.exec(part);
        if (!mark || parent.tag !== "div" || seen.has(mark[4]) ||
            (mark[1] === "ins") !== (mark[2] === "inserted")) return;
        const [, tag, , slot, id] = mark;
        seen.add(id);
        child = {tag, mark:{slot, id}, children:[]};
      }
      parent.children.push(child);
      stack.push(child);
    }
  }
  if (stack.length || !result.length) return;
  return result;
}

// A save commonly changes one word in a multi-megabyte article. Locate
// a changed edge by comparing whole slices. Only a mismatching slice
// needs another search, and each equal slice is skipped permanently.
export function matchingEdge(a: string, b: string, left: number, right: number, fromEnd = false): number {
  let matched = 0;
  let remaining = Math.min(a.length - left, b.length - right);
  while (remaining > 0) {
    const size = Math.ceil(remaining / 2);
    const x = fromEnd ? a.length - matched - size : left + matched;
    const y = fromEnd ? b.length - matched - size : right + matched;
    if (a.slice(x, x + size) === b.slice(y, y + size)) {
      matched += size;
      remaining -= size;
    } else {
      remaining = size - 1;
    }
  }
  return matched;
}

// Compare from the end of the article. At each matching paragraph boundary
// we know the entire suffix is identical, modulo consecutive pairs of id
// and data-ref attributes. Paragraphs and change marks have separate ranks.
interface Shift { first: number; count: number; by: number }

function suffix(a: string, b: string, start: number) {
  const pair = compactOwners(a)
    ? / id="(tok|change)-([1-9]\d*)"(?: data-ref="\1-\2")?/y
    : / id="(tok|change)-([1-9]\d*)" data-ref="\1-\2"/y;
  function owner(html: string, cursor: number) {
    const at = html.lastIndexOf(' id="',cursor-1);
    if (at < start) return;
    pair.lastIndex = at;
    const match = pair.exec(html);
    if (!match || pair.lastIndex < cursor) return;
    const value = Number(match[2]);
    if (!Number.isSafeInteger(value)) return;
    return {at, name:match[1], value, matched:pair.lastIndex-cursor};
  }
  function sequence() {
    let last = 0, by = 0, count = 0, saved = 0;
    return {
      add(from: number, to: number) {
        if (!count) { last = from; by = to-from; }
        if (!by || from !== last-count || by !== to-from) return false;
        count++;
        return true;
      },
      save() { saved = count; },
      shift(): Shift | undefined {
        return saved ? {first:last-saved+1, count:saved, by} : undefined;
      },
    };
  }
  const tokens = sequence(), changes = sequence();
  const shared = matchingEdge(a, b, start, start, true);
  let x = a.length - shared, y = b.length - shared;
  // Resume at the first possible shifted ID, keeping the earliest
  // complete paragraph boundary already verified in the identical tail.
  const close = a.indexOf("</div>", x);
  let left = close < 0 ? a.length : close + 6;
  let right = b.length - (a.length - left);
  while (x > start && y > start) {
    if (a.charCodeAt(x-1) === b.charCodeAt(y-1)) {
      if (a[x-1] === ">" && a.endsWith("</div>",x) && b.endsWith("</div>",y)) {
        left = x;
        right = y;
        tokens.save();
        changes.save();
      }
      x--;
      y--;
      continue;
    }
    const from = owner(a,x), to = owner(b,y);
    if (!from || !to || from.name !== to.name || from.matched !== to.matched) break;
    const range = from.name === "tok" ? tokens : changes;
    if (!range.add(from.value,to.value)) break;
    x = from.at;
    y = to.at;
  }
  return {left, right, tokens:tokens.shift(), changes:changes.shift()};
}

export function localMarks(rows: Paragraph[]): string[] {
  return rows.flatMap(p => p.children.flatMap(run =>
    typeof run !== "string" && run.mark ? [run.mark.id] : []));
}

export function paragraphUpdate(
  a: string, b: string, first: number, budget: number, text: (value:string) => string | undefined,
): ParagraphUpdate | undefined {
  // Expand the differing slice to complete paragraphs. Include the previous
  // one on a pure append or removal so the splice always has a live anchor.
  const marker = '<div class="standard';
  if (first < marker.length || first === Math.min(a.length, b.length)) return;
  const start = a.lastIndexOf(marker, first - marker.length);
  if (start < 0 || first - start > budget) return;
  const {left, right, tokens, changes} = suffix(a,b,start);
  if (left + right - 2 * start > budget) return;
  const compact = compactOwners(a);
  const before = readParagraphs(a.slice(start, left), compact, text);
  const after = readParagraphs(b.slice(start, right), compact, text);
  if (!before || !after || before[0].id !== after[0].id) return;
  const update: ParagraphUpdate = {before, after};
  if (tokens) {
    const base = tokens.first-before.length;
    const consecutive = (p:Paragraph, i:number) => p.id === "tok-" + (base+i);
    if (after.length - before.length !== tokens.by || !before.every(consecutive) || !after.every(consecutive)) return;
    update.tail = tokens.count;
  }
  if (changes) {
    const prior = localMarks(before), next = localMarks(after);
    const base = changes.first-prior.length;
    const consecutive = (id:string, i:number) => id === "change-" + (base+i);
    if (next.length - prior.length !== changes.by || !prior.every(consecutive) || !next.every(consecutive)) return;
    update.changes = changes;
  }
  return update;
}

/** Runs in the webview. Validate every existing node before the caller
 * commits this splice alongside text and graphic updates. */
export function stageParagraphs(
  update: ParagraphUpdate, compact: boolean, isOwner: (node: HTMLElement, id: string) => boolean,
): (() => ReadonlyMap<string,HTMLElement>) | undefined {
  function fill(parent: HTMLElement, runs: Run[]): boolean {
    for (const run of runs) {
      if (typeof run === "string") {
        parent.append(run);
      } else {
        const change = run.tag === "ins" || run.tag === "del";
        if (!change && !/^(em|strong|s|u)$/.test(run.tag)) return false;
        const child = document.createElement(run.tag);
        if (change) {
          if (!run.mark || !/^change-[1-9]\d*$/.test(run.mark.id) || !/^[0-7]$/.test(run.mark.slot)) return false;
          const type = run.tag === "ins" ? "inserted" : "deleted";
          child.className = "change-" + type + " change-author-" + run.mark.slot;
          child.id = run.mark.id;
          if (!compact) child.dataset.ref = child.id;
        }
        if (!fill(child, run.children)) return false;
        parent.append(child);
      }
    }
    return true;
  }
  function build(p: Paragraph) {
    if (!/^tok-[1-9]\d*$/.test(p.id)) return;
    const el = document.createElement("div");
    el.className = p.deleted ? "standard change-deleted" : "standard";
    el.id = p.id;
    if (!compact) el.dataset.ref = p.id;
    if (p.align) {
      if (!/^(left|right|center|justify)$/.test(p.align)) return;
      if (compact) el.className += " lq-" + p.align;
      else el.setAttribute("style", "text-align: " + p.align);
    }
    if (!fill(el, p.children)) return;
    return el;
  }
  const old = new Set<HTMLElement>();
  const first = document.getElementById(update.before[0].id);
  if (!first?.closest("article.lyx-live")) return;
  let current: ChildNode | null = first;
  for (const p of update.before) {
    const expected = build(p);
    if (!expected || !(current instanceof HTMLElement)) return;
    if (!expected.isEqualNode(current)) {
      // Filters decorate the live page. Ignore only those decorations.
      const copy = current.cloneNode(true) as HTMLElement;
      copy.classList.remove("change-hidden-paragraph");
      copy.querySelectorAll<HTMLElement>("ins.change-unchecked,del.change-unchecked").forEach(mark => {
        mark.classList.remove("change-unchecked");
        delete mark.dataset.changeAuthor;
      });
      if (!expected.isEqualNode(copy)) return;
    }
    old.add(current);
    current = current.nextSibling;
  }
  // Check every affected ID before detaching any nodes. A shrinking
  // range may reuse IDs of removed owners, never those of a neighbor.
  const article = first.closest("article.lyx-live")!;
  function stageShift(prefix: string, shift?: Shift) {
    const nodes: HTMLElement[] = [];
    const {first:from, count, by} = shift ?? {first:0, count:0, by:0};
    if (shift) {
      if (!Number.isSafeInteger(from) || !Number.isSafeInteger(count) || !Number.isSafeInteger(by) ||
          from < 1 || count < 1 || !by || from+by < 1 || Math.abs(by) > 65536) return;
      for (let i=0; i<count; i++) {
        const id = prefix+(from+i);
        const node = document.getElementById(id);
        if (!node || !isOwner(node,id) || !article.contains(node) || old.has(node.closest("div")!)) return;
        nodes.push(node);
      }
      const start = by > 0 ? from+count : from+by;
      for (let i=0; i<Math.abs(by); i++) {
        const target = document.getElementById(prefix+(start+i));
        if (target && !old.has(target.closest("div")!)) return;
      }
    }
    function rename(i: number) {
      const node = nodes[i];
      node.id = prefix+(from+by+i);
      if (!compact || node.hasAttribute("data-ref")) node.dataset.ref = node.id;
    }
    return {
      available(id: string) {
        const node = document.getElementById(id);
        return !node || old.has(node.closest("div")!) || nodes[Number(id.slice(prefix.length))-from] === node;
      },
      apply() {
        if (by > 0) for (let i=nodes.length-1; i>=0; i--) rename(i);
        if (by < 0) for (let i=0; i<nodes.length; i++) rename(i);
      },
    };
  }
  const base = Number(update.before[0].id.slice(4));
  const delta = update.after.length - update.before.length;
  if (update.tail !== undefined) {
    const consecutive = (p:Paragraph, i:number) => p.id === "tok-" + (base+i);
    if (!update.before.every(consecutive) || !update.after.every(consecutive)) return;
  }
  const tokens = stageShift("tok-", update.tail === undefined ? undefined :
    {first:base+update.before.length, count:update.tail, by:delta});
  const changes = stageShift("change-", update.changes);
  if (!tokens || !changes) return;
  const fresh = document.createDocumentFragment();
  const marks = new Map<string,HTMLElement>();
  for (const p of update.after) {
    if (!tokens.available(p.id)) return;
    const el = build(p);
    if (!el) return;
    for (const mark of el.querySelectorAll<HTMLElement>("ins,del")) {
      if (!changes.available(mark.id) || marks.has(mark.id)) return;
      marks.set(mark.id, mark);
    }
    fresh.append(el);
  }
  const parent = first.parentNode!;
  return () => {
    for (const el of old) el.remove();
    tokens.apply();
    changes.apply();
    parent.insertBefore(fresh,current);
    return marks;
  };
}
