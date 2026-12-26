// A small set of ordinary LyX paragraphs can change their font runs or
// split on save. Describe those runs as text and style data. Unrecognized
// markup (including nested insets) needs a new page.
type Run = string | { tag: string; children: Run[] };
interface Paragraph {
  id: string;
  align?: string;
  children: Run[];
}

export interface ParagraphUpdate {
  before: Paragraph[];
  after: Paragraph[];
}

const opening = /^<div class="standard" id="(tok-[1-9]\d*)" data-ref="\1"(?: style="text-align: (left|center|right|justify)")?>$/;

function readParagraphs(html: string, text: (value: string) => string | undefined): Paragraph[] | undefined {
  const result: Paragraph[] = [];
  const stack: {tag: string; children: Run[]}[] = [];
  const seen = new Set<string>();
  const parts = html.split(/(<[^<>]*>)/);
  if (parts.length > 1025) return;
  for (let i = 0; i < parts.length; i++) {
    const part = parts[i];
    if (!part) continue;
    const parent = stack.at(-1);
    if (!parent) {
      const match = opening.exec(part);
      if (!match || seen.has(match[1])) return;
      const [, id, align] = match;
      seen.add(id);
      const children: Run[] = [];
      result.push({id, align, children});
      stack.push({tag:"div", children});
    } else if (i % 2 === 0) {
      const value = text(part);
      if (value === undefined) return;
      parent.children.push(value);
    } else if (part === "</" + parent.tag + ">") {
      stack.pop();
    } else {
      const font = /^<(em|strong|s|u)>$/.exec(part);
      if (!font || stack.length > 16) return;
      const child = {tag:font[1], children:[]};
      parent.children.push(child);
      stack.push(child);
    }
  }
  if (stack.length || !result.length) return;
  return result;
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
  let left = a.length, right = b.length;
  while (left > start && right > start && a.charCodeAt(left - 1) === b.charCodeAt(right - 1)) {
    left--;
    right--;
  }
  const close = "</div>";
  const end = (s: string, pos: number) => s.indexOf(close, Math.max(start, pos - close.length)) + close.length;
  left = end(a, left);
  right = end(b, right);
  if (left < close.length || right < close.length || left + right - 2 * start > budget ||
      a.slice(left) !== b.slice(right)) return;
  const before = readParagraphs(a.slice(start, left), text);
  const after = readParagraphs(b.slice(start, right), text);
  if (!before || !after || before[0].id !== after[0].id) return;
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
        if (!/^(em|strong|s|u)$/.test(run.tag)) return false;
        const child = document.createElement(run.tag);
        if (!fill(child, run.children)) return false;
        parent.append(child);
      }
    }
    return true;
  }
  function build(p: Paragraph) {
    if (!/^tok-[1-9]\d*$/.test(p.id)) return;
    const el = document.createElement("div");
    el.className = "standard";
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
    if (!expected || !(current instanceof HTMLElement) || !expected.isEqualNode(current)) return;
    old.add(current);
    current = current.nextSibling;
  }
  const fresh = document.createDocumentFragment();
  for (const p of update.after) {
    const existing = document.getElementById(p.id);
    if (existing && !old.has(existing)) return;
    const el = build(p);
    if (!el) return;
    fresh.append(el);
  }
  return () => {
    first.before(fresh);
    for (const el of old) el.remove();
  };
}
