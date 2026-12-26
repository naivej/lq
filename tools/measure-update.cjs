// Each measurement runs in a new Node process. All responses are generated locally.
// node tools/measure-update.cjs path/to/old/out lyx_preview/out
const { mkdtempSync, rmSync } = require("node:fs");
const { join, resolve } = require("node:path");
const { createHash } = require("node:crypto");
const { tmpdir } = require("node:os");
const { execFileSync } = require("node:child_process");
async function run(dir) {
  const { ensureManagedLq } = require(resolve(dir, "lqEnsure.js"));
  const count = 512;
  const chunk = Buffer.alloc(65536, 42);
  const hash = createHash("sha256");
  for (let i = 0; i < count; ++i) hash.update(chunk);
  const sums = new Response(hash.digest("hex") + "  lq_linux64\n");
  const target = mkdtempSync(join(tmpdir(), "lyx-update-"));
  let sent = 0;
  try {
    const fetchFn = async url => url.endsWith("SHA256SUMS") ? sums : new Response(new ReadableStream({
      pull(controller) {
        if (sent === count) controller.close();
        else { ++sent; controller.enqueue(chunk); }
      },
    }));
    const start = performance.now();
    const result = await ensureManagedLq(join(target, "lq"), { fetchFn, platform: "linux", arch: "x64" });
    if (!result.updated || sent !== count) throw Error("Incomplete update");
    console.log(JSON.stringify({ ms: performance.now() - start, peakMiB: process.resourceUsage().maxRSS / 1024 }));
  } finally {
    rmSync(target, { recursive: true, force: true });
  }
}
if (process.argv[2] === "--sample") {
  void run(process.argv[3]).catch(error => { console.error(error); process.exitCode = 1; });
} else {
  const median = v => Number(v.sort((a,b) => a-b)[v.length >> 1].toFixed(2));
  console.table(process.argv.slice(2).map(dir => {
    const one = () => JSON.parse(execFileSync(process.execPath, [__filename, "--sample", dir], { windowsHide: true }));
    one();
    const samples = Array.from({ length: 5 }, one);
    return { dir, ms: median(samples.map(x => x.ms)), peakMiB: median(samples.map(x => x.peakMiB)) };
  }));
}
