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
}

const opening = /^<div class="standard( change-deleted)?" id="(tok-[1-9]\d*)" data-ref="\2"(?: style="text-align: (left|center|right|justify)")?>$/;

function readParagraphs(html: string, text: (value: string) => string | undefined): Paragraph[] | undefined {
  const result: Paragraph[] = [];
  const stack: Tag[] = [];
  const seen = new Set<string>();
  const parts = html.split(/(<[^<>]*>)/);
  if (parts.length > 1025) return;
  for (let i = 0; i < parts.length; i++) {
    const part = parts[i];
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

// Splitting a Standard paragraph allocates another token. Read the
// unchanged suffix backwards, comparing everything except consecutive
// pairs of id and data-ref attributes. Named anchors stay byte-identical.
function shiftedTail(a: string, b: string, start: number) {
  const marker = ' id="tok-';
  const pair = / id="tok-([1-9]\d*)" data-ref="tok-\1"/y;
  const keepA = a.indexOf(">",start), keepB = b.indexOf(">",start);
  let x = a.length, y = b.length, count = 0, first = 0, delta = 0;
  for (;;) {
    const i = a.lastIndexOf(marker, x - 1), j = b.lastIndexOf(marker, y - 1);
    if (i <= keepA || j <= keepB) break;
    pair.lastIndex = i;
    const before = pair.exec(a);
    const end = pair.lastIndex;
    pair.lastIndex = j;
    const after = pair.exec(b);
    if (!before || !after || a.slice(end,x) !== b.slice(pair.lastIndex,y)) break;
    const from = Number(before[1]), to = Number(after[1]);
    if (!Number.isSafeInteger(from) || !Number.isSafeInteger(to) || from === to) break;
    if (count && (from !== first - 1 || to - from !== delta)) return;
    first = from;
    delta = to - from;
    count++;
    x = i;
    y = j;
  }
  if (!count) return;
  const close = "</div>";
  const left = a.lastIndexOf(close,x), right = b.lastIndexOf(close,y);
  if (left < start || right < start || a.slice(left,x) !== b.slice(right,y)) return;
  return {left:left+close.length, right:right+close.length, count, first, delta};
}

export function paragraphUpdate(a: string, b: string, budget: number, text: (value:string) => string | undefined): ParagraphUpdate | undefined {
  // Expand the differing slice to complete paragraphs. Include the previous
  // one on a pure append or removal so the splice always has a live anchor.
  const marker = '<div class="standard';
  let first = 0;
  while (first < a.length && a.charCodeAt(first) === b.charCodeAt(first)) first++;
  if (first < marker.length || first === Math.min(a.length, b.length)) return;
  const start = a.lastIndexOf(marker, first - marker.length);
  if (start < 0 || first - start > budget) return;
  const tail = shiftedTail(a,b,start);
  let left = tail?.left ?? a.length, right = tail?.right ?? b.length;
  if (!tail) {
    while (left > start && right > start && a.charCodeAt(left - 1) === b.charCodeAt(right - 1)) {
      left--;
      right--;
    }
    const close = "</div>";
    const end = (s: string, pos: number) => s.indexOf(close, Math.max(start, pos - close.length)) + close.length;
    left = end(a, left);
    right = end(b, right);
    if (left < close.length || right < close.length || a.slice(left) !== b.slice(right)) return;
  }
  if (left + right - 2 * start > budget) return;
  const before = readParagraphs(a.slice(start, left), text);
  const after = readParagraphs(b.slice(start, right), text);
  if (!before || !after || before[0].id !== after[0].id) return;
  if (tail) {
    const base = tail.first - before.length;
    const consecutive = (p:Paragraph, i:number) => p.id === "tok-" + (base+i);
    if (after.length - before.length !== tail.delta || !before.every(consecutive) || !after.every(consecutive)) return;
    return {before, after, tail:tail.count};
  }
  return {before, after};
}

/** Runs in the webview. Validate every existing node before the caller
 * commits this splice alongside text and graphic updates. */
export function stageParagraphs(update: ParagraphUpdate): (() => void) | undefined {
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
          child.dataset.ref = child.id;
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
    el.dataset.ref = p.id;
    if (p.align) {
      if (!/^(left|right|center|justify)$/.test(p.align)) return;
      el.setAttribute("style", "text-align: " + p.align);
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
  const tail: HTMLElement[] = [];
  const base = Number(update.before[0].id.slice(4));
  const from = base + update.before.length;
  const delta = update.after.length - update.before.length;
  if (update.tail !== undefined) {
    if (!Number.isSafeInteger(update.tail) || update.tail < 1 || !delta) return;
    const consecutive = (p:Paragraph, i:number) => p.id === "tok-" + (base+i);
    if (!update.before.every(consecutive) || !update.after.every(consecutive)) return;
    const article = first.closest("article.lyx-live")!;
    for (let i=0; i<update.tail; i++) {
      const id = "tok-" + (from+i);
      const node = document.getElementById(id);
      if (!node || node.dataset.ref !== id || !article.contains(node)) return;
      tail.push(node);
    }
    for (let i=0; i<delta; i++) {
      if (document.getElementById("tok-" + (from+tail.length+i))) return;
    }
  }
  const fresh = document.createDocumentFragment();
  for (const p of update.after) {
    const existing = document.getElementById(p.id);
    if (existing && !old.has(existing) && tail[Number(p.id.slice(4))-from] !== existing) return;
    const el = build(p);
    if (!el) return;
    for (const mark of el.querySelectorAll("ins,del")) {
      const owner = document.getElementById(mark.id);
      if (owner && !old.has(owner.closest("div")!)) return;
    }
    fresh.append(el);
  }
  function renumber(i: number) {
    const node = tail[i];
    node.id = "tok-" + (from + delta + i);
    node.dataset.ref = node.id;
  }
  return () => {
    // Move away from the splice on insertion, towards it after a removal.
    if (delta > 0) for (let i=tail.length-1; i>=0; i--) renumber(i);
    first.before(fresh);
    for (const el of old) el.remove();
    if (delta < 0) for (let i=0; i<tail.length; i++) renumber(i);
  };
}
