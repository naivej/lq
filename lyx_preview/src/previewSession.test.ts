import { pageUpdate } from "./previewUpdate";
import { buildNavigateRoots } from "./outlineNest";
import { changeById } from "./previewChanges";
import { escapeHostText, renderWebviewHtml } from "./webview";
import { resolveSelection, rematchSelection } from "./liveSelection";
import fc from "fast-check";
import assert from "node:assert/strict";
import { describe, it } from "node:test";
import {
  AdapterError,
  LIVE_CONTRACT,
  LIVE_MISMATCH_HINT,
  type LiveRender,
  type LiveToken,
  PreviewSession,
  emptyNavigate,
  formatChangeTime,
  parseLiveStdout,
} from "./previewSession";

function validRender(over: Record<string, unknown> = {}): string {
  return JSON.stringify({
    contract: LIVE_CONTRACT,
    projection: "live",
    html: "<article class=\"lyx-live\"></article>",
    source: {
      path: "C:/tmp/a.lyx",
      hashAlgorithm: "sha256",
      hashInput: "raw-file-bytes",
      diskHash: "a".repeat(64),
      lineEnding: "lf",
      lineCount: 2,
      fresh: true,
    },
    capabilities: {
      review: false,
      mapping: true,
      outline: true,
      editing: false,
      sourceReveal: false,
    },
    diagnostics: [],
    outline: [
      { level: 1, number: "1", text: "Intro", id: "sec-1" },
    ],
    navigate: emptyNavigate(),
    changes: [],
    tokens: [],
    ...over,
  });
}

describe("parseLiveStdout", () => {
  it("accepts a preview contract", () => {
    const render = parseLiveStdout(validRender());
    assert.equal(render.contract, LIVE_CONTRACT);
    assert.equal(render.projection, "live");
  });

  it("validates one-based saved token lines independently of navigation lines", () => {
    const via = { file: "/tmp/parent.lyx", selector: "inset[CommandInset include]", line: 12 };
    const bundle = {
      selector: "layout[Standard]",
      file: "/tmp/child.lyx",
      diskHash: "child-hash",
      line: 7,
      via,
    };
    const parse = (value: unknown) => parseLiveStdout(validRender({
      tokens: [{ id: "tok-1", bundle: value }],
      navigate: {
        ...emptyNavigate(),
        figures: [{ kind: "figure", number: "1", text: "Figure", id: "fig", line: 0 }],
      },
    }));
    const render = parse(bundle);
    assert.deepEqual(render.tokens.at(0)?.bundle, bundle);
    assert.equal(render.navigate.figures[0]?.line, 0);
    const legacy = parse({ ...bundle, line: undefined, via: { ...via, line: undefined } });
    assert.ok(!Object.hasOwn(legacy.tokens.at(0)!.bundle, "line"));
    assert.ok(!Object.hasOwn(legacy.tokens.at(0)!.bundle.via!, "line"));
    for (const line of [0, -1, 1.5, "12", null, 2 ** 32]) {
      assert.throws(() => parse({ ...bundle, line }), /token\.bundle\.line/);
      assert.throws(() => parse({ ...bundle, via: { ...via, line } }), /token\.bundle\.via\.line/);
    }
  });

  it("rejects malformed JSON", () => {
    assert.throws(
      () => parseLiveStdout("not-json"),
      (e: unknown) =>
        e instanceof AdapterError &&
        e.code === "MALFORMED_JSON" &&
        e.message.includes("invalid JSON") &&
        e.message.includes(LIVE_MISMATCH_HINT.trim()),
    );
  });

  it("classifies parse failures", () => {
    assert.throws(
      () => parseLiveStdout(JSON.stringify({ code: "PARSE_ERROR", message: "bad file" })),
      (e: unknown) => e instanceof AdapterError && e.code === "PARSE_ERROR",
    );
  });

  it("rejects deferred review/edit fields", () => {
    assert.throws(
      () => parseLiveStdout(validRender({ editTargets: [] })),
      (e: unknown) =>
        e instanceof AdapterError &&
        e.code === "CONTRACT" &&
        e.message.includes("editTargets") &&
        e.message.includes(LIVE_MISMATCH_HINT.trim()),
    );
    assert.throws(
      () => parseLiveStdout(validRender({ reviewRegions: [] })),
      (e: unknown) => e instanceof AdapterError && e.code === "CONTRACT",
    );
  });

  it("accepts tokens and rejects unknown shapes", () => {
    const render = parseLiveStdout(validRender({
      tokens: [{ id: "tok-1", bundle: { selector: "layout[Standard]:nth-match(1)" } }],
    }));
    assert.equal(render.tokens.length, 1);
    assert.equal(render.capabilities.mapping, true);
    const leftover = parseLiveStdout(validRender({
      tokens: [{
        id: "cell-1",
        bundle: { selector: "layout[Standard]:nth-match(1)", coords: { row: 1, column: 2 } },
      }],
    }));
    assert.equal("coords" in leftover.tokens.at(0)!.bundle, false);
    assert.throws(
      () => parseLiveStdout(validRender({ tokens: [{ id: "tok-1", bundle: { selector: "" } }] })),
      (e: unknown) => e instanceof AdapterError && e.code === "CONTRACT",
    );
    assert.throws(
      () => parseLiveStdout(validRender({
        tokens: [
          { id: "tok-1", bundle: { selector: "layout[Standard]:nth-match(1)" } },
          { id: "tok-1", bundle: { selector: "layout[Standard]:nth-match(2)" } },
        ],
      })),
      (e: unknown) => e instanceof AdapterError && e.code === "CONTRACT",
    );
  });

  it("requires outline when capabilities.outline is true", () => {
    const raw = JSON.parse(validRender()) as Record<string, unknown>;
    delete raw.outline;
    assert.throws(
      () => parseLiveStdout(JSON.stringify(raw)),
      (e: unknown) => e instanceof AdapterError && e.code === "CONTRACT",
    );
  });

  it("accepts outline entries", () => {
    const render = parseLiveStdout(validRender({
      outline: [
        { level: 1, number: "1", text: "A", id: "sec-1" },
        { level: 2, number: "1.1", text: "B", id: "sec-1-1" },
      ],
    }));
    assert.equal(render.outline.length, 2);
    assert.equal(render.capabilities.outline, true);
  });

  it("accepts and validates the changes index", () => {
    const render = parseLiveStdout(validRender({
      changes: [
        { ordinal: 1, type: "inserted", author: "Alice", ts: "1724000000", anchorId: "change-1", snippet: "added" },
        { ordinal: 2, type: "deleted", author: "Bob", ts: "0", anchorId: "change-2", snippet: "removed" },
      ],
    }));
    assert.equal(render.changes.length, 2);
    assert.equal(render.changes.at(0)!.author, "Alice");
    assert.throws(
      () => parseLiveStdout(validRender({ changes: [{ ...render.changes.at(0), paragraph_break: "false" }] })),
      (e: unknown) => e instanceof AdapterError && e.code === "CONTRACT",
    );
    assert.throws(
      () => parseLiveStdout(validRender({ changes: [{ ordinal: 1, type: "other" }] })),
      (e: unknown) => e instanceof AdapterError && e.code === "CONTRACT",
    );
  });
});

describe("formatChangeTime", () => {
  it("formats unix seconds as local YYYY-MM-DD HH:MM", () => {
    // 2024-08-18T12:33:20Z → local time; assert only the shape (timezone-dependent).
    assert.match(formatChangeTime("1723984400"), /^\d{4}-\d{2}-\d{2} \d{2}:\d{2}$/);
  });

  it("returns empty for zero, missing, and invalid timestamps", () => {
    assert.equal(formatChangeTime("0"), "");
    assert.equal(formatChangeTime(""), "");
    assert.equal(formatChangeTime("nope"), "");
    assert.equal(formatChangeTime("1723984400abc"), "");
    assert.equal(formatChangeTime("1.5"), "");
    assert.equal(formatChangeTime("8640000000001"), "");
  });
});

describe("PreviewSession generations", () => {
  it("discards obsolete overlapping results", () => {
    const session = new PreviewSession();
    const first = session.nextGeneration();
    const second = session.nextGeneration();
    const older = parseLiveStdout(validRender({ html: "<article>old</article>" }));
    const newer = parseLiveStdout(validRender({ html: "<article>new</article>" }));
    assert.equal(session.applySuccess(first, older), false);
    assert.equal(session.applySuccess(second, newer), true);
    assert.equal(session.lastValid?.html, "<article>new</article>");
  });

  it("keeps last valid render on failure and marks stale without changing generation", () => {
    const session = new PreviewSession();
    const gen = session.nextGeneration();
    const render = parseLiveStdout(validRender());
    assert.equal(session.applySuccess(gen, render), true);
    session.markStale();
    assert.equal(session.stale, true);
    assert.equal(session.lastValid?.html, render.html);
    const failed = session.nextGeneration();
    assert.equal(session.applyFailure(failed), true);
    assert.equal(session.lastValid?.html, render.html);
  });

  it("ignores a late failure from an older generation", () => {
    const session = new PreviewSession();
    const oldGen = session.nextGeneration();
    session.nextGeneration();
    assert.equal(session.applyFailure(oldGen), false);
  });
});

describe("Preview protocol properties", () => {
  const line = fc.integer({min: 1, max: 0xffff_ffff});
  const text = fc.string({minLength: 1, maxLength: 20});
  function rejects(value: Record<string, unknown>): void {
    assert.throws(() => parseLiveStdout(validRender(value)),
      (err) => err instanceof AdapterError && err.code === "CONTRACT" && err.message.endsWith(LIVE_MISMATCH_HINT));
  }

  it("distinguishes navigation lines, saved owner lines, and legacy missing coordinates", () => {
    fc.assert(fc.property(text, text, line, line, fc.boolean(), (id, selector, parent, child, include) => {
      const via = { file: "/master.lyx", selector, line: parent };
      const bundle = { selector, line: child, ...(include ? { file: "/child.lyx", via, diskHash: "hash" } : {}) };
      const row = {kind: "figure", id, number: "1", text: "word", line: parent - 1};
      const navigate = { ...emptyNavigate(), figures: [{ ...row, children: [{ ...row, id: id+"a", line: 0 }] }] };
      const token = { id, bundle: { ...bundle, coords: [0,1] } };
      const render = parseLiveStdout(validRender({ navigate, tokens: [token] }));
      assert.deepEqual(render.tokens, [{ id, bundle }]);
      assert.deepEqual(render.navigate, navigate);
      rejects({ tokens: [token, {id, bundle:{selector:"duplicate"}}] });
      rejects({ tokens: [{id, bundle:{...bundle, line:0}}] });
      rejects({ tokens: [{id, bundle:{...bundle, via: {...via, line: child + 0.5}}}] });
    }));
  });

  it("rejects incompatible capabilities and deferred keys before publishing", () => {
    fc.assert(fc.property(fc.constantFrom("mapping","review","editing","outline","sourceReveal"),
      fc.constantFrom("mode","reviewRegions","editTargets"),fc.jsonValue(), (capability, field, extra) => {
        const base = JSON.parse(validRender());
        rejects({capabilities:{...base.capabilities, [capability]: !base.capabilities[capability]}});
        rejects({[field]: extra});
      }));
  });

  it("rejects malformed saved source identities and invalid diagnostics before painting", () => {
    fc.assert(fc.property(fc.constantFrom("path","diskHash","hashAlgorithm","hashInput","lineEnding","lineCount","fresh"),
      fc.constantFrom(null, 0, false, "", [], {}), (key, invalid) => {
        const original = JSON.parse(validRender()).source;
        rejects({source: {...original, [key]: invalid}});
        rejects({diagnostics:[{code:"RECOVERY",message:invalid || null}]});
        rejects({diagnostics:[null]});
      }));
  });

  it("validates nested navigation, integer ordinals, and source lines before a tree refresh", () => {
    fc.assert(fc.property(fc.integer({min: 0,max: 8}),fc.constantFrom("figures","labels","tables","equations","listings","algorithms"),
      fc.constantFrom(-1,0.5,2 ** 32,null,"1"), (depth, key, invalid) => {
        const row = { kind: "table", id: "a", number: "2", text: "Caption" };
        let nested: unknown = { ...row, line: invalid };
        for (let i = 0; i < depth; i++) nested = { ...row, id: "p" + i, children:[nested] };
        rejects({navigate: {...emptyNavigate(), [key]: [nested]}});
        rejects({navigate: {...emptyNavigate(), [key]: [{...row,children:[null]}]}});
        rejects({outline: [{ ...row, level:1, line:invalid }]});
        rejects({changes: [{ordinal:0, type:"inserted", author:"A",ts:"1",snippet:"word", anchorId:"c"}]});
      }));
  });

  it("only applies the most recent generation and preserves the last valid render on failure", () => {
    const event = fc.record({
      kind: fc.constantFrom("request","dirty","success","failure"),
      age: fc.integer({min:0,max:5}),
    });
    fc.assert(fc.property(fc.array(event,{minLength: 1, maxLength:80}), events => {
      const session = new PreviewSession();
      let generation = session.nextGeneration(), dirty = false;
      let last: ReturnType<typeof parseLiveStdout> | undefined;
      for (const [index, {kind, age}] of events.entries()) {
        const active = age === 0;
        if (kind === "request") assert.equal(session.nextGeneration(), ++generation);
        if (kind === "dirty") { session.markStale(); dirty = true; }
        if (kind === "success") {
          const render = parseLiveStdout(validRender({html: String(index)}));
          assert.equal(session.applySuccess(generation-age, render), active);
          if (active) { last = render; dirty = false; }
        }
        if (kind === "failure") assert.equal(session.applyFailure(generation-age), active);
        assert.equal(session.generation,generation);
        assert.equal(session.lastValid,last);
        assert.equal(session.stale,dirty);
      }
    }));
  });
});

describe("Preview column transport", () => {
  const contract = "lyx-preview/columns-1";
  const ctx = {
    file: "/master.lyx", mode: "tracked" as const, diskHash: "master", capturedAt: "now", stale: true,
  };
  const line = fc.option(fc.integer({min: 1, max: 0xffff_ffff}), {nil: undefined});
  const child = fc.record({
    file: fc.constantFrom("/one.lyx", "/文 2.lyx"), diskHash: fc.constant("b".repeat(64)),
    via: fc.record({file: fc.constant(ctx.file), selector: fc.constantFrom("include:1", "include:2"), line}),
  });
  it("resolves and rematches saved selections just like Live rows, including reused child selectors", () => {
    const group = fc.record({
      source: fc.option(child, {nil: undefined}),
      rows: fc.array(fc.record({
        selector: fc.constantFrom("a", "b", "inset[CommandInset ref]", "文"), line, change: fc.boolean(),
      }), {minLength: 1, maxLength: 8}),
    });
    fc.assert(fc.property(fc.array(group, {maxLength: 9}), groups => {
      const ids: string[] = [], selectors: string[] = [], lines: (number | undefined)[] = [];
      const includes: unknown[] = [];
      const tokens: LiveToken[] = [];
      for (const {source, rows} of groups) {
        const start = ids.length;
        for (const {selector, change, line} of rows) {
          const id = (change ? "change-" : "tok-") + ids.length;
          ids.push(id);
          selectors.push(selector);
          lines.push(line);
          tokens.push({id, bundle: {selector, line, ...source}});
        }
        if (source) includes.push({...source, start, end: ids.length});
      }
      const compact = parseLiveStdout(validRender({ contract, tokens: {
        ids, selectors, includes, lines: lines.some(Boolean) ? lines : undefined,
      }}));
      const classic = parseLiveStdout(validRender({tokens}));
      assert.equal(compact.contract, classic.contract);
      assert.equal(compact.tokens.length, ids.length);
      assert.equal(resolveSelection(compact.tokens, "missing", "", false, ctx), undefined);
      assert.equal(compact.tokens.at(ids.length), undefined);
      for (const [index, id] of ids.entries()) {
        assert.deepEqual(compact.tokens.at(index), classic.tokens.at(index));
        const picked = resolveSelection(classic.tokens, id, "some text", true, ctx)!;
        assert.deepEqual(resolveSelection(compact.tokens, id, "some text", true, ctx), picked);
        assert.deepEqual(rematchSelection(picked, compact.tokens, ctx.file, "new", true),
          rematchSelection(picked, classic.tokens, ctx.file, "new", true));
      }
    }));
  });

  it("never turns a paragraph into its first change or follows a reused change number elsewhere", () => {
    fc.assert(fc.property(fc.integer({min:1,max:5000}), fc.integer({min:1,max:5000}), fc.boolean(),
      (rank, line, columns) => {
        const selector = "layout[Standard]:nth-match(" + rank + ")";
        const moved = "layout[Standard]:nth-match(" + (rank + 1) + ")";
        const rows = (first: string) => columns
          ? parseLiveStdout(validRender({contract, tokens:{
            ids:[-1,1], selectors:[first,selector], includes:[], lines:[line,line+1],
          }})).tokens
          : [{id:"change-1", bundle:{selector:first,line}}, {id:"tok-1", bundle:{selector,line:line+1}}];
        const first = rows(selector);
        const change = resolveSelection(first, "change-1", "old text", false, ctx)!;
        const stale = rematchSelection(change, rows(moved), ctx.file, "updated", false);
        assert.equal(stale.stale, true);
        assert.equal(stale.selector, selector);
        assert.equal(stale.diskHash, ctx.diskHash);
        assert.ok(!Object.hasOwn(stale, "line"));
        const paragraph = resolveSelection(first, "tok-1", "outside", false, ctx)!;
        const next = rematchSelection(paragraph, first, ctx.file, "updated", false);
        assert.equal(next.changeId, null);
        assert.equal(next.line, line + 1);
        assert.equal(next.diskHash, "updated");
      }));
  });

  it("preserves named and numbered owners and rematches repeated and ranked selector columns", () => {
    const mixed = fc.array(fc.record({
      kind: fc.constantFrom("tok","change","named"),
      spelling: fc.constantFrom("number","string"),
      prefix: fc.constantFrom("layout[標題]", "inset[Text] layout[Plain Layout]","layout"),
      rank: fc.integer({min:1,max:15}),
      repeat: fc.boolean(),
      source: fc.option(child, {nil:undefined}),
    }), {minLength:1,maxLength:42});
    fc.assert(fc.property(mixed, rows => {
      const ids: (string|number)[] = [], selectors: (string|number)[] = [], tokens: LiveToken[] = [], includes: unknown[] = [];
      let last = "", stem = "", t = 0, c = 0;
      for (const [i,{kind, spelling, prefix, rank, repeat, source}] of rows.entries()) {
        const n = kind === "tok" ? ++t : kind === "change" ? ++c : 0;
        const id = n ? kind + "-" + n : "sec-" + i;
        ids.push(!n || spelling === "string" ? id : kind === "tok" ? n : -n);
        const selector = repeat && last ? last : `${prefix}:nth-match(${rank})`;
        if (selector === last) selectors.push(0);
        else if (prefix === stem) selectors.push(rank);
        else { selectors.push(selector); last = selector; stem = prefix; }
        tokens.push({id, bundle:{selector, ...source}});
        if (source) includes.push({...source, start:i, end:i+1});
      }
      const compact = parseLiveStdout(validRender({contract, tokens:{ids, selectors, includes}})).tokens;
      const classic = parseLiveStdout(validRender({tokens})).tokens;
      assert.equal(compact.length, tokens.length);
      for (const [i,token] of tokens.entries()) {
        assert.deepEqual(compact.at(i), classic.at(i));
        const picked = resolveSelection(classic, token.id, "é", false, ctx)!;
        assert.deepEqual(resolveSelection(compact, token.id, "é", false, ctx), picked);
        assert.deepEqual(rematchSelection(picked, compact, ctx.file, "new", false),
          rematchSelection(picked, classic, ctx.file, "new", false));
      }
      for (const invalid of ["tok-01","change-0","tok-1e0","tok-1\n","tok-100000000000"]) {
        assert.equal(resolveSelection(compact, invalid,"",false,ctx),undefined);
      }
    }), {numRuns:300});
  });

  it("reconstructs change marks, focus, author controls and Explorer rows from the same saved edits", () => {
    const mark = fc.record({
      name: fc.constantFrom("Bob", "Bob", "Α & 文", "<me>", "🙂", "__proto__"),
      deleted: fc.boolean(), break: fc.boolean(), snippet: fc.string({maxLength: 18}),
      ts: fc.constantFrom("0", "017", "-255", "1724000000", "9223372036854775807"),
    });
    fc.assert(fc.property(fc.array(mark, {maxLength: 35}), input => {
      const changes = input.map((entry, i) => ({
        ordinal: i+1, anchorId: "change-" + (i+1), author: entry.name, ts: entry.ts,
        type: entry.deleted ? "deleted" : "inserted", snippet: entry.snippet,
        ...(entry.break ? {paragraph_break:true} : {}),
      }));
      const columns = {
        authors: input.map(e => e.name),
        by: input.map((e, i) => (e.deleted ? -1 : 1) * (i+1)),
        ts: input.map(e => e.ts),
        snippets: input.map(e => e.snippet),
        breaks: input.flatMap((e, i) => e.break ? [i+1] : []),
      };
      const parse = (payload: unknown) => parseLiveStdout(validRender({
        contract, tokens:{ids:[], selectors:[], includes:[]}, changes:payload,
      }));
      const compact = parse(columns);
      const classic = parseLiveStdout(validRender({changes}));
      assert.equal(compact.changes.length, input.length);
      for (const [i,change] of changes.entries()) {
        assert.deepEqual(compact.changes.at(i),change);
        assert.deepEqual(changeById(compact.changes,change.anchorId),change);
      }
      for (const bad of ["change-0", "1", "change-01", "change-1.0", "change-1\n", "change-100000000"]) {
        assert.equal(changeById(compact.changes,bad), undefined);
      }
      const view = (render: LiveRender) => renderWebviewHtml({title:"Preview", stale:false, pending:false, render});
      assert.equal(view(compact),view(classic));
      assert.deepEqual(buildNavigateRoots([],undefined,compact.changes),buildNavigateRoots([],undefined,classic.changes));
      assert.deepEqual(pageUpdate(compact,parse(columns))?.edits,[]);
      if (changes.length) {
        assert.equal(pageUpdate(compact,parse({...columns, authors: input.map(e => e.name + "2")})),undefined);
        for (const overrides of [
          {authors: []}, {authors: [false]}, {by: []}, {snippets: []}, {ts: []},
          ...[0, null, "1", 0.5, -1-input.length].map(n => ({by:[n,...columns.by.slice(1)]})),
          {breaks:[0]}, {breaks:[1,1]}, {breaks:[2,1]}, {breaks:[1.5]}, {breaks:[input.length+1]},
          {ts: input.map(() => 1)}, {snippets: input.map(() => null)},
        ]) assert.throws(() => parse({...columns,...overrides}), {code:"CONTRACT"});
      }
    }));
  });

  it("refuses invalid ordinal encodings and collisions between numeric and named owners", () => {
    fc.assert(fc.property(fc.integer({min:3, max:0xffff_ffff}), fc.boolean(), (large, flip) => {
      const bad = (ids: unknown[], selectors: unknown[] = ["layout",0]) => assert.throws(
        () => parseLiveStdout(validRender({contract,tokens:{ids,selectors,includes:[]}})), {code:"CONTRACT"});
      for (const id of [0,1.5,null,large,-large]) bad(["sec-1",id]);
      for (const ids of [[1,"tok-1"],[-1,"change-1"],[2,2]]) bad(flip ? ids.reverse() : ids);
      for (const pair of [[0,"x"], [1,2], ["no rank",1], ["a:nth-match(2)",0x1_0000_0000],
        ["a:nth-match(2)",-1], ["a:nth-match(2)",0.4], ["a:nth-match(0)",2], ["",0]]) {
        bad([1,-1], pair);
      }
    }));
  });

  it("rejects unpaired columns, malformed lines, ambiguous owners and overlapping Includes", () => {
    fc.assert(fc.property(child, fc.integer({min:2,max:24}), (source, n) => {
      const ids = Array.from({length:n}, (_, i) => "t-" + i);
      const selectors = ids.map(() => "layout");
      const lines = ids.map(() => 4);
      const first = {...source, start:0, end:n - 1};
      const bad = (over: Record<string, unknown>) => assert.throws(() =>
        parseLiveStdout(validRender({contract, tokens: {ids, selectors, lines, includes:[first], ...over}})),
        {code:"CONTRACT"});
      bad({ids:ids.slice(1)});
      bad({ids:[ids[1], ...ids.slice(1)]});
      bad({lines:lines.slice(1)});
      bad({lines:[...lines.slice(1), 0]});
      bad({selectors:[...selectors.slice(1), ""]});
      bad({includes:[first, {...source, start:n - 2, end:n}]});
      for (const invalid of [
        {start:1, end:1}, {start:-1}, {start:0.5}, {end:n + 1}, {end:String(n)},
        {file:null}, {diskHash:""}, {via:undefined}, {via:{...source.via, line:0}},
      ]) bad({includes:[{...first, ...invalid}]});
      assert.throws(() => parseLiveStdout(validRender({tokens:{ids,selectors,includes:[]}})), {code:"CONTRACT"});
    }));
  });
});

describe("text-only page revisions", () => {
  const paragraph = (id: number, text: string, tag = "div") =>
    `<${tag} class="standard" id="tok-${id}" data-ref="tok-${id}" style="text-align: left">${escapeHostText(text)}</${tag}>`;
  const page = (body: string) => parseLiveStdout(validRender({html: `<article class="lyx-live">${body}</article>`}));
  const prose = fc.array(fc.constantFrom(" ", "\n", "α", "🐈", "é", "<", ">", '"', "'", "&", "&amp;", "$&", "</div>")).map(xs => xs.join(""));

  it("maps every changed text leaf to its original ID across insertions, removals and escapes", () => {
    fc.assert(fc.property(fc.array(fc.tuple(prose, prose, fc.constantFrom("p","h1","h6","div","li","dt","dd","blockquote","ins","del")), {minLength:1,maxLength:32}), rows => {
      const before = page(rows.map(([text,,tag], i) => paragraph(i,text,tag)).join(""));
      const after = page(rows.map(([,text,tag], i) => paragraph(i,text,tag)).join(""));
      const expected = rows.flatMap(([a,b], i) => a === b ? [] : [{id:"tok-"+i,before:a,after:b}]);
      assert.deepEqual(pageUpdate(before,after)?.edits, expected);
    }), {numRuns: 500});
  });

  it("keeps every edit in long equal runs and rejects a changed tag at either edge", () => {
    fc.assert(fc.property(
      fc.array(fc.tuple(prose, prose, fc.integer({min: 1, max: 1500})), {minLength: 1, maxLength: 6}),
      fc.integer({min: 1, max: 1600}), fc.boolean(),
      (edits, tail, first) => {
        const html = (after: boolean, broken = false) => {
          let n = 0, body = "";
          const block = (size: number, tag: string) =>
            Array.from({length:size}, (_, i) => paragraph(2000*(n+1)+i, "🦆é <unchanged> & 字", tag)).join("");
          for (const [a, b, size] of edits) {
            body += block(size, broken && first && !n ? "p" : "div");
            body += paragraph(++n, after ? b : a);
          }
          return page(body + block(tail, broken && !first ? "p" : "div"));
        };
        const before = html(false);
        const expected = edits.flatMap(([a,b], i) => a === b ? [] : [{id:"tok-"+(i+1),before:a,after:b}]);
        assert.deepEqual(pageUpdate(before,html(true))?.edits, expected);
        assert.equal(pageUpdate(before,html(true,true)), undefined);
      }), {numRuns: 40});
  });

  it("keeps unknown tags, attributes, IDs, malformed runs and large splices off the update channel", () => {
    fc.assert(fc.property(prose, fc.integer({min:1,max:200}), (text,id) => {
      const div = (value:string) => paragraph(id,"BODY").replace("BODY",() => value);
      const before = page(div("old"));
      const after = escapeHostText(text);
      for (const value of [
        `<a href="file:x">${after}</a>`, `<img src="unmapped">${after}`, `<em onclick="x">${after}</em>`,
        `<script>${after}</script>`, `<em>${after}</s>`, `<s>&#x41;${after}</s>`, `<em>${after}\r</em>`,
        "<em>".repeat(33)+after+"</em>".repeat(33), "<s>x</s>".repeat(600),
      ]) assert.equal(pageUpdate(before, page(div(value))),undefined);
      const valid = div(`<strong>${after}</strong>`);
      for (const changed of [
        valid.replace("id=", 'onclick="bad" id='), valid.replace("left","left;background:red"),
        valid.replace('data-ref="tok-', 'data-ref="tok-0'), valid+valid,
      ]) assert.equal(pageUpdate(before, page(changed)),undefined);
      assert.ok(pageUpdate(before, page(valid))?.paragraphs);
    }));
  });

  it("requires a full paint for unsupported markup, controls, unmapped images, diagnostics or an oversized update", () => {
    fc.assert(fc.property(prose, prose, fc.integer({min:1,max:30}), (a,b,i) => {
      const prefix = paragraph(0, a);
      const old = page(prefix + paragraph(i, "old"));
      for (const candidate of [
        page(prefix),
        page(paragraph(0,b)+paragraph(i,"new","h2")),
        page(prefix+paragraph(i+1,b)),
        page(prefix+paragraph(i,b).replace("left","center;color: red")),
        page(prefix+paragraph(i,"old").replace("old<","<code>text</code><")),
        page(prefix+paragraph(i,b)+"<div>unmapped</div>"),
        page(prefix+paragraph(i,"x".repeat(65537))),
        {...old, diagnostics:[{code:"TEXTCLASS_FALLBACK",message:"changed"}]},
      ]) assert.equal(pageUpdate(old, candidate), undefined);
      const img = '<img data-filepath="changed.png">';
      assert.equal(pageUpdate(page(prefix+img),page(paragraph(0,b)+img)), undefined);
      const change = {anchorId:"change-1",ordinal:1,author:"Alice",ts:"1",snippet:a,type:"inserted" as const};
      const tracked = {...old, changes:[change]};
      assert.equal(pageUpdate(tracked, {...old, changes:[{...change, author:"Bob"}]}), undefined);
      assert.equal(pageUpdate(tracked, {...old, changes:[{...change, anchorId:"other"}]}), undefined);
      assert.deepEqual(pageUpdate(tracked, {...old, changes:[{...change, snippet:b}]})?.edits, []);
    }));
  });
});
