// node --expose-gc tools/measure-tree.cjs path/to/old/out lyx_preview/out
// Exercise the actual compiled Outline provider. VS Code's UI is outside this measurement.
const { resolve } = require("node:path");
const Module = require("node:module");
const { performance } = require("node:perf_hooks");
if (!global.gc || process.argv.length < 3) throw Error("Pass --expose-gc and one or more compiled extension directories.");
const vscode = {
  EventEmitter: class { fire() {} },
  TreeItem: class { constructor(label, state) { Object.assign(this, { label, collapsibleState: state }); } },
  ThemeIcon: class { constructor(id) { this.id = id; } },
  TreeItemCollapsibleState: { None: 0, Collapsed: 1, Expanded: 2 },
  commands: { executeCommand() {} },
};
const original = Module._load;
Module._load = function (request, ...args) {
  return request === "vscode" ? vscode : original.call(this, request, ...args);
};
const providers = process.argv.slice(2).map(dir => [dir, require(resolve(dir, "outlineTree.js")).LyxOutlineTreeProvider]);
Module._load = original;
const changes = Array.from({length: 20000}, (_, i) => ({
  ordinal: i + 1, author: "Reviewer " + i % 8, anchorId: "change-" + i,
  type: i % 2 ? "inserted" : "deleted", ts: String(1700000000 + i), snippet: "Text " + i,
}));
const headings = Array.from({length: 1000}, (_, i) => ({
  level: i % 5 ? 2 : 1, number: String(i), id: "section-" + i, text: "Heading " + i, line: i * 3,
}));
function walk(provider, parent) {
  let count = 0;
  for (const child of provider.getChildren(parent)) {
    if (provider.getParent(child) !== parent) throw Error("Wrong parent");
    count += 1 + walk(provider, child);
  }
  return count;
}
const median = values => Number(values.sort((a,b) => a-b)[Math.floor(values.length / 2)].toFixed(3));
function render(tree, mode) {
  const refresh = () => tree.refresh("sample.lyx", headings, undefined, changes);
  if (mode === "refocus") { refresh(); walk(tree); }
  const start = performance.now();
  refresh();
  if (mode === "roots" && tree.getChildren().length !== 2) throw Error("Missing groups");
  if (mode === "expanded" && walk(tree) !== changes.length + headings.length + 10) throw Error("Missing entries");
  return performance.now() - start;
}
const rows = [];
for (const mode of ["hidden", "roots", "expanded", "refocus"]) {
  for (const [dir, Provider] of providers) {
    const times = [];
    for (let i = 0; i < 9; ++i) {
      global.gc();
      const elapsed = render(new Provider(), mode);
      if (i > 1) times.push(elapsed);
    }
    // Retain several independent providers. The shared CLI payload is allocated before the sample.
    const held = [];
    function retain(count) {
      for (let i = 0; i < count; ++i) {
        const tree = new Provider();
        held.push(tree);
        render(tree, mode);
      }
      global.gc();
      return process.memoryUsage().heapUsed;
    }
    const initial = retain(2);
    const heapMiB = (retain(4) - initial) / 1048576 / 4;
    if (held.length !== 6) throw Error("Heap sample missing providers");
    rows.push({dir, mode, ms: median(times), heapMiB: Math.abs(heapMiB) < 0.025 ? "below noise" : Number(heapMiB.toFixed(3))});
  }
}
console.table(rows);
