import { compactOwners, expandedOwner, localMarks, matchingEdge, paragraphUpdate, type ParagraphUpdate } from "./paragraphUpdate";
import { changeAnchors, changesByAuthor, reviewerEdit, sameChangeOwners, type AuthorRow, type ReviewerEdit } from "./previewChanges";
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
  reviewerEdit?: ReviewerEdit;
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

function ownerStart(html: string, id: string) {
  const attr = ' id="' + id + '"';
  return html.indexOf(compactOwners(html) ? attr : attr + ' data-ref="' + id + '"');
}

// Compare the mapped element, including nested changes. IDs and selectors
// alone can both survive a swap. Stop at the matching close, even for a
// paragraph with nested divs, and leave unknown markup for reselection.
function ownerMarkup(html: string, id: string): string | undefined {
  if (!/^[\w-]+$/.test(id)) return;
  const at = ownerStart(html, id);
  if (at < 0) return;
  const start = html.lastIndexOf("<", at);
  if (start < 0) return;
  const tags = /<(\/?)([\w-]+)\b[^<>]*>/g;
  tags.lastIndex = start;
  const opening = tags.exec(html);
  if (!opening || opening.index !== start || opening[1] || tags.lastIndex <= at) return;
  const name = opening[2];
  if (opening[0].endsWith("/>") || /^(br|img|hr|wbr)$/.test(name)) return opening[0];
  let depth = 1;
  while (tags.lastIndex - start <= 65536) {
    const tag = tags.exec(html);
    if (!tag || tags.lastIndex - start > 65536) return;
    if (tag[2] !== name || tag[0].endsWith("/>")) continue;
    depth += tag[1] ? -1 : 1;
    if (!depth) return html.slice(start, tags.lastIndex);
  }
  return;
}

export function unchangedOwner(previous: string, html: string, id: string, update?: PageUpdate): boolean {
  // Each render has a fresh asset directory. The image comparison has
  // already verified the rest of the element, including its dimensions.
  const image = update?.edits.find(edit => edit.image && edit.id === id);
  if (image) return image.before === image.after;
  let body = ownerMarkup(previous, id);
  if (body === undefined) return false;
  if (update?.paragraphs?.changes) {
    // An unchanged paragraph can contain shifted change IDs.
    const {first, count, by} = update.paragraphs.changes;
    const compact = compactOwners(previous);
    const owner = compact ? / id="change-([1-9]\d*)"/g : / id="change-([1-9]\d*)" data-ref="change-\1"/g;
    body = body.replace(owner, (attr,n) => {
      const ordinal = Number(n);
      if (ordinal < first || ordinal >= first+count) return attr;
      const mark = "change-"+(ordinal+by);
      return compact ? ' id="'+mark+'"' : ' id="'+mark+'" data-ref="'+mark+'"';
    });
  }
  return body === ownerMarkup(html, id);
}

// When structural changes force a repaint an old ordinal may name a
// different paragraph. Require the entire formatted paragraph to survive
// uniquely in both revisions. Shared words alone cannot confirm a match.
function uniqueBody(html: string, id: string) {
  if (!/^tok-[1-9]\d*$/.test(id)) return;
  const at = ownerStart(html, id);
  if (at < 0) return;
  const start = html.indexOf(">", at);
  const opening = html.slice(html.lastIndexOf("<", at), start+1);
  const tag = compactOwners(html) ? expandedOwner(opening) : opening;
  if (!tag.startsWith('<div class="standard"')) return;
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

const mapped = /^<(div|p|li|dt|dd|h[1-6]|ins|del|blockquote|span|a)\b[^<>]*? id="([\w-]+)" data-ref="\2"[^<>]*>$/;
const font = /^<(?:em|strong|s|u|span|code)(?: [\w-]+="[^"<>]*")*>$/;

// Find a changed text node's child path from its nearest mapped owner.
// Walk backwards only as far as that owner. An unchanged link, formula
// or disclosure is a single sibling, however many elements it contains.
function textOwner(html: string, start: number) {
  const path = [0];
  const skip: string[] = [];
  let cursor = start;
  while (cursor > 0 && start - cursor < 65536) {
    const at = html.lastIndexOf("<", cursor - 1);
    if (at < 0 || cursor - at > 2048) return;
    const tag = html.slice(at, cursor);
    const match = /^<(\/?)([\w-]+)\b[^<>]*>$/.exec(tag);
    if (!match) return;
    const name = match[2];
    if (match[1]) {
      if (skip.length > 64) return;
      skip.push(name);
    } else if (tag.endsWith("/>") || /^(br|img|hr|wbr)$/.test(name)) {
      if (!skip.length) path[0]++;
    } else if (skip.length) {
      if (skip.pop() !== name) return;
      if (!skip.length) path[0]++;
    } else {
      const owner = mapped.exec(compactOwners(html) ? expandedOwner(tag) : tag);
      if (owner) return {name, id:owner[2], path, content:cursor};
      if (path.length > 32 || !font.test(tag)) return;
      path.unshift(0);
    }
    cursor = html.lastIndexOf(">", at - 1) + 1;
    if (!skip.length && cursor < at) path[0]++;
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
  if (compactOwners(a) !== compactOwners(b)) return;
  if (previous.icons?.length !== next.icons?.length ||
      previous.icons?.some((icon, i) => icon.src !== next.icons?.[i].src)) return;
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
  const first = matchingEdge(a, b, 0, 0);
  if (first === a.length && first === b.length) return sameOwners ? {edits} : undefined;
  if (sameOwners) {
    const leaves = textEdits(a, b, first, edits.slice(), size);
    if (leaves) return leaves;
  }
  const paragraphs = paragraphUpdate(a, b, first, 65536 - size, t => plain(t) ? decodePreviewText(t) : undefined);
  if (!paragraphs) return;
  const shifted = paragraphs.changes;
  if (shifted && (shifted.first+shifted.count-1 !== previous.changes.length ||
      previous.changes.length+shifted.by !== next.changes.length)) return;
  if (sameOwners) return {edits, paragraphs};
  if (shifted || next.changes.length > 4096) {
    const patch = reviewerEdit(previous.changes, next.changes, localMarks(paragraphs.before),
      localMarks(paragraphs.after), shifted?.count ?? 0);
    if (!patch || patch.names.some(name => (size += name.length+1) > 65536)) return;
    return {edits, paragraphs, reviewerEdit:patch};
  }
  // Every split has its own checked names. Share just the new author rows.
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

function textEdits(a: string, b: string, first: number, edits: PageEdit[], size: number): PageUpdate | undefined {
  let left = first, right = first;
  while (left < a.length && right < b.length) {
    // The prefix of this text run was identical. Compare whole runs, then
    // resume on the next '<' so every byte of markup must still match.
    const start = a.lastIndexOf(">", left - 1) + 1;
    const end = a.indexOf("<", left);
    const next = b.indexOf("<", right);
    if (!start || end < 0 || next < 0) return;
    const before = a.slice(start, end);
    const after = b.slice(right - (left - start), next);
    size += before.length + after.length;
    if (size > 65536 || edits.length >= 256 || !plain(before) || !plain(after)) return;
    const owner = textOwner(a, start);
    if (!owner) return;
    const edit: PageEdit = {id:owner.id, before:decodePreviewText(before), after:decodePreviewText(after)};
    if (start !== owner.content || !a.startsWith("</" + owner.name + ">", end)) {
      // Inserting or removing an entire text node changes later paths.
      if (!before || !after) return;
      edit.path = owner.path;
    }
    edits.push(edit);
    const shared = matchingEdge(a, b, end, next);
    left = end + shared;
    right = next + shared;
  }
  return left === a.length && right === b.length ? {edits} : undefined;
}
