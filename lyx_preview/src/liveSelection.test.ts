import fc from "fast-check";
import assert from "node:assert/strict";
import { existsSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { describe, it } from "node:test";
import { setTimeout as delay } from "node:timers/promises";
import {
  LQSEL_FILENAME,
  LiveSelectionPersister,
  LiveSelectionStore,
  compactSelector,
  deleteLiveSelectionFile,
  formatLiveSelectionJson,
  isObjectOnlyCommandInsetSelector,
  parseLiveSelectionJson,
  parseSelectMessage,
  readLiveSelectionFile,
  rematchSelection,
  resolveLiveSelectionPath,
  resolveSelection,
  writeLiveSelectionFile,
  type LiveSelectionRecord,
} from "./liveSelection";
import { TokenIndex } from "./previewTokens";
import type { LiveChangeEntry, LiveRender, LiveToken } from "./previewSession";
import { pageUpdate } from "./previewUpdate";

const tokens: LiveToken[] = [
  { id: "tok-1", bundle: { selector: "layout[Standard]:nth-match(12)" } },
  {
    id: "tok-2",
    bundle: {
      selector: "inset[Tabular]:nth-match(1) inset[Text]:nth-match(2) layout[Plain Layout]",
    },
  },
  { id: "change-3", bundle: { selector: "layout[Standard]:nth-match(4)" } },
  { id: "tok-cite", bundle: { selector: "inset[CommandInset citation]:nth-match(1)" } },
  { id: "tok-href", bundle: { selector: "layout[Standard]:nth-match(1) inset[CommandInset href]:nth-match(2)" } },
];

const baseCtx = {
  file: "/tmp/doc.lyx",
  diskHash: "abc",
  stale: false,
  mode: "tracked" as const,
  capturedAt: "2026-08-24T12:00:00.000Z",
};

describe("parseSelectMessage", () => {
  it("parses caret vs highlight and multi", () => {
    assert.deepEqual(
      parseSelectMessage({ type: "select", id: "tok-1", selectedText: "", multi: false }),
      { id: "tok-1", selectedText: "", multi: false },
    );
    assert.deepEqual(
      parseSelectMessage({ type: "select", id: "tok-1", selectedText: "phrase", multi: true }),
      { id: "tok-1", selectedText: "phrase", multi: true },
    );
    assert.equal(parseSelectMessage({ type: "changeFocus", id: "change-1" }), undefined);
    assert.equal(parseSelectMessage({ type: "select", id: "" }), undefined);
    assert.deepEqual(parseSelectMessage({ type: "select", id: null }), {
      id: null,
      selectedText: "",
      multi: false,
    });
  });
});

describe("resolveSelection / store", () => {
  it("builds a record from a token id", () => {
    const record = resolveSelection(tokens, "tok-1", "the phrase", false, baseCtx);
    assert.deepEqual(record, {
      file: "/tmp/doc.lyx",
      diskHash: "abc",
      stale: false,
      mode: "tracked",
      selector: "layout[Standard]:nth-match(12)",
      selectedText: "the phrase",
      changeId: null,
      multi: false,
      capturedAt: "2026-08-24T12:00:00.000Z",
    });
  });

  it("publishes saved owner and Include lines while the selection has a matching token", () => {
    const via = { file: baseCtx.file, selector: "inset[CommandInset include]" };
    const bundle = { selector: "layout[Standard]", file: "/tmp/child.lyx", diskHash: "child-hash" };
    const token = { id: "tok-1", bundle: { ...bundle, line: 9, via: { ...via, line: 14 } } };
    const captured = resolveSelection([token], token.id, "text", false, baseCtx)!;
    const expected = {
      file: bundle.file,
      diskHash: bundle.diskHash,
      stale: false,
      mode: baseCtx.mode,
      selector: bundle.selector,
      selectedText: "text",
      changeId: null,
      multi: false,
      capturedAt: baseCtx.capturedAt,
      line: 9,
      via: { ...via, line: 14 },
    };
    assert.deepEqual(captured, expected);
    assert.deepEqual(parseLiveSelectionJson(formatLiveSelectionJson(captured)), expected);

    const updated = { ...token, bundle: { ...bundle, line: 10, via: { ...via, line: 15 } } };
    const next = rematchSelection(captured, [updated], baseCtx.file, baseCtx.diskHash, false);
    assert.deepEqual(next, { ...expected, line: 10, via: { ...via, line: 15 } });

    const off = rematchSelection(next, [{ ...token, bundle: { ...bundle, via } }], baseCtx.file, baseCtx.diskHash, false);
    assert.ok(!Object.hasOwn(off, "line"));
    assert.deepEqual(off.via, via);
    assert.deepEqual(parseLiveSelectionJson(formatLiveSelectionJson(off)), off);

    const missing = rematchSelection(next, [], baseCtx.file, baseCtx.diskHash, false);
    assert.equal(missing.stale, true);
    assert.ok(!Object.hasOwn(missing, "line"));
    assert.deepEqual(missing.via, via);
    assert.deepEqual(next, { ...expected, line: 10, via: { ...via, line: 15 } });

    for (const line of [0, -1, 1.5, "12", null, 2 ** 32]) {
      assert.equal(parseLiveSelectionJson(JSON.stringify({ ...expected, line })), undefined);
      assert.equal(parseLiveSelectionJson(JSON.stringify({ ...expected, via: { ...via, line } })), undefined);
    }
  });

  it("rematches the selected Include when the same child is included twice", () => {
    const child = { selector: "layout[Standard]", file: "/tmp/child.lyx", diskHash: "child-hash", line: 9 };
    const first = { id: "tok-1", bundle: { ...child, via: { file: baseCtx.file, selector: "inset[CommandInset include]:nth-match(1)", line: 14 } } };
    const second = { id: "tok-2", bundle: { ...child, via: { file: baseCtx.file, selector: "inset[CommandInset include]:nth-match(2)", line: 19 } } };
    const captured = resolveSelection([first, second], second.id, "text", false, baseCtx)!;
    const refreshed = { ...second, bundle: { ...second.bundle, via: { ...second.bundle.via, line: 20 } } };
    const next = rematchSelection(captured, [first, refreshed], baseCtx.file, baseCtx.diskHash, false);
    assert.deepEqual(next.via, refreshed.bundle.via);
    const missing = rematchSelection(next, [first], baseCtx.file, baseCtx.diskHash, false);
    assert.equal(missing.stale, true);
    assert.ok(!Object.hasOwn(missing, "line"));
    assert.ok(!Object.hasOwn(missing.via!, "line"));
  });

  it("forces empty selectedText for cite/href CommandInset tokens (DL145 J2)", () => {
    assert.equal(isObjectOnlyCommandInsetSelector("inset[CommandInset citation]:nth-match(1)"), true);
    assert.equal(isObjectOnlyCommandInsetSelector("layout[Standard]:nth-match(12)"), false);
    const cite = resolveSelection(tokens, "tok-cite", "Abernethy et al. (2003)", false, baseCtx);
    assert.equal(cite?.selectedText, "");
    assert.equal(cite?.selector, "inset[CommandInset citation]:nth-match(1)");
    const href = resolveSelection(tokens, "tok-href", "lyx.org", false, baseCtx);
    assert.equal(href?.selectedText, "");
  });

  it("sets changeId for change owners and omits coords", () => {
    const cell = resolveSelection(tokens, "tok-2", "", false, baseCtx);
    assert.equal("coords" in (cell ?? {}), false);
    assert.equal(
      cell?.selector,
      "inset[Tabular]:nth-match(1) inset[Text]:nth-match(2) layout[Plain Layout]",
    );
    const change = resolveSelection(tokens, "change-3", "x", false, baseCtx);
    assert.equal(change?.changeId, "change-3");
    assert.equal(change?.selector, "layout[Standard]:nth-match(4)");
  });

  it("only shifts a saved Include selection into the same child occurrence", () => {
    fc.assert(fc.property(fc.integer({min:1,max:25}), fc.integer({min:1,max:9}),
      fc.constantFrom("same","other-file","other-include","other-parent"), fc.boolean(),
      (occurrence, count, origin, compact) => {
        const store = new LiveSelectionStore();
        const file = "/tmp/child.lyx";
        const selector = "layout[Standard]:nth-match(1)";
        const via = {file:baseCtx.file, selector:"inset[CommandInset include]:nth-match("+occurrence+")", line:2};
        const token = {id:"tok-2", bundle:{selector, file, diskHash:"before", via, line:3}};
        store.applySelect([token], token.id, "word", false, baseCtx);
        const after = Array.from({length:count+1}, (_,i) => ({id:"tok-"+(i+1), deleted:false, children:["part "+i]}));
        const nextVia = {...via, line:9};
        if (origin === "other-parent") nextVia.file = "/tmp/another-master.lyx";
        if (origin === "other-include") nextVia.selector += "2";
        const child = {file:origin === "other-file" ? "/tmp/other.lyx" : file, diskHash:"after", via:nextVia};
        const target = {id:"tok-"+(count+2), bundle:{selector, ...child, line:8}};
        const rows = [...after.map(({id})=>({id,bundle:{selector}})),target];
        const tokens = compact ? new TokenIndex({
          ids:rows.map((_,i)=>i+1), selectors:rows.map(()=>selector),
          lines:rows.map((_,i)=>i === rows.length-1 ? 8 : null),
          includes:[{start:after.length,end:rows.length,...child}],
        }, message => assert.fail(message)) : rows;
        const source = {path:baseCtx.file, hashAlgorithm:"sha256", hashInput:"raw-file-bytes",
          diskHash:"parent", lineEnding:"lf", lineCount:100, fresh:true} as const;
        const next = store.rematch({html:"before"}, {html:"after",tokens,source}, true,
          {edits:[],paragraphs:{before:[{id:"tok-1",deleted:false,children:["joined"]}],after,tail:1}})!;
        assert.equal(next.file,file);
        assert.equal(next.stale,origin !== "same");
        assert.equal(next.line,origin === "same" ? 8 : undefined);
        assert.equal(next.diskHash,origin === "same" ? "after" : "before");
        assert.deepEqual(next.via,origin === "same" ? nextVia : {file:via.file,selector:via.selector});
      }));
  });

  it("moves a retained mark or its paragraph only within the confirmed review suffix", () => {
    fc.assert(fc.property(fc.integer({min:1,max:8}),fc.integer({min:2,max:25}),fc.boolean(),fc.boolean(),
      fc.boolean(),fc.boolean(),fc.boolean(), (count,rows,accept,split,selectChange,otherFile,compact) => {
        const store = new LiveSelectionStore();
        const saved = (pending:boolean, wrong:boolean) => {
          const changes: LiveChangeEntry[] = [], tokens: LiveToken[] = [];
          let paragraph = 0;
          const paragraphId = () => "tok-"+paragraph;
          const changeId = () => "change-"+changes.length;
          const bundle = () => ({
            selector:"layout[Standard]:nth-match("+paragraph+")",line:paragraph*3,
            ...(wrong ? {file:"/tmp/other-child.lyx",diskHash:"changed"} : {}),
          });
          function mark(word: string) {
            const ordinal = changes.length+1, id = "change-"+ordinal;
            changes.push({ordinal,anchorId:id,author:"Alice",ts:"5",type:"inserted",snippet:word});
            tokens.push({id,bundle:bundle()});
            return `<ins class="change-inserted change-author-0" id="${id}" data-ref="${id}">${word}</ins>`;
          }
          function div(body:()=>string) {
            paragraph++;
            const id = paragraphId();
            tokens.push({id,bundle:bundle()});
            return `<div class="standard" id="${id}" data-ref="${id}">${body()}</div>`;
          }
          const content = div(()=>mark("First")) +
            div(()=>pending ? Array.from({length:count},()=>mark("Pending")).join("") : "Accepted") +
            (split && !pending ? div(()=>"Second") : "") +
            Array.from({length:rows},(_,i)=>div(()=>mark("Word "+i))).join("");
          const html = compact
            ? '<article data-lq-dom="owners-1" class="lyx-live">' +
              content.replace(/ data-ref="(?:tok|change)-\d+"/g,"").replaceAll('class="standard"','class="standard lq-left"') +
              "</article>"
            : content;
          const id = selectChange ? changeId() : paragraphId();
          return {id, html,tokens,changes,diagnostics:[],source:{diskHash:"new"}} as unknown as LiveRender & {id:string};
        };
        const previous = saved(accept,false), next = saved(!accept,otherFile);
        const selected = "Word "+(rows-1);
        store.applySelect(previous.tokens,previous.id,selected,false,baseCtx);
        const update = pageUpdate(previous,next);
        assert.ok(update?.paragraphs?.changes);
        const result = store.rematch(previous,next,false,update)!;
        assert.equal(result.stale,otherFile);
        assert.equal(result.selectedText,selected);
        const expected = resolveSelection(next.tokens,next.id,selected,false,{...baseCtx,diskHash:"new"});
        if (!otherFile) assert.deepEqual(result,expected);
        else assert.equal(result.line,undefined);
      }));
  });

  it("keeps the record when applySelect gets an unknown id", () => {
    const store = new LiveSelectionStore();
    store.applySelect(tokens, "tok-1", "hi", false, baseCtx);
    const kept = store.applySelect(tokens, "tok-missing", "nope", false, baseCtx);
    assert.equal(kept?.selector, "layout[Standard]:nth-match(12)");
    assert.equal(kept?.selectedText, "hi");
  });

  it("clears the record", () => {
    const store = new LiveSelectionStore();
    store.applySelect(tokens, "tok-1", "hi", false, baseCtx);
    store.clear();
    assert.equal(store.get(), undefined);
  });

  it("marks stale when the buffer is dirty", () => {
    const store = new LiveSelectionStore();
    store.applySelect(tokens, "tok-1", "", false, baseCtx);
    store.markStale();
    assert.equal(store.get()?.stale, true);
  });

  it("resolves included-child tokens to child file + via (DL136)", () => {
    const foreign: LiveToken[] = [
      {
        id: "tok-9",
        bundle: {
          selector: "layout[Standard]:nth-match(1)",
          file: "/tmp/DummyDocument1.lyx",
          diskHash: "childhash",
          via: { file: "/tmp/doc.lyx", selector: "inset[CommandInset include]:nth-match(1)" },
        },
      },
    ];
    const record = resolveSelection(foreign, "tok-9", "dummy", false, {
      ...baseCtx,
      stale: true,
    });
    assert.equal(record?.file, "/tmp/DummyDocument1.lyx");
    assert.equal(record?.diskHash, "childhash");
    assert.equal(record?.stale, false);
    assert.deepEqual(record?.via, {
      file: "/tmp/doc.lyx",
      selector: "inset[CommandInset include]:nth-match(1)",
    });
  });

  it("markStale skips foreign child pointers (DL136 J3)", () => {
    const store = new LiveSelectionStore();
    store.set({
      file: "/tmp/DummyDocument1.lyx",
      diskHash: "childhash",
      stale: false,
      mode: "tracked",
      selector: "layout[Standard]:nth-match(1)",
      selectedText: "x",
      changeId: null,
      multi: false,
      capturedAt: "2026-08-24T12:00:00.000Z",
      via: { file: "/tmp/doc.lyx", selector: "inset[CommandInset include]:nth-match(1)" },
    });
    store.markStale("/tmp/doc.lyx");
    assert.equal(store.get()?.stale, false);
    store.markStale("/tmp/DummyDocument1.lyx");
    assert.equal(store.get()?.stale, true);
  });

  it("markStale folds case only on Windows (DL148)", () => {
    const store = new LiveSelectionStore();
    store.set({
      file: "C:/Docs/A.LYX",
      diskHash: "h",
      stale: false,
      mode: "tracked",
      selector: "layout[Standard]:nth-match(1)",
      selectedText: "",
      changeId: null,
      multi: false,
      capturedAt: "2026-08-24T12:00:00.000Z",
    });
    store.markStale("c:/docs/a.lyx");
    if (process.platform === "win32") {
      assert.equal(store.get()?.stale, true);
    } else {
      assert.equal(store.get()?.stale, false);
    }
  });

  it("rematch keeps child file when preview master changes hash (DL136)", () => {
    const previous = resolveSelection(
      [{
        id: "tok-9",
        bundle: {
          selector: "layout[Standard]:nth-match(1)",
          file: "/tmp/DummyDocument1.lyx",
          diskHash: "childhash",
          via: { file: "/tmp/doc.lyx", selector: "inset[CommandInset include]:nth-match(1)" },
        },
      }],
      "tok-9",
      "hi",
      false,
      baseCtx,
    )!;
    const nextTokens: LiveToken[] = [
      {
        id: "tok-99",
        bundle: {
          selector: "layout[Standard]:nth-match(1)",
          file: "/tmp/DummyDocument1.lyx",
          diskHash: "childhash",
          via: { file: "/tmp/doc.lyx", selector: "inset[CommandInset include]:nth-match(1)" },
        },
      },
    ];
    const next = rematchSelection(previous, nextTokens, "/tmp/doc.lyx", "master-new", true);
    assert.equal(next.file, "/tmp/DummyDocument1.lyx");
    assert.equal(next.diskHash, "childhash");
    assert.equal(next.stale, false);
    assert.equal(next.via?.selector, "inset[CommandInset include]:nth-match(1)");
  });

  it("rematch after save updates diskHash and keeps selector", () => {
    const previous: LiveSelectionRecord = resolveSelection(tokens, "tok-1", "hi", false, baseCtx)!;
    const nextTokens: LiveToken[] = [
      { id: "tok-9", bundle: { selector: "layout[Standard]:nth-match(12)" } },
    ];
    const next = rematchSelection(previous, nextTokens, "/tmp/doc.lyx", "def", false);
    assert.equal(next.diskHash, "def");
    assert.equal(next.stale, false);
    assert.equal(next.selector, "layout[Standard]:nth-match(12)");
  });
});

describe("JSON / path", () => {
  it("formats the record and round-trips the file", async () => {
    const dir = mkdtempSync(join(tmpdir(), "lyx-sel-"));
    try {
      const record = resolveSelection(tokens, "tok-2", "cell", false, baseCtx)!;
      const path = join(dir, LQSEL_FILENAME);
      await writeLiveSelectionFile(path, record);
      const raw = readFileSync(path, "utf8");
      assert.equal(raw, formatLiveSelectionJson(record));
      const read = await readLiveSelectionFile(path);
      assert.deepEqual(read, record);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("resolves lqsel.json next to the previewed lyx, not .lq or globalStorage", () => {
    assert.equal(
      resolveLiveSelectionPath("/tmp/doc.lyx"),
      join(dirname("/tmp/doc.lyx"), LQSEL_FILENAME),
    );
    assert.equal(
      resolveLiveSelectionPath("C:\\docs\\ch.lyx"),
      join(dirname("C:\\docs\\ch.lyx"), LQSEL_FILENAME),
    );
    const nested = resolveLiveSelectionPath("/ws/book/master.lyx");
    assert.equal(nested, join(dirname("/ws/book/master.lyx"), LQSEL_FILENAME));
    assert.doesNotMatch(nested, /(?:^|[/\\])\.lq(?:[/\\]|$)/);
  });

  it("uses the previewed path even when the record file is an include child", () => {
    const previewed = "/tmp/Help/EmbeddedObjects.lyx";
    assert.equal(
      resolveLiveSelectionPath(previewed),
      join(dirname(previewed), LQSEL_FILENAME),
    );
  });

  it("deletes the selection record and treats a missing file as success", async () => {
    const dir = mkdtempSync(join(tmpdir(), "lyx-sel-"));
    try {
      const record = resolveSelection(tokens, "tok-1", "hi", false, baseCtx)!;
      const path = join(dir, LQSEL_FILENAME);
      await writeLiveSelectionFile(path, record);
      await deleteLiveSelectionFile(path);
      assert.equal(existsSync(path), false);
      await deleteLiveSelectionFile(path);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("cancels a debounced write when deleting", async () => {
    const dir = mkdtempSync(join(tmpdir(), "lyx-sel-"));
    try {
      const record = resolveSelection(tokens, "tok-1", "hi", false, baseCtx)!;
      const path = join(dir, LQSEL_FILENAME);
      const persister = new LiveSelectionPersister(40);
      persister.persist(path, record);
      persister.persist(path, undefined);
      await delay(10);
      assert.equal(existsSync(path), false);
      await delay(50);
      assert.equal(existsSync(path), false);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("keeps at most one complete file through overlapping selection, move, dismiss and close events", async () => {
    const action = fc.record({
      folder: fc.boolean(), text: fc.option(fc.string(), { nil: undefined }),
      multi: fc.boolean(), write: fc.boolean(), awaitWrite: fc.boolean(),
    });
    await fc.assert(fc.asyncProperty(fc.array(action, { minLength: 1, maxLength: 12 }), async actions => {
      const dir = mkdtempSync(join(tmpdir(), "lq-sel-move-"));
      const paths = ["left", "right"].map(name => join(dir, name, LQSEL_FILENAME));
      const persister = new LiveSelectionPersister(60_000);
      let expected: LiveSelectionRecord | undefined;
      const check = async (path: string) => {
        await persister.flush();
        for (const file of paths) {
          if (file === path && expected) assert.deepEqual(await readLiveSelectionFile(file), expected);
          else assert.equal(existsSync(file), false);
        }
      };
      try {
        for (const [i, path] of paths.entries()) {
          const ctx = { ...baseCtx, file: join(dirname(path), "master.lyx") };
          expected = resolveSelection(tokens, "tok-1", String(i), false, ctx);
          persister.persist(path, expected);
          await check(path);
        }
        let last = paths[1];
        for (const step of actions) {
          last = paths[Number(step.folder)];
          const ctx = { ...baseCtx, file: join(dirname(last), "master.lyx") };
          expected = step.text === undefined ? undefined : resolveSelection(tokens, "tok-1", step.text, step.multi, ctx);
          persister.persist(last, expected);
          if (step.write) void persister.flush();
          if (step.awaitWrite) await check(last);
        }
        await check(last);
        // Start a write and dismiss before the filesystem can complete it.
        persister.persist(last, resolveSelection(tokens, "tok-1", "new", false, baseCtx));
        void persister.flush();
        persister.persist(last, undefined);
        expected = undefined;
        await check(last);
        persister.persist(last, resolveSelection(tokens, "tok-1", "closing", false, baseCtx));
        void persister.flush();
        await persister.dispose();
        await check(last);
      } finally {
        await persister.dispose();
        rmSync(dir, { recursive: true, force: true });
      }
    }), { numRuns: 18 });
  });

  it("compacts the selector for the status bar", () => {
    const record = resolveSelection(tokens, "tok-2", "", true, baseCtx)!;
    assert.equal(
      compactSelector(record),
      "inset[Tabular]:nth-match(1) inset[Text]:nth-match(2) layout[Plain Layout] +",
    );
  });

  it("ignores leftover coords in disk JSON (DL138 J3 override)", () => {
    const record = parseLiveSelectionJson(`{
      "file": "/tmp/doc.lyx",
      "diskHash": "abc",
      "stale": false,
      "mode": "tracked",
      "selector": "inset[Tabular]:nth-match(1)",
      "coords": { "row": 2, "column": 3 },
      "selectedText": "",
      "changeId": null,
      "multi": false,
      "capturedAt": "2026-08-24T12:00:00.000Z"
    }`)!;
    assert.equal("coords" in record, false);
    assert.equal(compactSelector(record), "inset[Tabular]:nth-match(1)");
    assert.equal(formatLiveSelectionJson(record).includes("coords"), false);
  });

  it("does not declare a language model tool in package.json", () => {
    const pkg = JSON.parse(readFileSync(join(__dirname, "..", "package.json"), "utf8")) as {
      contributes: { languageModelTools?: unknown };
    };
    assert.equal(pkg.contributes.languageModelTools, undefined);
  });

  it("names the selection record lqsel.json", () => {
    assert.equal(LQSEL_FILENAME, "lqsel.json");
  });
});

describe("Preview selection properties", () => {
  const line = fc.integer({min:1,max:0xffff_ffff});
  const alias = (s:string) => process.platform === "win32" ? s.toUpperCase().replaceAll("/", "\\") : s;

  it("keeps the correct occurrence of a repeated Include and drops obsolete saved lines", () => {
    fc.assert(fc.property(fc.integer({min:2,max:16}), line, line, line, fc.boolean(), fc.boolean(),
      (n, old, owner, parent, changed, reverse) => {
        const file = "/tmp/part.lyx";
        const selector = "layout[Standard]:nth-match(5)";
        const via = (i:number, line:number) => ({ file: baseCtx.file, selector: "inset[CommandInset include]:nth-match(" + i + ")", line });
        const all = Array.from({length: n}, (_, i) => ({
          id: (changed ? "change-" : "tok-") + i, bundle:{selector, file, diskHash:"before", line:old, via:via(i,old)},
        }));
        const selected = all[n-1]!;
        const record = resolveSelection(all, selected.id, "word", false, {...baseCtx, stale:true})!;
        assert.equal(record.stale,false);
        const fresh = { id:selected.id, bundle:{...selected.bundle, file: alias(file), diskHash:"after",
          line:owner, via:{ ...via(n-1,parent), file:alias(baseCtx.file) }} };
        const others = all.slice(0,-1);
        const updated = rematchSelection(record, reverse ? [fresh,...others] : [...others,fresh],baseCtx.file,"master",true);
        assert.equal(updated.stale,false);
        assert.equal(updated.diskHash,"after");
        assert.equal(updated.line,owner);
        assert.deepEqual(updated.via,fresh.bundle.via);
        assert.deepEqual(parseLiveSelectionJson(formatLiveSelectionJson(updated)),updated);
        const other = {...fresh,bundle:{...fresh.bundle, file: "/tmp/replacement.lyx"}};
        const missing = rematchSelection(updated,[...others,other],baseCtx.file,"next",false);
        assert.equal(missing.stale,true);
        assert.equal(missing.file,fresh.bundle.file);
        assert.ok(!Object.hasOwn(missing,"line"));
        assert.ok(!Object.hasOwn(missing.via!,"line"));
        assert.equal(record.line,old);
      }));
  });

  it("only publishes source prose and strips retired table coordinates from saved pointers", () => {
    const commands = fc.constantFrom("citation","href","ref","pageref","vref","vpageref","formatted","eqref","nameref");
    fc.assert(fc.property(commands, fc.string(),fc.boolean(),line,fc.boolean(),fc.constantFrom("clean","tracked","original"),
      (command,text,multi,n,stale,mode) => {
        const cell = "inset[Tabular]:nth-match(1) inset[Text]:nth-match(" + n + ") layout[Plain Layout]";
        for (const object of [false,true]) {
          const selector = object ? cell + " inset[CommandInset " + command + "]:nth-match(1)" : cell;
          const token = { id:"tok", bundle:{selector,line:n} };
          const store = new LiveSelectionStore();
          const record = store.applySelect([token], token.id,text,multi,{...baseCtx,mode,stale})!;
          assert.equal(record.selectedText,object ? "" : text);
          assert.equal(record.mode,mode);
          assert.equal(record.multi,multi);
          assert.equal(record.stale,stale);
          assert.deepEqual(parseLiveSelectionJson(JSON.stringify({...record,coords:{row:n,column:2}})),record);
          assert.equal(store.applySelect([token],"unknown","",false,baseCtx),record);
          assert.equal(store.markStale("/tmp/other.lyx"),record);
          assert.equal(store.markStale(alias(baseCtx.file))?.stale,true);
          store.clear();
          assert.equal(store.get(),undefined);
        }
      }));
  });

  it("accepts deliberate dismissals but ignores unrelated webview messages", () => {
    fc.assert(fc.property(fc.jsonValue(),fc.string({minLength:1}),fc.string(),fc.boolean(),(extra,id,selectedText,multi) => {
      assert.equal(parseSelectMessage({type:"focus",id,extra}),undefined);
      assert.equal(parseSelectMessage({type:"select",id:""}),undefined);
      assert.deepEqual(parseSelectMessage({type:"select",id:null,selectedText,multi,extra}),{id:null,selectedText:"",multi:false});
      assert.deepEqual(parseSelectMessage({type:"select",id,selectedText,multi,extra}),{id,selectedText,multi});
      assert.equal(parseLiveSelectionJson(JSON.stringify({extra})),undefined);
    }));
  });
});
