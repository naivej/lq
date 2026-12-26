// node tools/measure-outline.cjs [compiled-directory ...]
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { performance } = require("node:perf_hooks");

const dirs = process.argv.slice(2);
if (!dirs.length) dirs.push("lyx_preview/out");
const guide = fs.readFileSync(path.join(__dirname, "../tests/fixtures/Help/UserGuide.lyx"), "utf8").split(/\r?\n/);
const entries = Array.from({ length: 500 }, (_, i) => ({
  level: 1, kind: "figure", id: String(i), number: String(i + 1), text: "Caption " + i,
}));
// Inset content (formatting, math, references) interrupts a rendered title on disk.
const lines = entries.flatMap(e => [
  "\\begin_inset Float figure", "\\begin_layout Plain Layout",
  "Caption ", "\\series bold", e.id, "\\end_layout", "\\end_inset",
  ...Array(30).fill("Body text"),
]);
const nav = { figures: entries, tables: [], equations: [], labels: [], listings: [], algorithms: [] };
for (const dir of dirs) {
  const { attachApproxLines, attachNavigateLines, scanLyxHeadingLines } = require(path.resolve(dir, "outlineNest.js"));
  const headings = scanLyxHeadingLines(guide).map(({ line, ...rest }) => rest);
  const cases = {
    "guide headings": () => attachApproxLines(headings, guide),
    "split headings": () => attachApproxLines(entries, lines),
    "split captions": () => attachNavigateLines(nav, lines).figures,
  };
  for (const [name, work] of Object.entries(cases)) {
    const result = work();
    if (name === "split captions") {
      assert.deepEqual(result.map(e => e.line), entries.map((_, i) => i * 37));
    }
    const samples = Array.from({ length: 11 }, () => {
      const start = performance.now();
      work();
      return performance.now() - start;
    });
    console.log(dir, name, samples.sort((a, b) => a - b)[5].toFixed(2), "ms");
  }
}
