/**
 * Embedded in the webview. Project a selection onto its anchor's editable
 * text, without copying the selected DOM on each pointer movement.
 */
export function selectionLqText(sel: Selection, owner: Element, multi: boolean): string {
  if (sel.isCollapsed || !sel.rangeCount) return "";
  let range = sel.getRangeAt(0);
  if (multi) {
    // Range boundaries are in document order, including for backward drags.
    range = range.cloneRange();
    const bounds = document.createRange();
    bounds.selectNodeContents(owner);
    if (range.compareBoundaryPoints(Range.START_TO_START, bounds) < 0) {
      range.setStart(bounds.startContainer, bounds.startOffset);
    }
    if (range.compareBoundaryPoints(Range.END_TO_END, bounds) > 0) {
      range.setEnd(bounds.endContainer, bounds.endOffset);
    }
  }
  if (range.collapsed) return "";

  const mode = document.body.dataset.mode;
  const hidden = mode === "original" ? "ins.change-inserted"
    : mode === "clean" ? "del.change-deleted, div.change-deleted"
    : "del.change-unchecked, .change-hidden-paragraph";
  const skip = hidden + ", .heading-number, .change-paragraph-break, .float-caption-prefix," +
    " .layout-label, .eqno, .abstract_label, .appendix-label, .bibitemlabel, .bibtexlabel," +
    " .generated-list, .outline-list, .included-source, nav.toc, div.bibtexentry, div.nomencl, div.index";

  function after(node: Node): Node | null {
    for (let n: Node | null = node; n; n = n.parentNode) {
      if (n.nextSibling) return n.nextSibling;
    }
    return null;
  }

  const { startContainer, startOffset, endContainer, endOffset } = range;
  // Text offsets address UTF-16 units, element offsets address child nodes.
  let node: Node | null = startContainer.nodeType === Node.TEXT_NODE ? startContainer
    : startContainer.childNodes.item(startOffset) ?? after(startContainer);
  const stop = endContainer.nodeType === Node.TEXT_NODE ? after(endContainer)
    : endContainer.childNodes.item(endOffset) ?? after(endContainer);
  // The start may itself be inside generated content or a filtered deletion.
  for (let p = node?.parentElement; p; p = p.parentElement) {
    if (p.matches(skip)) {
      if (p.contains(endContainer)) return "";
      node = after(p);
    }
  }

  const text: string[] = [];
  const specials: Array<[number, string]> = [];
  let prose = false;
  while (node && node !== stop) {
    if (node.nodeType === Node.ELEMENT_NODE) {
      if ((node as Element).matches(skip)) {
        if (node.contains(endContainer)) break;
      } else if (node.firstChild) {
        node = node.firstChild;
        continue;
      }
    } else if (node.nodeType === Node.TEXT_NODE) {
      const raw = node.nodeValue ?? "";
      const selected = raw.slice(node === startContainer ? startOffset : 0, node === endContainer ? endOffset : undefined);
      const spelling = selected === raw && node.parentElement?.classList.contains("specialchar")
        ? node.parentElement.dataset.lqText : undefined;
      if (spelling && !prose) specials.push([text.length, spelling]);
      else if (/\S/.test(selected)) prose = true;
      text.push(selected);
    }
    node = after(node);
  }
  // Mixed prose uses the visible glyph. A complete SpecialChar-only selection
  // needs the literal spelling returned by lq read --text-only (DL145).
  if (!prose) for (const [index, spelling] of specials) text[index] = spelling;
  return text.join("");
}
