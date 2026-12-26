import { sameChangeOwners } from "./previewChanges";
import type { LiveRender } from "./previewSession";

const entities: Record<string, string> = {
  "&amp;": "&", "&lt;": "<", "&gt;": ">", "&quot;": '"', "&#39;": "'",
};

export function decodePreviewText(text: string): string {
  return text.replace(/&(?:amp|lt|gt|quot|#39);/g, entity => entities[entity]);
}

export interface TextEdit {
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

const mapped = /^<(div|p|li|dt|dd|h[1-6]|ins|del|blockquote)\b[^<>]*? id="([\w-]+)" data-ref="\2"[^<>]*>$/;
const font = /^<(\/?)(em|strong|s|u|span)(?: [\w-]+="[^"<>]*")*>$/;

// Scan back over LyX font tags only. The prefix through the opening tag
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
    if (!font.test(tag)) return;
    cursor = start;
  }
  return;
}

/** Reuse a loaded page only when its controls, diagnostics and all
 * markup are unchanged. Changed leaf text is sent as data, never HTML.
 * Larger rewrites and images use the normal complete page replacement. */
export function textEdits(previous: LiveRender, next: LiveRender): TextEdit[] | undefined {
  const a = previous.html, b = next.html;
  if (a.includes("data-filepath=") ||
      previous.diagnostics.length !== next.diagnostics.length ||
      previous.diagnostics.some(({code, message}, i) =>
        code !== next.diagnostics[i].code || message !== next.diagnostics[i].message) ||
      !sameChangeOwners(previous.changes, next.changes)) {
    return;
  }

  const edits: TextEdit[] = [];
  if (a === b) return edits;
  let left = 0, right = 0, size = 0;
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
        const edit: TextEdit = {id:owner.id, before:decodePreviewText(before), after:decodePreviewText(after)};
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
      } else {
        const open = font.exec(tag);
        if (!open || open[1] || stack.length > 32) return;
        if (before) path[path.length - 1]++;
        path.push(0);
        stack.push(open[2]);
      }
    }
  }
  return left === a.length && right === b.length ? edits : undefined;
}
