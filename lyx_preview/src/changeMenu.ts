import type { AuthorRow, ReviewerEdit } from "./previewChanges";
import type { AuthorFilter, ChangeViewMode } from "./changeView";

/** Embedded in the nonce-protected webview script. Keep browser dependencies inside this function. */
export function bindChangeMenu(post: (message: unknown) => void, updateFocus: () => void) {
  const controls = document.getElementById("lyx-controls")!;
  const trigger = document.getElementById("lyx-change-view") as HTMLButtonElement;
  const menu = document.getElementById("lyx-change-menu")!;
  let checklist = document.getElementById("lyx-authors") as HTMLFieldSetElement | null;
  let all = document.getElementById("lyx-all-authors") as HTMLInputElement | null;
  const notice = document.getElementById("lyx-change-notice")!;
  const modes = Array.from(menu.querySelectorAll<HTMLButtonElement>("button[data-mode]"));
  const authors = Array.from(menu.querySelectorAll<HTMLInputElement>("input[name=author]"));
  const changeSelector = "ins.change-inserted, del.change-deleted";
  const hidden = new Set<HTMLInputElement>();
  // A click can cross a save notification. The host ignores events
  // carrying the old page number, so confirm the latest choice once
  // under the new page number, even after a text-only save.
  let lastChoice: AuthorFilter | undefined;
  function confirmAuthors() {
    if (lastChoice === undefined) return;
    post({type:"changeAuthors", authors:lastChoice});
    lastChoice = undefined;
  }
  // Older CLIs omit the initial decoration. After startup, only a
  // change in the active author filter needs to update these marks.
  function decorate(chip: HTMLElement) {
    const owner = chip.closest(changeSelector);
    if (owner && !owner.classList.contains("change-unchecked")) chip.dataset.changeKind = owner.localName;
    else delete chip.dataset.changeKind;
  }
  if (authors.length && !controls.hasAttribute("data-marked-disclosures")) {
    document.querySelectorAll<HTMLElement>("details.disclose").forEach(decorate);
  }

  function updateControls() {
    const mode = document.body.dataset.mode;
    const active = modes.find(button => button.dataset.mode === mode)!;
    trigger.textContent = active.textContent;
    const count = authors.filter(box => box.checked).length;
    if (mode === "tracked" && count < authors.length) {
      trigger.textContent += count ? ` · ${count} of ${authors.length} authors` : " · No authors";
    }
    for (const button of modes) button.setAttribute("aria-pressed", String(button === active));
    if (checklist) checklist.hidden = mode !== "tracked";
    if (all) {
      all.checked = count === authors.length;
      all.indeterminate = count > 0 && count < authors.length;
    }
  }

  function applyFilter(force = false, replaced?: ReadonlyMap<string,HTMLElement>) {
    // Resolve only the authors that changed. Keep their IDs in the menu instead of
    // retaining a second copy of every change, paragraph and disclosure in JS.
    const paragraphs = new Set<Element>();
    const chips = new Set<HTMLElement>();
    function mark(el: HTMLElement, hide: boolean, author: string) {
      el.classList.toggle("change-unchecked", hide);
      if (hide) el.dataset.changeAuthor = author;
      else delete el.dataset.changeAuthor;
      if (el.firstElementChild) {
        el.querySelectorAll<HTMLElement>("details.disclose").forEach(chip => chips.add(chip));
      }
    }
    for (const box of authors) {
      const hide = !box.checked;
      if (!force && hidden.has(box) === hide) continue;
      if (hide) hidden.add(box);
      else hidden.delete(box);
      // A splice builds undecorated marks. All surviving nodes already
      // have this panel's filter state, even if their IDs shifted.
      if (replaced && (!hide || !replaced.size)) continue;
      for (const anchor of JSON.parse(box.dataset.anchors!) as (number | string)[]) {
        const id = typeof anchor === "number" ? "change-" + anchor : anchor;
        const el = replaced ? replaced.get(id) : document.getElementById(id);
        if (!el?.matches(changeSelector)) continue;
        mark(el, hide, box.value);
        // A single inserted run can start in a Description term and
        // continue in the next definition. The term owns the only ID.
        if (el.parentElement?.localName === "dt") {
          const next = el.parentElement.nextElementSibling?.firstElementChild;
          if (next instanceof HTMLElement && !next.id && next.dataset.ref === id && next.matches("ins.change-inserted")) {
            mark(next, hide, box.value);
          }
        }
        if (el.localName !== "del") continue;
        // A deletion can hide paragraphs inside it, or be the last visible mark
        // of a surrounding deleted paragraph. Reconcile both after all authors.
        if (el.firstElementChild) {
          el.querySelectorAll("div.change-deleted").forEach(p => paragraphs.add(p));
        }
        for (let p = el.parentElement?.closest("div.change-deleted"); p;
          p = p.parentElement?.closest("div.change-deleted")) paragraphs.add(p);
      }
    }
    chips.forEach(decorate);
    for (const paragraph of paragraphs) {
      const visible = Array.from(paragraph.querySelectorAll("del.change-deleted"))
        .some(el => !el.closest("del.change-unchecked"));
      paragraph.classList.toggle("change-hidden-paragraph", !visible);
    }
    notice.textContent = "";
    updateControls();
    updateFocus();
  }

  // IDs in the checklist are the complete change order. Reconstruct the
  // new groups only after checking that each old ID is present exactly once.
  function revisedRows(edit: ReviewerEdit): AuthorRow[] | undefined {
    const {length, offset, remove, names} = edit;
    if (!Number.isSafeInteger(length) || !Number.isSafeInteger(offset) || !Number.isSafeInteger(remove) ||
        offset < 0 || remove < 0 || offset+remove > length ||
        !Array.isArray(names) || !names.every(name => typeof name === "string")) return;
    const previous: string[] = [];
    let count = 0;
    for (const box of authors) {
      let entries: unknown;
      try { entries = JSON.parse(box.dataset.anchors!); } catch { return; }
      if (!Array.isArray(entries)) return;
      for (const n of entries) {
        if (!Number.isSafeInteger(n) || n <= 0 || n > length || previous[n-1] !== undefined) return;
        previous[n-1] = box.value;
        count++;
      }
    }
    if (count !== length) return;
    const groups = new Map<string,AuthorRow>();
    let ordinal = 0;
    function add(name: string) {
      let row = groups.get(name);
      if (!row) groups.set(name,row = {name, anchors:[]});
      row.anchors.push(++ordinal);
    }
    for (let i=0; i<offset; i++) add(previous[i]);
    names.forEach(add);
    for (let i=offset+remove; i<length; i++) add(previous[i]);
    return [...groups.values()];
  }

  // A saved paragraph can introduce the first reviewer or remove the last.
  // Keep the existing menu, its mode and its keyboard handlers in place.
  function refresh(replaced: ReadonlyMap<string,HTMLElement>, rows?: AuthorRow[], selected?: AuthorFilter, edit?: ReviewerEdit) {
    if (!rows) {
      if (hidden.size && replaced.size) applyFilter(true, replaced);
      return;
    }
    if (lastChoice !== undefined) {
      if (lastChoice !== null) {
        const available = new Set(rows.map(row => row.name));
        lastChoice = lastChoice.filter(name => available.has(name));
      }
      selected = lastChoice;
    }
    function addBox(label: string, checked: boolean) {
      const item = document.createElement("label");
      const box = document.createElement("input");
      box.type = "checkbox";
      box.checked = checked;
      item.append(box, " " + label);
      checklist!.append(item);
      return box;
    }

    checklist?.remove();
    checklist = null;
    all = null;
    authors.length = 0;
    hidden.clear();
    if (rows.length) {
      const chosen = selected == null ? null : new Set(selected);
      checklist = document.createElement("fieldset");
      checklist.id = "lyx-authors";
      const legend = document.createElement("legend");
      legend.textContent = "Show changes by";
      checklist.append(legend);
      all = addBox("All authors", false);
      all.id = "lyx-all-authors";
      for (const {name, anchors} of rows) {
        const box = addBox(name + " (" + anchors.length + ")", !chosen || chosen.has(name));
        box.name = "author";
        box.value = name;
        box.dataset.anchors = JSON.stringify(anchors);
        authors.push(box);
      }
      modes.find(button => button.dataset.mode === "clean")!.before(checklist);
    }
    applyFilter(!edit, edit ? replaced : undefined);
  }

  function setMode(mode: ChangeViewMode) {
    document.body.dataset.mode = mode;
    notice.textContent = "";
    updateControls();
    updateFocus();
  }

  function close(restoreFocus: boolean) {
    menu.hidden = true;
    trigger.setAttribute("aria-expanded", "false");
    if (restoreFocus) trigger.focus();
  }
  trigger.addEventListener("click", () => {
    if (!menu.hidden) return close(true);
    menu.hidden = false;
    trigger.setAttribute("aria-expanded", "true");
    modes.find(button => button.dataset.mode === document.body.dataset.mode)?.focus();
  });
  for (const button of modes) {
    button.addEventListener("click", () => {
      const mode = button.dataset.mode as ChangeViewMode;
      setMode(mode);
      post({ type: "changeView", mode });
      if (mode === "tracked" && all) all.focus();
      else close(true);
    });
  }
  menu.addEventListener("change", event => {
    if (!(event.target instanceof HTMLInputElement) || !checklist?.contains(event.target)) return;
    if (event.target === all && all) {
      for (const box of authors) box.checked = all.checked;
    }
    applyFilter();
    lastChoice = all?.checked ? null : authors.filter(box => box.checked).map(box => box.value);
    post({ type: "changeAuthors", authors: lastChoice });
  });
  controls.addEventListener("keydown", event => {
    if (event.key === "Escape" && !menu.hidden) {
      event.preventDefault();
      close(true);
    }
  });
  controls.addEventListener("focusout", event => {
    if (!controls.contains(event.relatedTarget as Node | null)) close(false);
  });
  controls.addEventListener("focusin", () => {
    const selection = window.getSelection();
    if (!selection || selection.isCollapsed || !document.querySelector("article.lyx-live")?.contains(selection.anchorNode)) return;
    const { anchorNode, anchorOffset, focusNode, focusOffset } = selection;
    if (!anchorNode || !focusNode) return;
    // Some browsers collapse the selection onto the control after dispatching focusin.
    queueMicrotask(() => {
      if (selection.isCollapsed && controls.contains(document.activeElement)) {
        selection.setBaseAndExtent(anchorNode, anchorOffset, focusNode, focusOffset);
      }
    });
  });
  document.addEventListener("pointerdown", event => {
    if (!menu.hidden && !controls.contains(event.target as Node)) close(false);
  });
  // Native mouse focus can collapse a document text range before the control's click.
  controls.addEventListener("mousedown", event => event.preventDefault());
  menu.addEventListener("click", event => {
    if (event.target instanceof HTMLInputElement) event.target.focus();
  });

  function revealTarget(el: HTMLElement): HTMLElement | null {
    notice.textContent = "";
    if (document.body.dataset.mode !== "tracked") return el;
    const hiddenBy = new Set<string>();
    for (let n: HTMLElement | null = el; n; n = n.parentElement) {
      if (n.matches("del.change-unchecked")) hiddenBy.add(n.dataset.changeAuthor!);
    }
    if (!hiddenBy.size) return el;
    notice.textContent = `Select ${Array.from(hiddenBy).join(", ")} in Changes → Tracked to see this change.`;
    let blockSelector = "[data-ref]:is(div, details, li, p, blockquote, figure, h1, h2, h3, h4, h5, h6)";
    if (controls.hasAttribute("data-compact")) blockSelector += ", div.standard[id^=tok-]";
    // Search outward in document order. A nearby match needs only a few
    // siblings, even for a hidden edit at the end of a long document.
    const root = el.closest("article.lyx-live");
    if (!root) return null;
    const filter = (n: Node) => (n as Element).matches(blockSelector) ? NodeFilter.FILTER_ACCEPT : NodeFilter.FILTER_SKIP;
    const left = document.createTreeWalker(root, NodeFilter.SHOW_ELEMENT, filter);
    const right = document.createTreeWalker(root, NodeFilter.SHOW_ELEMENT, filter);
    const owner = el.closest<HTMLElement>(blockSelector);
    left.currentNode = right.currentNode = owner ?? el;
    const visible = (n: Node | null) => n && !(n as Element).closest("del.change-unchecked, .change-hidden-paragraph");
    const center = owner ?? right.nextNode();
    if (visible(center)) return center as HTMLElement;
    for (;;) {
      const before = left.previousNode();
      if (visible(before)) return before as HTMLElement;
      const after = right.nextNode();
      if (visible(after)) return after as HTMLElement;
      if (!before && !after) return null;
    }
  }
  applyFilter();
  return { setMode, revealTarget, refresh, revisedRows, confirmAuthors };
}
