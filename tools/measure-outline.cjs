// node tools/measure-outline.cjs [compiled-directory ...]
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { execFileSync } = require("node:child_process");
const { performance } = require("node:perf_hooks");

const dirs = process.argv.slice(2);
if (!dirs.length) dirs.push("lyx_preview/out");
const guidePath = path.join(__dirname, "../tests/fixtures/Help/UserGuide.lyx");
const text = fs.readFileSync(guidePath, "utf8");
const guide = text.split(/\r?\n/);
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
// Labels appear alphabetically in the tree. Putting even keys first in
// the file used to trigger a full suffix scan for every later even key.
const labels = Array.from({ length: 1000 }, (_, i) => ({
  id: String(i), kind: "label", name: "sec:" + String(i).padStart(4, "0"), number: "", text: "",
}));
const shuffled = labels.filter((_, i) => !(i % 2)).concat(labels.filter((_, i) => i % 2));
const labelLines = shuffled.flatMap(e => [
  "\\begin_inset CommandInset label", "LatexCommand label", 'name "' + e.name + '"', "\\end_inset",
  ...Array(10).fill("Body text"),
]);
for (const pair of dirs) {
  const [dir, binary] = pair.split("=");
  const { attachApproxLines, attachNavigateLines, scanLyxHeadingLines, locateOutline, dedupeNavigateLabels } = require(path.resolve(dir, "outlineNest.js"));
  const headings = scanLyxHeadingLines(guide).map(({ line, ...rest }) => rest);
  const cases = {
    "guide headings": () => attachApproxLines(headings, guide),
    "split headings": () => attachApproxLines(entries, lines),
    "split captions": () => attachNavigateLines(nav, lines).figures,
    "unordered labels": () => attachNavigateLines({ ...nav, figures: [], labels }, labelLines).labels,
  };
  // Supply DIR=BINARY to include the actual host work done for a fresh
  // User Guide render. The timed part starts after lq returns its JSON.
  if (binary) {
    const cwd = path.resolve(__dirname, "../target/measure/outline");
    fs.mkdirSync(path.join(cwd, ".lq"), { recursive: true });
    const raw = execFileSync(path.resolve(binary), ["preview", guidePath], {
      cwd, encoding: "utf8", maxBuffer: 64 << 20, windowsHide: true,
      env: { ...process.env, LQ_PREVIEW_ASSET_DIR: cwd },
    });
    const { parseLiveStdout } = require(path.resolve(dir, "previewSession.js"));
    const render = parseLiveStdout(raw);
    const locate = ({outline, navigate}) => {
      const read = () => text.split(/\r?\n/);
      if (locateOutline) return locateOutline(outline, navigate, read);
      const lines = read();
      return { outline: attachApproxLines(outline, lines),
        navigate: attachNavigateLines(dedupeNavigateLabels(navigate), lines) };
    };
    cases["guide locations"] = () => locate(render);
    cases["guide parse + locations"] = () => locate(parseLiveStdout(raw));
    console.log(dir, "wire bytes", Buffer.byteLength(raw), "headings", render.outline.length);
  }
  for (const [name, work] of Object.entries(cases)) {
    const result = work();
    if (name === "split captions") {
      assert.deepEqual(result.map(e => e.line), entries.map((_, i) => i * 37));
    }
    if (name === "unordered labels") {
      console.log(dir, "correct label locations", result.filter((e, i) => e.line === (Math.floor(i / 2) + (i % 2) * 500) * 14).length);
    }
    const samples = Array.from({ length: 11 }, () => {
      const start = performance.now();
      work();
      return performance.now() - start;
    });
    console.log(dir, name, samples.sort((a, b) => a - b)[5].toFixed(2), "ms");
  }
}
