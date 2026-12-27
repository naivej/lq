import fc from "fast-check";
import { EventEmitter } from "node:events";
import { PassThrough } from "node:stream";
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { describe, it } from "node:test";
import { runLivePreview, type PreviewChild, type SpawnFn } from "./lqRunner";
import { AdapterError, LIVE_CONTRACT, emptyNavigate } from "./previewSession";

const VALID_PAYLOAD = JSON.stringify({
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
  outline: [{ level: 1, number: "1", text: "Intro", id: "sec-1" }],
  navigate: emptyNavigate(),
  changes: [],
  tokens: [],
});

function isAdapterError(code: string): (err: unknown) => boolean {
  return (err) => err instanceof AdapterError && err.code === code;
}

function adapterMessage(
  code: string,
  ...needles: RegExp[]
): (err: unknown) => boolean {
  return (err) =>
    err instanceof AdapterError &&
    err.code === code &&
    needles.every((n) => n.test(err.message));
}

function tempDir(): string {
  return mkdtempSync(join(tmpdir(), "lq-runner-"));
}

/** Write a Node fake and return a spawn hook that runs it through this node. */
function writeFake(dir: string, name: string, js: string): SpawnFn {
  const script = join(dir, `${name}.js`);
  writeFileSync(script, js);
  return (_command, args, options) => spawn(process.execPath, [script, ...args], options);
}

describe("runLivePreview", () => {
  it("resolves a valid preview payload and runs in the document's directory", async () => {
    const dir = tempDir();
    try {
      const file = join(dir, "a.lyx");
      let seenCwd: string | undefined;
      const base = writeFake(dir, "ok", `process.stdout.write(${JSON.stringify(VALID_PAYLOAD)});\n`);
      const lq: SpawnFn = (command, args, options) => {
        seenCwd = options.cwd;
        return base(command, args, options);
      };
      const render = await runLivePreview("fake", file, 5000, undefined, undefined, undefined, lq);
      assert.equal(render.contract, LIVE_CONTRACT);
      assert.equal(render.outline[0]?.text, "Intro");
      assert.equal(seenCwd, dirname(file));
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("cancels the child when the signal aborts", async () => {
    const dir = tempDir();
    try {
      const lq = writeFake(dir, "slow", "setTimeout(function () { process.exit(0); }, 5000);\n");
      const ac = new AbortController();
      const promise = runLivePreview("fake", join(tmpdir(), "a.lyx"), 30000, ac.signal, undefined, undefined, lq);
      setTimeout(() => ac.abort(), 100);
      await assert.rejects(promise, isAdapterError("CANCELLED"));
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("passes the asset directory to the child and waits for it to close on cancellation", async () => {
    const dir = tempDir();
    try {
      const base = writeFake(dir, "slow", "setTimeout(function () {}, 5000);\n");
      let closed = false;
      const spawnWithAssets: SpawnFn = (command, args, options) => {
        assert.equal(options.env?.LQ_PREVIEW_ASSET_DIR, dir);
        assert.equal(options.env?.LQ_PREVIEW_FORMAT, "lyx-preview/columns-1");
        assert.equal(options.env?.LQ_PREVIEW_HTML, "raw-1");
        assert.equal(options.env?.LQ_PREVIEW_PREVIOUS_ASSETS, "");
        const child = base(command, args, options);
        child.once("close", () => { closed = true; });
        return child;
      };
      const ac = new AbortController();
      const result = runLivePreview("fake", join(dir, "a.lyx"), 5000, ac.signal, undefined, undefined, spawnWithAssets, dir);
      ac.abort();
      await assert.rejects(result, isAdapterError("CANCELLED"));
      assert.equal(closed, true);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("rejects immediately for an already-aborted signal", async () => {
    const dir = tempDir();
    try {
      const lq = writeFake(dir, "slow", "setTimeout(function () { process.exit(0); }, 5000);\n");
      const ac = new AbortController();
      ac.abort();
      await assert.rejects(
        runLivePreview("fake", join(tmpdir(), "a.lyx"), 30000, ac.signal, undefined, undefined, lq),
        isAdapterError("CANCELLED"),
      );
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("rejects with TIMEOUT when the child hangs", async () => {
    const dir = tempDir();
    try {
      const lq = writeFake(dir, "slow", "setTimeout(function () { process.exit(0); }, 5000);\n");
      await assert.rejects(
        runLivePreview("fake", join(tmpdir(), "a.lyx"), 200, undefined, undefined, undefined, lq),
        adapterMessage("TIMEOUT", /timeoutMs/, /large/),
      );
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("rejects with OUTPUT_LIMIT when stdout overflows", async () => {
    const dir = tempDir();
    try {
      const lq = writeFake(
        dir,
        "noisy",
        "for (var i = 0; i < 200; i++) process.stdout.write('x'.repeat(100) + '\\n');\n",
      );
      await assert.rejects(
        runLivePreview("fake", join(tmpdir(), "a.lyx"), 5000, undefined, 64, 64, lq),
        adapterMessage("OUTPUT_LIMIT", /protect memory/, /smaller document/),
      );
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("rejects with OUTPUT_LIMIT when stderr overflows", async () => {
    const dir = tempDir();
    try {
      const lq = writeFake(
        dir,
        "noisy-stderr",
        "for (var i = 0; i < 200; i++) process.stderr.write('x'.repeat(100) + '\\n');\n",
      );
      await assert.rejects(
        runLivePreview("fake", join(tmpdir(), "a.lyx"), 5000, undefined, 16 * 1024 * 1024, 64, lq),
        adapterMessage("OUTPUT_LIMIT", /protect memory/, /smaller document/),
      );
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("rejects with MISSING_BINARY naming both settings", async () => {
    await assert.rejects(
      runLivePreview(join(tmpdir(), "no-such-lq-binary"), join(tmpdir(), "a.lyx"), 5000),
      adapterMessage("MISSING_BINARY", /lyx-preview\.lqPath/, /unmanagedLqPath/),
    );
  });
});

describe("Preview transport properties", () => {
  // Only the process boundary is simulated. The runner decodes the real Node streams.
  function pipe() {
    const child = new EventEmitter() as PreviewChild;
    const stdout = new PassThrough(), stderr = new PassThrough();
    let kills = 0;
    Object.assign(child, { stdout, stderr, kill() { ++kills; return true; } });
    const spawn: SpawnFn = () => child;
    return { stdout,stderr, spawn, kills: () => kills,
      close() { stdout.end(); stderr.end(); child.emit("close",0); } };
  }

  it("decodes split UTF-8 and enforces exact stdout and stderr byte limits", async () => {
    const chars = fc.array(fc.constantFrom("a",'"',"\n","😀","É","字","α","\\","𝔸"),{minLength:2,maxLength:40});
    await fc.assert(fc.asyncProperty(chars, fc.integer({min:1,max:32}), fc.constantFrom("stdout","stderr","ok"),
      async (symbols, step, overflow) => {
        const html = symbols.join("") + "𐐀字";
        const payload = Buffer.from(JSON.stringify({...JSON.parse(VALID_PAYLOAD),html}));
        const warning = Buffer.from(html);
        const p = pipe();
        const result = runLivePreview("lq","sample.lyx",5000,undefined,
          payload.length - Number(overflow === "stdout"), warning.length - Number(overflow === "stderr"),p.spawn);
        for (let offset = 0; offset < Math.max(payload.length,warning.length); offset += step) {
          p.stdout.write(payload.subarray(offset,offset+step));
          p.stderr.write(warning.subarray(offset,offset+step));
        }
        p.close();
        if (overflow === "ok") assert.equal((await result).html,html);
        else await assert.rejects(result,adapterMessage("OUTPUT_LIMIT",new RegExp(overflow)));
        assert.equal(p.kills(),Number(overflow !== "ok"));
      }));
  });

  it("assembles streamed pages with arbitrary UTF-8 cuts, embedded delimiters and exact byte limits", async () => {
    const values = fc.array(fc.constantFrom("\0","字","🦜","é","\n","&lt;"," ","{}","'"), {maxLength:24});
    await fc.assert(fc.asyncProperty(values, fc.integer({min:1,max:51}),
      fc.constantFrom("ok","limit","legacy","short","long","truncated","extra","missing","mixed"),
      async (symbols, step, variant) => {
        const html = `<article class="lyx-live">\0${symbols.join("")}</article>`;
        const data = {
          ...JSON.parse(VALID_PAYLOAD),
          contract:"lyx-preview/columns-1", tokens:{ids:[],selectors:[],includes:[]},
          html:variant === "mixed" ? "second page" : "",
          htmlBytes:Buffer.byteLength(html) + Number(variant === "long") - Number(variant === "short"),
        };
        const metadata = JSON.stringify(data);
        const body = variant === "missing" ? "" : html + "\0";
        const payload = Buffer.from(variant === "legacy" ? VALID_PAYLOAD :
          body + (variant === "truncated" ? metadata.slice(0,-1) : metadata) + (variant === "extra" ? "\0" : "") + "\n");
        const p = pipe();
        const previous = "render-" + step;
        let source: string | undefined;
        const launch: SpawnFn = (cmd,args,options) => {
          source = options.env?.LQ_PREVIEW_PREVIOUS_ASSETS;
          return p.spawn(cmd,args,options);
        };
        const result = runLivePreview("lq","sample.lyx",5000,undefined,
          payload.length - Number(variant === "limit"), 256, launch, join(tmpdir(),"assets"), join(tmpdir(),previous));
        assert.equal(source, previous);
        for (let i=0; i<payload.length; i+=step) p.stdout.write(payload.subarray(i,i+step));
        p.close();
        if (variant === "ok") {
          const response = await result;
          assert.equal(response.html,html);
          assert.equal(response.contract,LIVE_CONTRACT);
          assert.ok(!("htmlBytes" in response));
        } else if (variant === "legacy") assert.deepEqual(await result,JSON.parse(VALID_PAYLOAD));
        else if (variant === "limit") await assert.rejects(result,isAdapterError("OUTPUT_LIMIT"));
        else await assert.rejects(result,(err:unknown) => err instanceof AdapterError &&
          (err.code === "CONTRACT" || err.code === "MALFORMED_JSON"));
        assert.equal(p.kills(),Number(variant === "limit"));
      }), {numRuns:250});
  });

  it("waits for the asset writer to close and preserves the first failure through late events", async () => {
    await fc.assert(fc.asyncProperty(fc.constantFrom("abort","stdout","stderr"),fc.string({minLength:1}),async (event,extra) => {
      const p = pipe();
      const abort = new AbortController();
      const result = runLivePreview("lq","input.lyx",5000,abort.signal,8,8,p.spawn,"preview-assets");
      let settled = false;
      const error = assert.rejects(result, isAdapterError(event === "abort" ? "CANCELLED" : "OUTPUT_LIMIT"))
        .finally(() => {settled = true;});
      if (event === "abort") abort.abort();
      else p[event].write("12345678" + extra);
      abort.abort();
      p.stderr.write("late error");
      p.stdout.write(VALID_PAYLOAD);
      await new Promise<void>(done => setImmediate(done));
      assert.equal(settled,false);
      assert.equal(p.kills(),1);
      p.close();
      await error;
    }));
  });
});
