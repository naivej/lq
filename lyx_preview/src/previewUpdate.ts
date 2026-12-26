import type { LiveRender } from "./previewSession";

const entities: Record<string, string> = {
  "&amp;": "&", "&lt;": "<", "&gt;": ">", "&quot;": '"', "&#39;": "'",
};

export function decodePreviewText(text: string): string {
  return text.replace(/&(?:amp|lt|gt|quot|#39);/g, entity => entities[entity]);
}

export interface TextEdit {
  id: string;
  before: string;
  after: string;
}

// Only text emitted by lq's HTML escaper can take this path. Character
// references in other producers may need a browser to decode correctly.
function plain(html: string): boolean {
  return !/[<>\r\0]|&(?!(?:amp|lt|gt|quot|#39);)/.test(html);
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
      previous.changes.length !== next.changes.length ||
      previous.changes.some(({author, anchorId, ordinal}, i) =>
        author !== next.changes[i].author || anchorId !== next.changes[i].anchorId || ordinal !== next.changes[i].ordinal)) {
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
    // Rewind within the shared prefix to the opening tag. Require a
    // single text node immediately followed by the matching closing tag.
    const start = a.lastIndexOf(">", left - 1) + 1;
    const tag = a.lastIndexOf("<", start - 1);
    if (tag < 0 || start - tag > 2048 || edits.length >= 256) return;
    const owner = /^<(div|p|li|dt|dd|h[1-6]|ins|del|blockquote)\b[^<>]*? id="([\w-]+)" data-ref="\2"[^<>]*>$/.exec(a.slice(tag, start));
    if (!owner) return;
    const end = a.indexOf("<", left);
    const nextEnd = b.indexOf("<", right);
    const close = "</" + owner[1] + ">";
    if (end < 0 || nextEnd < 0 || !a.startsWith(close, end) || !b.startsWith(close, nextEnd)) return;
    const before = a.slice(start, end);
    const after = b.slice(right - (left - start), nextEnd);
    size += before.length + after.length;
    if (size > 65536 || !plain(before) || !plain(after)) return;
    edits.push({id:owner[2], before:decodePreviewText(before), after:decodePreviewText(after)});
    left = end + close.length;
    right = nextEnd + close.length;
  }
  return left === a.length && right === b.length ? edits : undefined;
}
