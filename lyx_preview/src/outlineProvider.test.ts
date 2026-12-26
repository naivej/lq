import fc from "fast-check";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import type { LiveChangeEntry } from "./previewSession";
import { describe, it } from "node:test";
import {
  attachApproxLines,
  attachNavigateLines,
  buildNavigateRoots,
  dedupeNavigateLabels,
  nestOutlineEntries,
  scanLyxHeadingLines,
} from "./outlineNest";
import {
  forgetOutline,
  getCachedChanges,
  getCachedOutline,
  rememberOutline,
} from "./outlineProvider";


describe("nestOutlineEntries", () => {
  it("nests by level", () => {
    const roots = nestOutlineEntries([
      { level: 1, number: "1", text: "One", id: "sec-1" },
      { level: 2, number: "1.1", text: "Nested", id: "sec-1-1" },
      { level: 1, number: "2", text: "Two", id: "sec-2" },
    ]);
    assert.equal(roots.length, 2);
    assert.equal(roots[0]!.name, "1 One");
    assert.equal(roots[0]!.children.length, 1);
    assert.equal(roots[0]!.children[0]!.name, "1.1 Nested");
    assert.equal(roots[1]!.name, "2 Two");
  });
});

describe("scanLyxHeadingLines", () => {
  it("finds Section layouts and line numbers", () => {
    const lines = [
      "\\begin_body",
      "\\begin_layout Section",
      "First heading",
      "\\end_layout",
      "\\begin_layout Standard",
      "body",
      "\\end_layout",
      "\\begin_layout Subsection",
      "Child",
      "\\end_layout",
    ];
    const entries = scanLyxHeadingLines(lines);
    assert.equal(entries.length, 2);
    assert.equal(entries[0]!.text, "First heading");
    assert.equal(entries[0]!.level, 1);
    assert.equal(entries[0]!.line, 1);
    assert.equal(entries[1]!.text, "Child");
    assert.equal(entries[1]!.level, 2);
    assert.equal(entries[1]!.line, 7);
  });

  it("skips Argument short-title inset text", () => {
    const lines = [
      "\\begin_layout Section",
      "\\begin_inset Argument 1",
      "status collapsed",
      "\\begin_layout Plain Layout",
      "Short",
      "\\end_layout",
      "\\end_inset",
      "Long title here",
      "\\end_layout",
    ];
    const entries = scanLyxHeadingLines(lines);
    assert.equal(entries.length, 1);
    assert.equal(entries[0]!.text, "Long title here");
  });
});

describe("attachApproxLines", () => {
  it("searches forward for entry text", () => {
    const lines = ["aa", "Body footnotes and notes", "bb", "Marginal and box"];
    const out = attachApproxLines(
      [
        { level: 1, number: "1", text: "Body footnotes and notes", id: "sec-1" },
        { level: 1, number: "2", text: "Marginal and box", id: "sec-2" },
      ],
      lines,
    );
    assert.equal(out[0]!.line, 1);
    assert.equal(out[1]!.line, 3);
  });
});

describe("dedupeNavigateLabels", () => {
  it("drops labels already covered by floats/equations, keeps outline-title leftovers", () => {
    const nav = dedupeNavigateLabels(
      {
        figures: [{ kind: "figure", number: "1", text: "A figure", id: "float-figure-1" }],
        tables: [],
        equations: [{ kind: "equation", number: "1", text: "x", id: "eq_a", name: "eq:a" }],
        labels: [
          // Same title as Outline must NOT drop a real leftover body label.
          { kind: "label", number: "", text: "", id: "note_hook", name: "note:custom-hook" },
          { kind: "label", number: "1", text: "A figure", id: "fig_a", name: "fig:a" },
          { kind: "label", number: "1", text: "", id: "eq_a", name: "eq:a" },
          { kind: "label", number: "", text: "", id: "orphan", name: "orphan" },
        ],
        listings: [],
        algorithms: [],
      },
    );
    assert.deepEqual(nav.labels.map((l) => l.name).sort(), ["note:custom-hook", "orphan"]);
  });
});

describe("attachNavigateLines", () => {
  it("locates floats by caption and labels by name", () => {
    const lines = [
      "\\begin_inset Float figure",
      "Inline figure caption.",
      "\\begin_inset Float table",
      "Block table caption",
      "\\begin_inset CommandInset label",
      'name "orphan-label"',
      "\\begin_inset Formula",
      "\\label{eq:demo}",
    ];
    const nav = attachNavigateLines(
      {
        figures: [{ kind: "figure", number: "1", text: "Inline figure caption.", id: "float-figure-1" }],
        tables: [{ kind: "table", number: "1", text: "Block table caption", id: "float-table-1" }],
        equations: [{ kind: "equation", number: "1", text: "x", id: "eq_demo", name: "eq:demo" }],
        labels: [{ kind: "label", number: "", text: "", id: "orphan-label", name: "orphan-label" }],
        listings: [],
        algorithms: [],
      },
      lines,
    );
    assert.equal(nav.figures[0]!.line, 1);
    assert.equal(nav.tables[0]!.line, 3);
    assert.equal(nav.equations[0]!.line, 7);
    assert.equal(nav.labels[0]!.line, 4);
  });
});

describe("buildNavigateRoots Changes", () => {
  it("groups the review fixture's Changes by author and keeps each document anchor", () => {
    const fixture = resolve(__dirname, "../../tests/fixtures/Synthetic/review_changes_parity.changes.json");
    const roots = buildNavigateRoots(
      [{ level: 1, number: "1", text: "Intro", id: "sec-1" }],
      { figures: [], tables: [], equations: [], labels: [], listings: [], algorithms: [] },
      JSON.parse(readFileSync(fixture, "utf8")) as LiveChangeEntry[],
    );
    assert.equal(roots[0]!.type, "group");
    assert.equal(roots[0]!.label, "Table of Contents");
    assert.equal(roots[1]!.type, "group");
    assert.equal(roots[1]!.label, "Changes");
    const rows = roots[1]!.type === "group" ? roots[1]!.children : [];
    assert.equal(rows.length, 2);
    assert.deepEqual(rows.map(row => {
      assert.equal(row.type, "group");
      return [row.label, row.children.map(child => {
        assert.equal(child.type, "change");
        return child.entry.anchorId;
      })];
    }), [
      ["Alice (5)", ["change-1", "change-2", "change-4", "change-5", "change-7"]],
      ["Bob (2)", ["change-3", "change-6"]],
    ]);
  });

  it("omits the group when there are no changes", () => {
    const roots = buildNavigateRoots(
      [{ level: 1, number: "1", text: "Intro", id: "sec-1" }],
      { figures: [], tables: [], equations: [], labels: [], listings: [], algorithms: [] },
      [],
    );
    assert(roots.every((r) => r.type !== "group" || r.key !== "changes"));
  });

  it("keeps subfloats as children of the parent figure (DL152)", () => {
    const roots = buildNavigateRoots([], {
      figures: [
        {
          kind: "figure",
          number: "1",
          text: "Outer",
          id: "float-figure-1",
          children: [
            { kind: "figure", number: "a", text: "Left", id: "float-figure-1-a" },
            { kind: "figure", number: "b", text: "Right", id: "float-figure-1-b" },
          ],
        },
        { kind: "figure", number: "2", text: "After", id: "float-figure-2" },
      ],
      tables: [],
      equations: [],
      labels: [],
      listings: [],
      algorithms: [],
    });
    const figGroup = roots.find((r) => r.type === "group" && r.key === "figures");
    assert.equal(figGroup?.type, "group");
    const items = figGroup?.type === "group" ? figGroup.children : [];
    assert.equal(items.length, 2);
    assert.equal(items[0]?.type, "item");
    const kids = items[0]?.type === "item" ? items[0].entry.children ?? [] : [];
    assert.deepEqual(kids.map((c) => `${c.number} ${c.text}`), ["a Left", "b Right"]);
    assert.equal(items[1]?.type === "item" ? items[1].entry.children?.length ?? 0 : -1, 0);
  });
});

describe("outline cache bounds", () => {
  it("keeps only the most recent paths", () => {
    for (let i = 0; i < 40; i++) {
      rememberOutline(`C:/tmp/doc-${i}.lyx`, [
        { level: 1, number: String(i), text: `Doc ${i}`, id: `sec-${i}` },
      ]);
    }
    assert.equal(getCachedOutline("C:/tmp/doc-0.lyx"), undefined);
    assert.equal(getCachedOutline("C:/tmp/doc-7.lyx"), undefined);
    assert.ok(getCachedOutline("C:/tmp/doc-8.lyx"));
    assert.ok(getCachedOutline("C:/tmp/doc-39.lyx"));
  });

  it("touching a path protects it from eviction", () => {
    for (let i = 0; i < 32; i++) {
      rememberOutline(`C:/tmp/touch-${i}.lyx`, [
        { level: 1, number: String(i), text: `Doc ${i}`, id: `sec-${i}` },
      ]);
    }
    getCachedOutline("C:/tmp/touch-0.lyx"); // LRU touch
    rememberOutline("C:/tmp/touch-new.lyx", [
      { level: 1, number: "x", text: "New", id: "sec-new" },
    ]);
    assert.ok(getCachedOutline("C:/tmp/touch-0.lyx"));
    assert.equal(getCachedOutline("C:/tmp/touch-1.lyx"), undefined);
  });

  it("forgetOutline removes a path and its case variants", () => {
    rememberOutline("C:/Docs/A.LYX", [
      { level: 1, number: "1", text: "A", id: "sec-a" },
    ]);
    forgetOutline("C:/Docs/A.LYX");
    assert.equal(getCachedOutline("C:/Docs/A.LYX"), undefined);
    // Case folding is Windows-only (sameFsPath); Linux paths are distinct.
    if (process.platform === "win32") {
      rememberOutline("C:/Docs/A.LYX", [
        { level: 1, number: "1", text: "A", id: "sec-a" },
      ]);
      forgetOutline("c:/docs/a.lyx");
      assert.equal(getCachedOutline("C:/Docs/A.LYX"), undefined);
    }
  });

  it("carries changes alongside outline/navigate", () => {
    rememberOutline("C:/tmp/changes.lyx", [
      { level: 1, number: "1", text: "A", id: "sec-a" },
    ], undefined, [
      { ordinal: 1, type: "inserted", author: "Alice", ts: "1724000000", anchorId: "change-1", snippet: "added" },
    ]);
    assert.equal(getCachedChanges("C:/tmp/changes.lyx")?.at(0)?.anchorId, "change-1");
  });
});

describe("outline cache identity and access order", () => {
  it("treats alternate spellings as one entry and retains the latest complete render", () => {
    fc.assert(fc.property(fc.integer({ min: 0, max: 10000 }), fc.integer({min: 1, max: 100}), (index, line) => {
      const first = "C:/FIRST/alias-" + index + ".lyx";
      const second = process.platform === "win32" ? first.toLowerCase().replaceAll("/", "\\") : first;
      try {
        const change: LiveChangeEntry = { ordinal: 1, type: "deleted", author: "A", ts: "42", anchorId: "c", snippet: "x" };
        rememberOutline(first, [], undefined, [change]);
        const latest = [{ level: 1, id: "new", text: "Latest", number: "", line }];
        rememberOutline(second, latest);
        assert.deepEqual(getCachedOutline(first), latest);
        assert.deepEqual(getCachedChanges(second), [change]);
        forgetOutline(second);
        assert.equal(getCachedOutline(first), undefined);
      } finally { forgetOutline(first); }
    }));
  });

  it("keeps files containing literal backslashes distinct on POSIX", {skip:process.platform === "win32"}, () => {
    fc.assert(fc.property(fc.nat(), fc.nat(), (a,b) => {
      const file = "/tmp/" + a + "\\" + b + ".lyx";
      const nested = "/tmp/" + a + "/" + b + ".lyx";
      try {
        rememberOutline(file, [{level:1,id:"flat",number:"",text:"F"}]);
        rememberOutline(nested, [{level:1,id:"nested",number:"",text:"N"}]);
        assert.equal(getCachedOutline(file)?.[0]?.id, "flat");
        forgetOutline(file);
        assert.equal(getCachedOutline(nested)?.[0]?.id, "nested");
      } finally {
        forgetOutline(file);
        forgetOutline(nested);
      }
    }));
  });

  it("matches a bounded LRU model through replacements, reads, misses and forgets", () => {
    const path = (i: number) => "C:/lru/" + i + ".lyx";
    const indices = Array.from({length: 48}, (_, i) => i);
    const operations = fc.array(fc.tuple(fc.integer({min: 0, max: 47}), fc.constantFrom("read", "delete", "replace")), {minLength: 30, maxLength: 120});
    fc.assert(fc.property(operations, (steps) => {
      const recent: number[] = [];
      const labels = new Map<number, string>();
      let version = 0;
      function write(i: number): void {
        const label = String(++version);
        labels.set(i, label);
        rememberOutline(path(i), [{ id: label, level: 0, text: "", number: "" }]);
        recent.push(i);
        if (recent.length > 32) labels.delete(recent.shift()!);
      }
      indices.forEach(i => forgetOutline(path(i)));
      indices.slice(0, 32).forEach(write);
      for (const [i, op] of steps) {
        const pos = recent.indexOf(i);
        if (pos >= 0) recent.splice(pos, 1);
        if (op === "read") {
          assert.equal(getCachedOutline(path(i))?.[0]?.id, labels.get(i));
          if (pos >= 0) recent.push(i);
        } else if (op === "replace") write(i);
        else { forgetOutline(path(i)); labels.delete(i); }
      }
      for (const i of indices) assert.equal(getCachedOutline(path(i))?.[0]?.id, labels.get(i));
      indices.forEach(i => forgetOutline(path(i)));
    }));
  });
});

describe("Outline fallback locations", () => {
  it("gives each raw heading a stable, distinct ID even for colliding and starred titles", () => {
    const layouts = ["Part", "Chapter", "Section", "Subsection", "Subsubsection", "Paragraph", "Subparagraph"];
    fc.assert(fc.property(fc.array(fc.tuple(
      fc.integer({ min: 0, max: layouts.length - 1 }), fc.boolean(),
      fc.constantFrom("字", "漢字", "X", "x-2", "X 2", "été", "Été", "!!!", "v".repeat(55)),
    ), { minLength: 3, maxLength: 80 }), specs => {
      const lines = ["\\begin_layout constructor", "ignore", "\\end_layout"];
      const expected = specs.map(([index, starred, text]) => {
        const line = lines.length;
        lines.push("\\begin_layout " + layouts[index] + (starred ? "*" : ""),
          "\\begin_inset Argument 1", "\\begin_layout Plain Layout", "short title",
          "\\end_layout", "\\end_inset", text, "\\end_layout");
        return { level: index - 1, line, text };
      });
      const scanned = scanLyxHeadingLines(lines);
      assert.deepEqual(scanned.map(({ level, line, text }) => ({ level, line, text })), expected);
      assert.equal(new Set(scanned.map(e => e.id)).size, specs.length);
      for (const eol of ["\n", "\r\n"]) assert.deepEqual(scanLyxHeadingLines(lines.join(eol)), scanned);
    }));
  });

  it("finds styled heading layouts in order and respects supplied locations", () => {
    fc.assert(fc.property(fc.array(fc.boolean(), { minLength: 2, maxLength: 40 }), known => {
      const lines: string[] = [];
      const expected: number[] = [];
      const entries = known.map((located, i) => {
        const text = "Title " + i;
        lines.push("\\begin_layout Standard", text + " in body", "\\end_layout");
        const line = lines.length;
        expected.push(line);
        lines.push("\\begin_layout Section", "Title ", "\\series bold", String(i), "\\end_layout");
        return { text, id: "sec-" + i, level: 1, number: "", line: located ? line : undefined };
      });
      assert.deepEqual(attachApproxLines(entries, lines).map(e => e.line), expected);
    }));
  });

  it("resolves label and equation keys independently of their display order", () => {
    fc.assert(fc.property(fc.uniqueArray(fc.integer({ min: 0, max: 500 }), { minLength: 2, maxLength: 40 }), keys => {
      const lines: string[] = [];
      const locations = new Map<string, number>();
      for (const key of keys) {
        const label = "sec:" + key, eq = "eq:" + key;
        locations.set(label, lines.length);
        lines.push("\\begin_inset CommandInset label", "LatexCommand label",
          'name "' + label + '"', "\\end_inset", "\\begin_inset Formula");
        locations.set(eq, lines.length);
        lines.push("\\label{" + eq + "}", "\\end_inset");
      }
      const names = [...locations.keys()].sort();
      const entries = (kind: string, prefix: string) => names.filter(n => n.startsWith(prefix))
        .map(name => ({ kind, name, id: name, number: "", text: "" }));
      const nav = attachNavigateLines({
        labels: entries("label", "sec:"), equations: entries("equation", "eq:"),
        figures: [], tables: [], listings: [], algorithms: [],
      }, lines);
      for (const e of [...nav.labels, ...nav.equations]) assert.equal(e.line, locations.get(e.id));
    }));
  });

  it("keeps interrupted captions with their own float even when the next caption repeats", () => {
    fc.assert(fc.property(fc.array(fc.boolean(), { minLength: 3, maxLength: 45 }), styled => {
      const lines: string[] = [];
      const expected: number[] = [];
      const figures = [true, false, ...styled].map((split, i) => {
        const text = "Same title";
        expected.push(lines.length + (split ? 0 : 1));
        lines.push("\\begin_inset " + (i % 2 ? "Wrap" : "Float") + " figure",
          ...(split ? ["Same ", "\\series bold", "title"] : [text]), "\\end_inset", text + " in body");
        return { kind: "figure", id: "fig-" + i, number: "", text };
      });
      const nav = attachNavigateLines({ figures, labels: [], equations: [], tables: [], listings: [], algorithms: [] }, lines);
      assert.deepEqual(nav.figures.map(e => e.line), expected);
    }));
  });
});
