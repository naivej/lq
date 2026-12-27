import fc from "fast-check";
import { createHash } from "node:crypto";
import { EventEmitter } from "node:events";
import { PassThrough } from "node:stream";
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { describe, it } from "node:test";
import { runLivePreview, type PreviewChild, type RunOptions, type SpawnFn } from "./lqRunner";
import { PreviewProcesses } from "./previewProcess";
import { AdapterError, LIVE_CONTRACT, type LiveRender, emptyNavigate } from "./previewSession";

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
      const render = await runLivePreview("fake", file, 5000, {spawnFn: lq});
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
      const promise = runLivePreview("fake", join(tmpdir(), "a.lyx"), 30000, {signal: ac.signal, spawnFn: lq});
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
        assert.equal(options.env?.LQ_PREVIEW_DOM, "owners-1");
        assert.equal(options.env?.LQ_PREVIEW_PREVIOUS_ASSETS, "");
        assert.equal(options.env?.LQ_PREVIEW_RASTER_CHECKS, "");
        const child = base(command, args, options);
        child.once("close", () => { closed = true; });
        return child;
      };
      const ac = new AbortController();
      const result = runLivePreview("fake", join(dir, "a.lyx"), 5000, {signal: ac.signal, spawnFn: spawnWithAssets, assetDir: dir});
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
        runLivePreview("fake", join(tmpdir(), "a.lyx"), 30000, {signal: ac.signal, spawnFn: lq}),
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
        runLivePreview("fake", join(tmpdir(), "a.lyx"), 200, {spawnFn: lq}),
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
        runLivePreview("fake", join(tmpdir(), "a.lyx"), 5000, {maxStdoutBytes: 64, maxStderrBytes: 64, spawnFn: lq}),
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
        runLivePreview("fake", join(tmpdir(), "a.lyx"), 5000, {maxStderrBytes: 64, spawnFn: lq}),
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
        const result = runLivePreview("lq","sample.lyx",5000,{
          maxStdoutBytes: payload.length - Number(overflow === "stdout"),
          maxStderrBytes: warning.length - Number(overflow === "stderr"),
          spawnFn: p.spawn,
        });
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
        const result = runLivePreview("lq","sample.lyx",5000,{
          maxStdoutBytes: payload.length - Number(variant === "limit"),
          maxStderrBytes: 256,
          spawnFn: launch,
          assetDir: join(tmpdir(),"assets"),
          previousAssets: join(tmpdir(),previous),
        });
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

  it("reuses only the offered token and change indexes within the combined byte limit", async () => {
    function block(data: unknown) {
      const wire = JSON.stringify(data);
      return {key:createHash("sha256").update(wire).digest("hex"),bytes:Buffer.byteLength(wire),data};
    }
    await fc.assert(fc.asyncProperty(fc.integer({min:1,max:100}), fc.boolean(),
      fc.constantFrom("saved","new","missing","wrong","short","forged","corrupt","limit","icons"),
      async (n, reuseTokens, variant) => {
        const html = '<article class="lyx-live">🍎</article>';
        const tokens = block({ids:[1,-1],selectors:[`layout[字]:nth-match(${n})`,0],includes:[]});
        const changes = block({authors:["Åsa"],by:[1],ts:[String(n)],snippets:["\\字🦜\0"]});
        const wire = (t:unknown,c:unknown,icons?:unknown) => html+"\0"+JSON.stringify({
          ...JSON.parse(VALID_PAYLOAD),contract:"lyx-preview/columns-1",html:"",htmlBytes:Buffer.byteLength(html),
          tokens:t,changes:c,icons,
        });
        const icon = {key:"c".repeat(64),src:"data:image/png;base64,YQ=="};
        async function read(body:string, prior?:LiveRender, limit?:number) {
          const p = pipe();
          let sent: string | undefined;
          const result = runLivePreview("lq","sample.lyx",5000,{
            assetDir:"render",previous:prior,maxStdoutBytes:limit,
            spawnFn(cmd,args,options) {
              sent = options.env?.LQ_PREVIEW_INDEXES;
              return p.spawn(cmd,args,options);
            },
          });
          p.stdout.write(body);
          p.close();
          const render = await result;
          assert.equal(sent,prior ? `keys-1:${tokens.key}:${changes.key}` : "keys-1::");
          return render;
        }
        const first = await read(wire(tokens.data,changes.data,[icon]));
        const old = reuseTokens ? tokens : changes;
        const fresh = reuseTokens
          ? block({authors:["Bob"],by:[-1],ts:["3"],snippets:["B"]})
          : block({ids:[1],selectors:["layout"],includes:[]});
        const same = {reuse:old.key,bytes:old.bytes};
        if (variant === "wrong") same.reuse = "0".repeat(64);
        if (variant === "short") same.bytes--;
        if (variant === "forged") fresh.data = {...same,data:fresh.data};
        if (variant === "corrupt") fresh.data = {};
        const other = variant === "new" || variant === "forged" || variant === "corrupt" ? fresh.data :
          reuseTokens ? {reuse:changes.key,bytes:changes.bytes} : {reuse:tokens.key,bytes:tokens.bytes};
        const body = wire(reuseTokens?same:other,reuseTokens?other:same,
          variant === "icons" ? [{key:icon.key}] : undefined);
        const limit = variant === "limit" || variant === "icons"
          ? Buffer.byteLength(body)+tokens.bytes+changes.bytes+(variant === "icons" ? icon.src.length : 0)-1
          : undefined;
        const result = read(body,variant === "missing" ? undefined : first,limit);
        if (variant === "limit" || variant === "icons") {
          await assert.rejects(result,isAdapterError("OUTPUT_LIMIT"));
        } else if (variant === "saved" || variant === "new") {
          const next = await result;
          assert.equal(next.tokens === first.tokens, variant === "saved" || reuseTokens);
          assert.equal(next.changes === first.changes,variant === "saved" || !reuseTokens);
        } else await assert.rejects(result,isAdapterError("CONTRACT"));
      }),{numRuns:150});
  });

  it("reuses only offered toolbar bytes with the same limit as a fresh response", async () => {
    await fc.assert(fc.asyncProperty(fc.integer({min:1,max:140}), fc.boolean(),
      fc.constantFrom("same","new","lost","oversized","broken","markup","conflict"),
      async (n, reverse, kind) => {
        const png = "data:image/png;base64,aWNvbg==";
        const previous = Array.from({length:n}, (_,i) => ({
          key:i.toString(16).padStart(64,"0"),
          src:"data:image/svg+xml;base64," + Buffer.from("<svg>"+i+"</svg>").toString("base64"),
        }));
        if (reverse) previous.reverse();
        const offer = previous.slice(0,128);
        const first = previous[0];
        const icons = offer.map(({key}) => ({key} as {key?:string;src?:string})).reverse();
        if (kind === "new") icons.push({src:png});
        if (kind === "lost") icons.push({key:previous[128]?.key ?? "f".repeat(64)});
        if (kind === "broken") icons.push({key:"0xz",src:png});
        if (kind === "markup") icons.push({src:png+"</template><script>"});
        if (kind === "conflict") icons.push({key:first.key,src:png});
        const html = '<article class="lyx-live"></article>';
        const wire = html + "\0" + JSON.stringify({
          ...JSON.parse(VALID_PAYLOAD), contract:"lyx-preview/columns-1",
          tokens:{ids:[],selectors:[],includes:[]}, html:"", htmlBytes:html.length, icons,
        });
        const total = Buffer.byteLength(wire) + offer.reduce((sum,row)=> sum+row.src.length,0);
        const p = pipe();
        let sent: string | undefined;
        const result = runLivePreview("lq","sample.lyx",5000,{
          maxStdoutBytes:total - Number(kind==="oversized"), assetDir:"current", previous:{icons:previous},
          spawnFn(cmd,args,options) {
            sent = options.env?.LQ_PREVIEW_ICONS;
            return p.spawn(cmd,args,options);
          },
        });
        p.stdout.write(wire);
        p.close();
        if (kind === "oversized") await assert.rejects(result,isAdapterError("OUTPUT_LIMIT"));
        else if (kind === "same" || kind === "new") {
          const expected: {key?:string;src:string}[] = [...offer].reverse();
          if (kind === "new") expected.push({src:png});
          assert.deepEqual((await result).icons,expected);
        } else await assert.rejects(result,isAdapterError("CONTRACT"));
        assert.equal(sent, "keys-1:" + offer.map(row => row.key).join(""));
      }), {numRuns:160});
  });

  it("carries only bounded image checks between two complete streamed pages", async () => {
    await fc.assert(fc.asyncProperty(fc.constantFrom(0,1,2,63,64,127,128,129),
      fc.constantFrom("valid","broken","partial"), async (count, variant) => {
        const checks = "ab".repeat(32 * count) +
          (variant === "broken" ? "x".repeat(64) : variant === "partial" ? "3" : "");
        const html = '<article class="lyx-live"></article>';
        const payload = html + "\0" + JSON.stringify({
          ...JSON.parse(VALID_PAYLOAD), contract:"lyx-preview/columns-1",
          tokens:{ids:[],selectors:[],includes:[]}, html:"", htmlBytes:html.length, rasterChecks:checks,
        });
        const p = pipe();
        const result = runLivePreview("lq","sample.lyx",5000,{spawnFn:p.spawn,assetDir:"render-first"});
        p.stdout.write(payload);
        p.close();
        if (variant !== "valid" || count < 1 || count > 128) {
          await assert.rejects(result,isAdapterError("CONTRACT"));
          return;
        }
        const first = await result;
        const q = pipe();
        let delivered: string | undefined;
        const next = runLivePreview("lq","sample.lyx",5000,{
          assetDir:"render-next",previousAssets:"render-first",previous:first,
          spawnFn(cmd,args,options) {
            delivered = options.env?.LQ_PREVIEW_RASTER_CHECKS;
            return q.spawn(cmd,args,options);
          },
        });
        q.stdout.write(VALID_PAYLOAD);
        q.close();
        assert.equal(delivered,checks);
        assert.equal((await next).rasterChecks,undefined);
      }));
  });

  it("waits for the asset writer to close and preserves the first failure through late events", async () => {
    await fc.assert(fc.asyncProperty(fc.constantFrom("abort","stdout","stderr"),fc.string({minLength:1}),async (event,extra) => {
      const p = pipe();
      const abort = new AbortController();
      const result = runLivePreview("lq","input.lyx",5000,{
        signal: abort.signal, maxStdoutBytes:8, maxStderrBytes:8, spawnFn:p.spawn, assetDir:"preview-assets",
      });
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

describe("Reusing lq between saved revisions", () => {
  function frame(html: string): Buffer {
    const payload = JSON.stringify({
      ...JSON.parse(VALID_PAYLOAD),
      contract: "lyx-preview/columns-1",
      tokens: {ids:[],selectors:[],includes:[]},
      html: "", htmlBytes: Buffer.byteLength(html),
    });
    return Buffer.concat([Buffer.from(html + "\0" + payload + "\n"), Buffer.from([255])]);
  }

  function fakePool(steps: (Buffer | "disconnect" | "hang")[], step: number, idleMs = 5000) {
    const processes = new PreviewProcesses(idleMs);
    const requests: string[] = [], children: PreviewChild[] = [];
    const closed = new Set<number>();
    const spawnFn: SpawnFn = (_exe, _args, options) => {
      const id = children.length;
      const stdin = new PassThrough(), stdout = new PassThrough(), stderr = new PassThrough();
      const child = new EventEmitter() as PreviewChild;
      children.push(child);
      function close() {
        if (closed.has(id)) return;
        closed.add(id);
        child.emit("close",0);
      }
      const framed = options.env?.LQ_PREVIEW_SESSION === "frames-1";
      const send = () => {
        const reply = steps.shift();
        assert.ok(reply);
        if (reply === "disconnect") return close();
        if (reply === "hang") return;
        for (let i = 0; i < reply.length; i += step) stdout.write(reply.subarray(i,i + step));
        if (!framed || reply.at(-1) !== 255) close();
      };
      stdin.on("data", (part:Buffer) => {
        const command = JSON.parse(part.toString()) as {assets:string; offers:{previous:string}};
        assert.deepEqual(Object.keys(command).sort(),["assets","offers"]);
        assert.ok(command.assets.startsWith("render-"));
        assert.ok(command.offers.previous.startsWith("render-"));
        requests.push(command.assets);
        queueMicrotask(send);
      });
      Object.assign(child,{stdin, stdout, stderr, kill:() => { queueMicrotask(close); return true; }});
      queueMicrotask(send);
      return child;
    };
    const run = (i: number, extra: RunOptions = {}, file = "book.lyx", exe = process.execPath, timeout = 3000) =>
      runLivePreview(exe, join(tmpdir(), file), timeout, {
        assetDir:join(tmpdir(),"root","render-"+i), previousAssets:join(tmpdir(),"root","render-"+(i-1)),
        spawnFn, processes, ...extra,
      });
    return {run, requests, closed, children, processes};
  }

  it("reuses only the same document and root, without accumulating readers, even across UTF-8 cuts", async () => {
    const text = fc.array(fc.constantFrom("𝒙","\0","é","\n",'"',"{","ӿ","🦜","ÿ"," "),{maxLength:20});
    await fc.assert(fc.asyncProperty(fc.array(text,{minLength:2,maxLength:12}),fc.integer({min:1,max:300}),
      async (bodies, step) => {
        const pages = bodies.map((body,i)=>`<article class="lyx-live">${i} ${body.join("")}</article>`);
        const responses = pages.map(frame);
        const pool = fakePool([...responses,frame(pages[0]),frame(pages[1])],step);
        try {
          for (const [i,html] of pages.entries()) {
            const response = await pool.run(i+1,{maxStdoutBytes:responses[i].length-1});
            assert.equal(response.html,html);
            assert.equal(pool.children.length,1);
            assert.ok(pool.children[0].stdout.listenerCount("data") <= 1);
          }
          assert.deepEqual(pool.requests,pages.slice(1).map((_,i)=>"render-"+(i+2)));
          await pool.run(30,{},"other.lyx");
          await pool.run(31,{assetDir:join(tmpdir(),"other","render-31")},"other.lyx");
          assert.equal(pool.children.length,3);
          pool.processes.close(join(tmpdir(),"other"));
          await new Promise<void>(done=>setImmediate(done));
          assert.equal(pool.closed.size,3);
        } finally {
          pool.processes.dispose();
        }
      }));
  });

  it("accepts a legacy response on exit and retries only an empty lost connection", async () => {
    const page = '<article class="lyx-live">after</article>';
    const old = Buffer.from(VALID_PAYLOAD);
    const pool = fakePool([old,frame(page),"disconnect",old],17);
    try {
      await pool.run(1);
      assert.equal((await pool.run(2)).html,page);
      assert.equal((await pool.run(3)).html,JSON.parse(VALID_PAYLOAD).html);
      assert.equal(pool.children.length,3);
      assert.deepEqual(pool.requests,["render-3"]);
    } finally {
      pool.processes.dispose();
    }
  });

  it("keeps one CLI across any mix of edits, path changes and executable replacements", async () => {
    const page = frame('<article class="lyx-live">current</article>');
    const seq = fc.array(fc.constantFrom("edit", "move", "switch", "replace", "close", "unrelated"), {minLength:2, maxLength:16});
    await fc.assert(fc.asyncProperty(seq, async events => {
      const dir = tempDir();
      const paths = [join(dir,"a"),join(dir,"b")];
      const root = join(tmpdir(),"root");
      const pool = fakePool(Array(events.length).fill(page), 100);
      try {
        paths.forEach(path => writeFileSync(path,"lq"));
        let file = "a.lyx", bin = 0, launches = 0;
        for (const [i, kind] of events.entries()) {
          if (kind === "move") file = file === "a.lyx" ? "b.lyx" : "a.lyx";
          if (kind === "switch") bin = 1 - bin;
          if (kind === "replace") writeFileSync(paths[bin], "lq" + "*".repeat(i+1));
          if (kind === "close") pool.processes.close(root);
          if (kind === "unrelated") pool.processes.close(dir);
          if (!i || (kind !== "edit" && kind !== "unrelated")) launches++;
          await pool.run(i+1,{},file,paths[bin]);
          assert.equal(pool.children.length,launches);
        }
        await new Promise<void>(done => setImmediate(done));
        assert.equal(pool.children.length - pool.closed.size,1);
      } finally {
        pool.processes.dispose();
        rmSync(dir,{recursive:true,force:true});
      }
    }), {numRuns:50});
  });

  it("retires an idle process when the executable changes or the save burst ends",async () => {
    const dir = tempDir(), exe = join(dir,"test-lq");
    const first = frame('<article class="lyx-live">changed</article>');
    const pool = fakePool([first,first],13,30);
    try {
      writeFileSync(exe, "first");
      await pool.run(1,{},"book.lyx",exe);
      writeFileSync(exe,"replaced");
      await pool.run(2,{},"book.lyx",exe);
      assert.equal(pool.children.length,2);
      await new Promise(done=>setTimeout(done,75));
      assert.equal(pool.closed.size,2);
    } finally {
      pool.processes.dispose();
      rmSync(dir,{recursive:true,force:true});
    }
  });

  it("keeps the save deadline on a stalled refresh and retires the writer before rejecting", async () => {
    const page = frame('<article class="lyx-live">saved</article>');
    const pool = fakePool([page,"hang"],32);
    try {
      await pool.run(1);
      await assert.rejects(pool.run(2,{},"book.lyx",process.execPath,100),isAdapterError("TIMEOUT"));
      assert.equal(pool.closed.size,1);
      assert.equal(pool.children.length,1);
      assert.deepEqual(pool.requests,["render-2"]);
    } finally {
      pool.processes.dispose();
    }
  });

  it("rejects late failures, truncation, excess bytes and cancellation of an active refresh", async () => {
    const page = frame('<article class="lyx-live">saved\0尾</article>');
    await fc.assert(fc.asyncProperty(fc.constantFrom("abort","missing","stdout","invalid","error","extra"),
      fc.integer({min:1,max:42}), async (mode,cut) => {
        const abort = new AbortController();
        const reply = mode === "abort" ? "hang" : mode === "missing" ? page.subarray(0,-1)
          : mode === "invalid" ? Buffer.concat([page.subarray(0, -cut-3),Buffer.from([255])])
          : mode === "extra" ? Buffer.concat([page, Buffer.from("x")])
          : mode === "error" ? Buffer.from(JSON.stringify({code:"PARSE_ERROR",message:"bad source"})) : page;
        const pool = fakePool([page,reply],mode === "extra" ? page.length+1 : cut);
        try {
          await pool.run(1);
          const pending = pool.run(2,{
            signal:abort.signal,
            maxStdoutBytes: mode === "stdout" ? page.length-2 : 65536,
          });
          if (mode === "abort") {
            const deadline = performance.now() + 1500;
            while (!pool.requests.length && performance.now() < deadline) {
              await new Promise<void>(done=>setImmediate(done));
            }
            abort.abort();
            assert.deepEqual(pool.requests,["render-2"]);
          }
          await assert.rejects(pending,mode === "abort" ? isAdapterError("CANCELLED")
            : mode === "stdout" ? isAdapterError("OUTPUT_LIMIT")
            : mode === "error" ? isAdapterError("PARSE_ERROR")
            : (e:unknown) => e instanceof AdapterError);
          assert.equal(pool.children.length,1);
          await new Promise<void>(done=>setImmediate(done));
          assert.equal(pool.closed.size,1);
        } finally {
          pool.processes.dispose();
        }
      }));
  });
});
