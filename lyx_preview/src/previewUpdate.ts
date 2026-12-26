import { paragraphUpdate, type ParagraphUpdate } from "./paragraphUpdate";
import { changeAnchors, changesByAuthor, sameChangeOwners, type AuthorRow } from "./previewChanges";
import type { LiveRender } from "./previewSession";

const entities: Record<string, string> = {
  "&amp;": "&", "&lt;": "<", "&gt;": ">", "&quot;": '"', "&#39;": "'",
};

export function decodePreviewText(text: string): string {
  return text.replace(/&(?:amp|lt|gt|quot|#39);/g, entity => entities[entity]);
}

export interface PageUpdate {
  edits: PageEdit[];
  paragraphs?: ParagraphUpdate;
  reviewers?: AuthorRow[];
}

interface PageEdit {
  image?: true;
  id: string;
  path?: number[];
  before: string;
  after: string;
}

// Only text emitted by lq's HTML escaper can take this path. Character
// references in other producers may need a browser to decode correctly.
function plain(html: string): boolean {
  return !/[<>\r\0]|&(?!(?:amp|lt|gt|quot|#39);)/.test(html);
}

// When structural changes force a repaint an old ordinal may name a
// different paragraph. Require the entire formatted paragraph to survive
// uniquely in both revisions. Shared words alone cannot confirm a match.
function uniqueBody(html: string, id: string) {
  if (!/^tok-[1-9]\d*$/.test(id)) return;
  const marker = ' id="' + id + '" data-ref="' + id + '"';
  const at = html.indexOf(marker);
  if (at < 0 || !html.startsWith('<div class="standard"', html.lastIndexOf("<", at))) return;
  const start = html.indexOf(">", at);
  const end = html.indexOf("</div>", start);
  if (start < 0 || end <= start || end - start > 65536) return;
  const body = html.slice(start, end + 6);
  if (html.indexOf(body) !== start || html.indexOf(body, start + 1) >= 0) return;
  return body;
}

export function confirmsParagraph(previous: string, oldId: string, html: string, id: string, selected: string): boolean {
  if (!selected) return false;
  const body = uniqueBody(previous, oldId);
  if (!body || body !== uniqueBody(html, id)) return false;
  const text = body.slice(1, -6).replace(/<\/?(?:em|strong|s|u)>/g, "");
  if (!plain(text)) return false;
  const decoded = decodePreviewText(text);
  const pos = decoded.indexOf(selected);
  return pos >= 0 && pos === decoded.lastIndexOf(selected);
}

const mapped = /^<(div|p|li|dt|dd|h[1-6]|ins|del|blockquote)\b[^<>]*? id="([\w-]+)" data-ref="\2"[^<>]*>$/;
const font = /^<(\/?)(em|strong|s|u|span)(?: [\w-]+="[^"<>]*")*>$/;

// Scan back over LyX font tags and inline graphics. The prefix through the opening tag
// must have been identical since the last completed owner.
function ownerAt(html: string, diff: number) {
  let cursor = diff;
  while (cursor > 0 && diff - cursor < 65536) {
    const start = html.lastIndexOf("<", cursor - 1);
    if (start < 0 || diff - start > 65536) return;
    const content = html.indexOf(">", start) + 1;
    if (!content || content > cursor || content - start > 2048) return;
    const tag = html.slice(start, content);
    const owner = mapped.exec(tag);
    if (owner) return { name: owner[1], id: owner[2], content };
    if (!font.test(tag) && !tag.startsWith("<img ")) return;
    cursor = start;
  }
  return;
}

// File graphics have a per-render source URL and a per-panel webview URI.
// Compare their stable markup, including dimensions and accessible names.
// Refresh every file, even when new bytes were saved at the same path.
function fileImages(html: string) {
  const files = new Map<string, string>();
  let valid = true;
  const source = /<img src="[^"<>]*" data-filepath="([^"<>]+)"((?: style="[^"<>]*")? id="([\w-]+)" data-ref="\3"[^<>]*)>/g;
  const body = html.replace(source, (_tag, path: string, attrs: string, id: string) => {
    if (files.size >= 256 || files.has(id) || !plain(path)) valid = false;
    else files.set(id, decodePreviewText(path));
    return "<img" + attrs + ">";
  });
  return valid && !body.includes("data-filepath=") ? { body, files } : undefined;
}

/** Prefer editing existing text leaves. Small structural changes can also
 * replace a bounded group of adjacent Standard paragraphs. */
export function pageUpdate(previous: LiveRender, next: LiveRender): PageUpdate | undefined {
  let a = previous.html, b = next.html;
  if (previous.diagnostics.length !== next.diagnostics.length ||
      previous.diagnostics.some(({code, message}, i) =>
        code !== next.diagnostics[i].code || message !== next.diagnostics[i].message)) {
    return;
  }

  const edits: PageEdit[] = [];
  let size = 0;
  if (a.includes("data-filepath=") || b.includes("data-filepath=")) {
    const old = fileImages(a), fresh = fileImages(b);
    if (!old || !fresh || old.files.size !== fresh.files.size) return;
    for (const [id, before] of old.files) {
      const after = fresh.files.get(id);
      if (!after) return;
      size += before.length + after.length;
      if (size > 65536) return;
      edits.push({id, before, after, image:true});
    }
    a = old.body;
    b = fresh.body;
  }
  const sameOwners = sameChangeOwners(previous.changes, next.changes);
  if (a === b) return sameOwners ? {edits} : undefined;
  if (sameOwners) {
    const leaves = textEdits(a, b, edits.slice(), size);
    if (leaves) return leaves;
  }
  const paragraphs = paragraphUpdate(a, b, 65536 - size, t => plain(t) ? decodePreviewText(t) : undefined);
  if (!paragraphs) return;
  if (sameOwners) return {edits, paragraphs};
  // Every split has its own checked names. Share just the new author rows.
  if (next.changes.length > 4096) return;
  const reviewers: AuthorRow[] = [];
  for (const [name, group] of changesByAuthor(next.changes)) {
    const anchors = changeAnchors(next.changes, group);
    size += name.length;
    for (const id of anchors) size += typeof id === "string" ? id.length : 6;
    if (size > 65536) return;
    reviewers.push({name, anchors});
  }
  return {edits, paragraphs, reviewers};
}

function textEdits(a: string, b: string, edits: PageEdit[], size: number): PageUpdate | undefined {
  let left = 0, right = 0;
  while (left < a.length && right < b.length) {
    if (a.charCodeAt(left) === b.charCodeAt(right)) {
      left++;
      right++;
      continue;
    }
    const owner = ownerAt(a, left);
    if (!owner) return;
    const begin = owner.content;
    right -= left - begin;
    left = begin;
    // Within a styled owner, unchanged tags and text boundaries give
    // every text node the same child path on both pages. Never accept
    // markup, new siblings or removed text nodes as font-run edits.
    const stack = [owner.name];
    const path = [0];
    while (stack.length) {
      const end = a.indexOf("<", left);
      const nextEnd = b.indexOf("<", right);
      if (end < 0 || nextEnd < 0 || end - begin > 65536) return;
      const stop = a.indexOf(">", end) + 1;
      if (!stop || stop - end > 2048) return;
      const tag = a.slice(end, stop);
      if (!b.startsWith(tag, nextEnd)) return;
      const before = a.slice(left, end);
      const after = b.slice(right, nextEnd);
      if (before !== after) {
        size += before.length + after.length;
        if (size > 65536 || edits.length >= 256 || !plain(before) || !plain(after)) return;
        const edit: PageEdit = {id:owner.id, before:decodePreviewText(before), after:decodePreviewText(after)};
        if (left !== begin || tag !== "</" + owner.name + ">") {
          if (!before || !after) return;
          edit.path = path.slice();
        }
        edits.push(edit);
      }
      left = stop;
      right = nextEnd + tag.length;
      if (tag === "</" + stack.at(-1) + ">") {
        stack.pop();
        path.pop();
        if (path.length) path[path.length - 1]++;
      } else if (tag.startsWith("<img ")) {
        path[path.length - 1] += before ? 2 : 1;
      } else {
        const open = font.exec(tag);
        if (!open || open[1] || stack.length > 32) return;
        if (before) path[path.length - 1]++;
        path.push(0);
        stack.push(open[2]);
      }
    }
  }
  return left === a.length && right === b.length ? {edits} : undefined;
}
