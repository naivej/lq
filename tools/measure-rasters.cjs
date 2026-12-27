// node tools/measure-rasters.cjs /path/to/lq ...
// Alternate builds in isolated private render directories. Simulate 24
// line drawings or one noisy 4096x4096 photograph in the raster cache.
// No conversion tool is needed. Compare bytes after retiring each old page.
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const os = require("node:os");
const { createHash } = require("node:crypto");
const zlib = require("node:zlib");
const { spawnSync } = require("node:child_process");
const binaries = process.argv.slice(2).map(p => path.resolve(p));
assert.ok(binaries.length, "pass at least one lq binary");
function u32(n) {
  const out = Buffer.alloc(4);
  out.writeUInt32BE(n);
  return out;
}
function chunk(kind,...bytes) {
  const block = Buffer.concat([Buffer.from(kind),...bytes]);
  return Buffer.concat([u32(block.length - 4), block, u32(zlib.crc32(block))]);
}
function image(solid, index) {
  const side = 4096, stride = side * 3 + 1;
  const samples = Buffer.alloc(stride * side);
  if (solid) {
    for (let y = 0; y < side; y++) {
      const x = (y * (index + 1)) % side;
      samples.fill(255, y * stride + 1 + 3 * x, y * stride + 4 + 3 * x);
    }
  } else {
    let seed = 42;
    for (let i = 0; i < samples.length; i++) {
      seed = (Math.imul(seed,1664525) + 1013904223) >>> 0;
      if (i % stride) samples[i] = seed >>> 24;
    }
  }
  const data = zlib.deflateSync(samples,{ level:solid ? 6 : 0 });
  return Buffer.concat([
    Buffer.from("89504e470d0a1a0a","hex"),
    chunk("IHDR",u32(side),u32(side),Buffer.from([8,2,0,0,0])),
    chunk("IDAT",data),chunk("IEND"),
  ]);
}

const median = xs => Number(xs.sort((a,b) => a-b)[xs.length >> 1].toFixed(1));
const hash = b => createHash("sha256").update(b).digest("hex");

function trial(solid,base) {
  const cache = path.join(base,".lq","cache","raster");
  const count = solid ? 24 : 1;
  const file = path.join(base, "article.lyx");
  fs.mkdirSync(cache,{ recursive:true });
  const names = [];
  const document = String.raw`#LyX
\lyxformat 643
\begin_document
\begin_header
\textclass article
\end_header
\begin_body
\begin_layout Standard
\begin_inset Graphics
	filename graph.eps
\end_inset
\end_layout
\end_body
\end_document
`;
  const figure = document.slice(document.indexOf("\\begin_layout"), document.indexOf("\\end_body"));
  const figures = Array.from({length:count}, (_,i) => {
    const name = "graph" + i + ".eps";
    const src = "%!PS-Adobe-3.0 EPSF-3.0\n% Figure " + i + "\n";
    fs.writeFileSync(path.join(base,name),src);
    names.push(hash(src) + "-d120-p0c.png");
    return figure.replace("graph.eps",name);
  });
  fs.writeFileSync(file,document.replace(figure,figures.join("")));
  const expected = new Map(names.map((name,index) => [name,image(solid,index)]));
  const states = binaries.map(bin => ({bin, ms:[], linked:0}));
  for (const [name,data] of expected) fs.writeFileSync(path.join(cache,name),data);
  for (let run = 0; run <= 7; ++run) {
    for (const state of states) {
      const dir = fs.mkdtempSync(path.join(base,"render-"));
      const env = {
        ...process.env,
        LQ_PREVIEW_ASSET_DIR:dir,
        LQ_PREVIEW_FORMAT:"lyx-preview/columns-1",
        LQ_PREVIEW_HTML:"raw-1",
        LQ_PREVIEW_RASTER_CHECKS:state.checks || "",
        LQ_PREVIEW_PREVIOUS_ASSETS:state.dir ? path.basename(state.dir) : "",
      };
      const start = performance.now();
      const result = spawnSync(state.bin, ["preview",file], {cwd:base, windowsHide:true, env, encoding:"utf8"});
      const ms = performance.now()-start;
      assert.equal(result.status,0,result.stderr);
      state.checks = JSON.parse(result.stdout.slice(result.stdout.lastIndexOf("\0")+1)).rasterChecks;
      for (const [name,data] of expected) {
        assert.ok(result.stdout.includes(name));
        const asset = path.join(dir,name);
        if (state.dir) {
          state.linked += Number(fs.statSync(asset).nlink === 2);
          fs.unlinkSync(path.join(state.dir,name));
        }
        assert.deepEqual(fs.readFileSync(asset),data);
        assert.equal(fs.statSync(path.join(cache,name)).nlink,1);
      }
      if (state.dir) {
        state.ms.push(ms);
        fs.rmdirSync(state.dir);
      }
      state.dir = dir;
    }
    states.reverse();
  }
  const totalBytes = [...expected.values()].reduce((n,b) => n+b.length,0);
  for (const state of states) console.log({
    bin:path.basename(state.bin), count, totalBytes, checks:(state.checks?.length || 0)/64,
    linked:state.linked, medianMS:median(state.ms),
  });
}

for (const solid of [true,false]) {
  const base = fs.mkdtempSync(path.join(os.tmpdir(),"lq-reuse-"));
  try {
    trial(solid,base);
  } finally {
    if (path.dirname(base) !== os.tmpdir() || !path.basename(base).startsWith("lq-reuse-")) throw new Error(base);
    fs.rmSync(base, { recursive:true,force:true });
  }
}
