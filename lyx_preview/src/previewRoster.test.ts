import fc from "fast-check";
import { PreviewPanels } from "./previewPanels";
import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { PreviewRoster } from "./previewRoster";

const A = "C:/docs/a.lyx";
const B = "C:/docs/b.lyx";

describe("preview roster", () => {
  it("keeps two files registered", () => {
    const roster = new PreviewRoster();
    roster.open(A);
    roster.open(B);
    assert.equal(roster.isOpen(A), true);
    assert.equal(roster.isOpen(B), true);
  });

  it("does not add a duplicate for a second open of the same path", () => {
    const roster = new PreviewRoster();
    assert.equal(roster.open(A), true);
    assert.equal(roster.open(A), false);
    if (process.platform === "win32") assert.equal(roster.open("C:\\docs\\a.lyx"), false);
    assert.equal(roster.size, 1);
  });

  it("closing one leaves the other", () => {
    const roster = new PreviewRoster();
    roster.open(A);
    roster.open(B);
    roster.close(B);
    assert.equal(roster.isOpen(A), true);
    assert.equal(roster.isOpen(B), false);
  });
});

describe("preview outline focus", () => {
  it("activate preview A then B focuses B", () => {
    const roster = new PreviewRoster();
    roster.open(A);
    roster.open(B);
    roster.activatePreview(A);
    roster.activatePreview(B);
    assert.equal(roster.focusedPath(), B);
  });

  it("activate .lyx A focuses A", () => {
    const roster = new PreviewRoster();
    roster.open(B);
    roster.activatePreview(B);
    roster.activateEditor(A);
    assert.equal(roster.focusedPath(), A);
  });

  it("mark preview inactive (outline click) keeps focused B", () => {
    const roster = new PreviewRoster();
    roster.open(A);
    roster.open(B);
    roster.activatePreview(A);
    roster.activatePreview(B);
    roster.markPreviewInactive(B);
    assert.equal(roster.focusedPath(), B);
  });

  it("ignores .lyx activation during an outline click", () => {
    const roster = new PreviewRoster();
    roster.open(B);
    roster.activatePreview(B);
    roster.beginOutlineClick();
    roster.activateEditor(A);
    roster.endOutlineClick();
    assert.equal(roster.focusedPath(), B);
  });
});

describe("outline scroll and mode target", () => {
  it("with A and B open and outline on A, scroll target is A not B", () => {
    const roster = new PreviewRoster();
    roster.open(A);
    roster.open(B);
    roster.activatePreview(B);
    roster.activatePreview(A);
    assert.equal(roster.scrollTarget(), A);
  });

  it("mode command targets focused path", () => {
    const roster = new PreviewRoster();
    roster.open(A);
    roster.open(B);
    roster.activatePreview(A);
    roster.activatePreview(B);
    assert.equal(roster.modeTarget(), B);
  });
});

describe("close preview focus", () => {
  it("close focused B with A remaining focuses A", () => {
    const roster = new PreviewRoster();
    roster.open(A);
    roster.activatePreview(A);
    roster.open(B);
    roster.activatePreview(B);
    roster.close(B);
    assert.equal(roster.focusedPath(), A);
    assert.equal(roster.isOpen(A), true);
  });

  it("close last focuses empty", () => {
    const roster = new PreviewRoster();
    roster.open(A);
    roster.activatePreview(A);
    roster.close(A);
    assert.equal(roster.focusedPath(), undefined);
  });

  it("close last restores the active .lyx editor", () => {
    const roster = new PreviewRoster();
    roster.open(B);
    roster.activatePreview(B);
    roster.close(B, A);
    assert.equal(roster.focusedPath(), A);
    assert.equal(roster.isOpen(B), false);
  });

  it("closing a preview while that file’s editor is focused keeps the editor", () => {
    const roster = new PreviewRoster();
    roster.open(A);
    roster.open(B);
    roster.activatePreview(A);
    roster.activatePreview(B);
    roster.activateEditor(B);
    roster.close(B);
    assert.equal(roster.focusedPath(), B);
    assert.equal(roster.isOpen(A), true);
  });
});

describe("Preview focus across files", () => {
  const files = [A, B, "C:/docs/chapter # 文.lyx"];
  it("keeps Outline and view commands with the last focused file through split close and reopen", () => {
    const action = fc.record({
      file: fc.integer({min: 0, max: files.length - 1}),
      op: fc.constantFrom("open", "open", "focus", "blur", "editor", "close"),
      split: fc.nat(10), reverse: fc.boolean(), restoreEditor: fc.boolean(),
    });
    fc.assert(fc.property(fc.array(action, {minLength:1, maxLength:100}), steps => {
      const roster = new PreviewRoster(), panels = new PreviewPanels<number>();
      const opened = new Map<number, number>();
      const order: number[] = [];
      const mru: number[] = [];
      let focus: {file: number; kind: "preview" | "editor"} | undefined;
      let active: number | undefined;
      for (const [i, {file, op, split, reverse, restoreEditor}] of steps.entries()) {
        const path = reverse && process.platform === "win32" ? files[file].replaceAll("/", "\\") : files[file];
        const current = order.filter(id => opened.get(id) === file);
        const chosen = current[split % current.length];
        if (op === "open") {
          const first = current.length === 0;
          assert.equal(panels.add(i, path), first);
          assert.equal(roster.open(path), first);
          opened.set(i, file);
          order.unshift(i);
          if (first) mru.push(file);
        } else if (op === "editor") {
          assert.equal(roster.activateEditor(path), true);
          focus = {file, kind:"editor"};
        } else if (chosen !== undefined) {
          if (op === "focus") {
            panels.activate(chosen);
            roster.activatePreview(path);
            active = chosen;
            order.unshift(...order.splice(order.indexOf(chosen), 1));
            mru.unshift(...mru.splice(mru.indexOf(file), 1));
            focus = {file, kind:"preview"};
          } else if (op === "blur") {
            panels.deactivate(chosen);
            roster.markPreviewInactive(path);
            if (active === chosen) active = undefined;
          } else {
            assert.equal(panels.remove(chosen), current.length === 1);
            order.splice(order.indexOf(chosen), 1);
            if (active === chosen) active = undefined;
            if (current.length === 1) {
              mru.splice(mru.indexOf(file), 1);
              roster.close(path, restoreEditor ? A : undefined);
              if (focus?.kind === "preview" && focus.file === file) {
                focus = mru.length ? {file: mru[0], kind:"preview"} :
                  restoreEditor ? {file:0, kind:"editor"} : undefined;
              }
            }
          }
        }
        assert.equal(panels.active(), active);
        assert.equal(roster.size, mru.length);
        assert.equal(roster.scrollTarget(), focus && files[focus.file]);
        assert.equal(roster.modeTarget(), focus && mru.includes(focus.file) ? files[focus.file] : undefined);
        for (const [index, filePath] of files.entries()) {
          const splits = order.filter(id => opened.get(id) === index);
          if (active !== undefined && splits.includes(active)) splits.unshift(...splits.splice(splits.indexOf(active), 1));
          assert.deepEqual(panels.forFile(filePath), splits);
          assert.equal(panels.find(filePath), splits[0]);
          assert.equal(roster.showsOutline(filePath), index === focus?.file);
        }
      }
    }), { numRuns: 250 });
  });

  it("protects the chosen outline from transient editor activation until every reveal finishes", () => {
    fc.assert(fc.property(fc.integer({min: 1, max: 20}), fc.boolean(), (overlap, close) => {
      const roster = new PreviewRoster();
      roster.open(A);
      roster.open(B);
      roster.activatePreview(B);
      for (let i = 0; i < overlap; i++) roster.beginOutlineClick();
      if (close) roster.close(B);
      for (let i = 0; i < overlap; i++) {
        assert.equal(roster.activateEditor("C:/other.lyx"), false);
        assert.equal(roster.scrollTarget(), close ? A : B);
        roster.endOutlineClick();
      }
      assert.equal(roster.activateEditor("C:/other.lyx"), true);
      assert.equal(roster.modeTarget(), undefined);
    }));
  });
});
