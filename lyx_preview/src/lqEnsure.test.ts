import fc from "fast-check";
import { brotliCompressSync } from "node:zlib";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { linkSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { describe, it } from "node:test";
import {
  UNSET_LQ_MESSAGE,
  expandUserPath,
  formatUnmanagedLqLoadedMessage,
  managedEnsureTarget,
  resolveLqBinary,
  sameExecutable,
} from "./lqResolve";
import { parseSha256Sums, ensureManagedLq, LqEnsureError, sha256File } from "./lqEnsure";
import { releaseAssetForPlatform, latestDownloadUrl } from "./lqPlatform";

describe("lqPlatform", () => {
  it("maps win/mac/linux x64 and arm64", () => {
    assert.equal(releaseAssetForPlatform("win32", "x64"), "lq_win64.exe");
    assert.equal(releaseAssetForPlatform("win32", "arm64"), "lq_win_arm64.exe");
    assert.equal(releaseAssetForPlatform("darwin", "x64"), "lq_mac64");
    assert.equal(releaseAssetForPlatform("darwin", "arm64"), "lq_mac_arm64");
    assert.equal(releaseAssetForPlatform("linux", "x64"), "lq_linux64");
    assert.equal(releaseAssetForPlatform("linux", "arm64"), "lq_linux_arm64");
    assert.equal(releaseAssetForPlatform("linux", "ia32"), undefined);
  });

  it("builds latest download URLs", () => {
    assert.equal(
      latestDownloadUrl("SHA256SUMS"),
      "https://github.com/naivej/lq/releases/latest/download/SHA256SUMS",
    );
  });
});

describe("lqResolve", () => {
  const sampleUnmanaged = "~/tools/local/lq";
  const sampleRel = "tools/local/lq";

  function withFakeHome(fn: (home: string) => void): void {
    const home = join(tmpdir(), `lq-home-${Date.now()}-${Math.random().toString(16).slice(2)}`);
    mkdirSync(home, { recursive: true });
    try {
      fn(home);
    } finally {
      rmSync(home, { recursive: true, force: true });
    }
  }

  it("package.json default for unmanagedLqPath is empty", () => {
    const pkg = JSON.parse(readFileSync(join(__dirname, "..", "package.json"), "utf8")) as {
      contributes: { configuration: { properties: Record<string, { default?: string }> } };
    };
    assert.equal(
      pkg.contributes.configuration.properties["lyx-preview.unmanagedLqPath"]?.default,
      "",
    );
  });

  it("unset copy names both path settings", () => {
    assert.match(UNSET_LQ_MESSAGE, /lyx-preview\.lqPath/);
    assert.match(UNSET_LQ_MESSAGE, /lyx-preview\.unmanagedLqPath/);
  });

  it("expands ~/ to home", () => {
    assert.equal(
      expandUserPath(sampleUnmanaged, "/home/u"),
      join("/home/u", sampleRel),
    );
    assert.equal(expandUserPath("~", "/home/u"), "/home/u");
    assert.equal(expandUserPath("/abs/lq", "/home/u"), "/abs/lq");
  });

  it("prefers unmanaged file over lqPath", () => {
    withFakeHome((home) => {
      const file = join(home, sampleRel);
      mkdirSync(join(file, ".."), { recursive: true });
      writeFileSync(file, "bin");
      const r = resolveLqBinary("C:/managed/lq.exe", sampleUnmanaged, { home });
      assert.equal(r.kind, "unmanaged");
      if (r.kind === "unmanaged") assert.equal(r.path, file);
    });
  });

  it("uses Windows .exe when unmanaged path has no suffix", () => {
    withFakeHome((home) => {
      const file = join(home, `${sampleRel}.exe`);
      mkdirSync(join(file, ".."), { recursive: true });
      writeFileSync(file, "bin");
      const r = resolveLqBinary("/managed", sampleUnmanaged, {
        home,
        platform: "win32",
      });
      assert.equal(r.kind, "unmanaged");
      if (r.kind === "unmanaged") assert.equal(r.path, file);
    });
  });

  it("does not add .exe on non-Windows", () => {
    withFakeHome((home) => {
      const file = join(home, `${sampleRel}.exe`);
      mkdirSync(join(file, ".."), { recursive: true });
      writeFileSync(file, "bin");
      const r = resolveLqBinary("/tmp/my-lq", sampleUnmanaged, {
        home,
        platform: "linux",
      });
      assert.deepEqual(r, { kind: "managed", path: "/tmp/my-lq" });
    });
  });

  it("skips empty unmanaged path", () => {
    withFakeHome((home) => {
      const file = join(home, sampleRel);
      mkdirSync(join(file, ".."), { recursive: true });
      writeFileSync(file, "bin");
      const r = resolveLqBinary("/tmp/my-lq", "", { home });
      assert.deepEqual(r, { kind: "managed", path: "/tmp/my-lq" });
    });
  });

  it("skips missing unmanaged file and uses lqPath", () => {
    withFakeHome((home) => {
      const r = resolveLqBinary("/tmp/my-lq", sampleUnmanaged, { home });
      assert.deepEqual(r, { kind: "managed", path: "/tmp/my-lq" });
    });
  });

  it("returns unset when unmanaged missing and lqPath empty", () => {
    withFakeHome((home) => {
      assert.deepEqual(resolveLqBinary("", sampleUnmanaged, { home }), { kind: "unset" });
      assert.deepEqual(resolveLqBinary(undefined, undefined, { home }), { kind: "unset" });
      assert.deepEqual(resolveLqBinary("", "", { home }), { kind: "unset" });
    });
  });

  it("managedEnsureTarget trims an absolute install path and ignores empty settings", () => {
    const target = join(tmpdir(), "managed tools", "lq");
    assert.equal(managedEnsureTarget(`  ${target}  `), target);
    assert.equal(managedEnsureTarget(""), undefined);
    assert.equal(managedEnsureTarget(undefined), undefined);
  });

  it("uses the same absolute path to install and run a managed lq", () => {
    withFakeHome(home => {
      assert.equal(managedEnsureTarget("~/tools/lq", home), join(home, "tools", "lq"));
      assert.deepEqual(resolveLqBinary("~/tools/lq", "", { home }), {
        kind: "managed",
        path: join(home, "tools", "lq"),
      });
      const relative = join("tools", "lq");
      assert.equal(managedEnsureTarget(relative), resolve(relative));
      assert.deepEqual(resolveLqBinary(relative, "", { home }), {
        kind: "managed",
        path: resolve(relative),
      });
    });
  });

  it("protects unmanaged executables under alternate paths and file links", () => {
    withFakeHome(home => {
      const local = join(home, "local-lq");
      const other = join(home, "other-lq");
      mkdirSync(join(home, "bin"));
      writeFileSync(local, "local build");
      writeFileSync(other, "separate build");
      linkSync(local, join(home, "linked-lq"));
      assert.equal(sameExecutable(home + "/bin/../local-lq", local), true);
      assert.equal(sameExecutable(join(home, "linked-lq"), local), true);
      assert.equal(sameExecutable(other, local), false);
      assert.equal(sameExecutable(join(home, "new-lq"), local), false);
    });
  });

  it("resolves configured paths by availability while keeping management independent", () => {
    fc.assert(fc.property(fc.constantFrom<NodeJS.Platform>("win32", "darwin", "linux"),
      fc.constantFrom("", "~", "~/tools", "~\\bin", "relative", "目录 x#%"), fc.boolean(), fc.boolean(),
      fc.boolean(), fc.boolean(), fc.constantFrom("", ".exe", ".EXE"), (platform, prefix, managed, unmanaged, direct, exe, ext) => {
        const home = resolve("fake home");
        const base = prefix === "~" ? home : prefix.startsWith("~") ? join(home, prefix.slice(2)) : resolve(prefix);
        const setting = unmanaged ? (prefix ? prefix + "/" : "") + "local" + ext : "   ";
        const path = join(base, "local" + ext);
        const target = managed ? join(home, "managed") : undefined;
        const available = (file: string) => (direct && file === path) || (exe && file === path + ".exe");
        const result = resolveLqBinary(managed ? " ~/managed " : "", " " + setting + " ", { home, platform, isFile: available });
        const local = unmanaged && (direct || (platform === "win32" && !ext && exe));
        assert.deepEqual(result, local ? { kind: "unmanaged", path: path + (direct ? "" : ".exe") } :
          target ? { kind: "managed", path: target } : { kind: "unset" });
        assert.equal(managedEnsureTarget(managed ? " ~/managed " : "", home), target);
      }));
  });

  it("recognizes hard links and dot segments independently of executable names and contents", () => {
    fc.assert(fc.property(fc.constantFrom("θ", "local debug", "用户", "100%#"), fc.integer({ min: 0, max: 9 }),
      fc.string(), (stem, layers, bytes) => withFakeHome(home => {
        const local = join(home, stem + ".exe");
        const alias = join(home, "alias.exe"), other = join(home, "copy.exe");
        mkdirSync(join(home, "sub"));
        writeFileSync(local, bytes);
        linkSync(local, alias);
        writeFileSync(other, bytes);
        const prefix = home + "/" + "sub/../".repeat(layers);
        assert.equal(sameExecutable(prefix + "alias.exe", local), true);
        assert.equal(sameExecutable(prefix + "copy.exe", local), false);
        assert.equal(sameExecutable(alias, local), true);
      })), { numRuns: 12 });
  });

  it("formats unmanaged-loaded toast with ~/ and without .exe", () => {
    assert.equal(
      formatUnmanagedLqLoadedMessage(
        "C:\\Users\\Shifu\\Github\\lq_dev\\lq\\target\\release\\lq.exe",
        "C:\\Users\\Shifu",
      ),
      "Using local lq at ~/Github/lq_dev/lq/target/release/lq",
    );
    assert.equal(
      formatUnmanagedLqLoadedMessage("/home/u/Github/lq_dev/lq/target/release/lq", "/home/u"),
      "Using local lq at ~/Github/lq_dev/lq/target/release/lq",
    );
    assert.equal(
      formatUnmanagedLqLoadedMessage("/opt/lq/lq", "/home/u"),
      "Using local lq at /opt/lq/lq",
    );
  });
});

describe("lqEnsure", () => {
  it("parses SHA256SUMS", () => {
    const map = parseSha256Sums(
      "aabbccddeeff00112233445566778899aabbccddeeff00112233445566778899  lq_linux64\n" +
        "# comment\n" +
        "11223344556677889900aabbccddeeff11223344556677889900aabbccddeeff *lq_win64.exe\n",
    );
    assert.equal(
      map.get("lq_linux64"),
      "aabbccddeeff00112233445566778899aabbccddeeff00112233445566778899",
    );
    assert.equal(
      map.get("lq_win64.exe"),
      "11223344556677889900aabbccddeeff11223344556677889900aabbccddeeff",
    );
  });

  it("publishes only verified downloads without buffering the response or replacing unrelated files", async () => {
    await fc.assert(fc.asyncProperty(fc.uint8Array({ minLength: 2, maxLength: 4000 }),
      fc.integer({ min: 1, max: 192 }), fc.constantFrom("valid", "invalid", "interrupted"),
      fc.boolean(), async (payload, size, outcome, caps) => {
        const dir = mkdtempSync(join(tmpdir(), "lq-stream-"));
        const managed = join(dir, "lq");
        const bytes = Buffer.from(payload);
        const hash = createHashHex(bytes);
        const expected = outcome === "invalid" ? createHashHex(Buffer.from("wrong hash input")) : hash;
        let buffered = false;
        writeFileSync(managed, "previous");
        writeFileSync(managed + ".old", "unrelated");
        try {
          const fetchFn = async (url: string) => {
            if (url.endsWith("SHA256SUMS")) return new Response("# checksums\r\n" +
              (caps ? expected.toUpperCase() + " *" : expected + "  ") + "lq_linux64\r\n");
            let at = 0;
            const response = new Response(new ReadableStream<Uint8Array>({
              pull(controller) {
                if (outcome === "interrupted" && at) return controller.error(new Error("connection closed"));
                if (at >= bytes.length) return controller.close();
                controller.enqueue(bytes.subarray(at, at + size));
                at += size;
              },
            }));
            const arrayBuffer = response.arrayBuffer.bind(response);
            response.arrayBuffer = () => { buffered = true; return arrayBuffer(); };
            return response;
          };
          const update = ensureManagedLq(managed, { fetchFn, platform: "linux", arch: "x64" });
          if (outcome === "valid") assert.equal((await update).updated, true);
          else await assert.rejects(update, (error: unknown) => error instanceof LqEnsureError &&
            error.code === (outcome === "interrupted" ? "NETWORK" : "HASH_MISMATCH"));
          assert.deepEqual(readFileSync(managed), outcome === "valid" ? bytes : Buffer.from("previous"));
          assert.equal(readFileSync(managed + ".old", "utf8"), "unrelated");
          assert.equal(buffered, false);
          assert.deepEqual(readdirSync(dir).sort(), ["lq", "lq.old"]);
        } finally {
          rmSync(dir, { recursive: true, force: true });
        }
      }), { numRuns: 24 });
  });

  it("verifies both compressed and installed bytes before replacing an existing CLI", async () => {
    await fc.assert(fc.asyncProperty(fc.uint8Array({ minLength:2, maxLength:4096 }),
      fc.integer({min:1,max:132}), fc.constantFrom("valid","interrupted","packed","raw","truncated","missing"),
      async (input, size, outcome) => {
        const dir = mkdtempSync(join(tmpdir(), "lq-packed-"));
        const target = join(dir,"lq");
        const data = Buffer.from(input);
        const original = Buffer.from("previous CLI");
        const other = createHashHex(Buffer.from("unrelated"));
        const packed = brotliCompressSync(data);
        const body = outcome === "truncated" ? packed.subarray(0,packed.length-1) : packed;
        const hash = outcome === "packed" ? other : createHashHex(body);
        const rawHash = outcome === "raw" ? other : createHashHex(data);
        const sums = hash + " *lq_linux64.br\r\n" +
          (outcome === "missing" ? "" : rawHash + "  lq_linux64\n");
        const requests: string[] = [];
        writeFileSync(target,original);
        try {
          const fetchFn = async (url: string) => {
            const file = url.split("/").at(-1)!;
            requests.push(file);
            if (file === "SHA256SUMS") return new Response(sums);
            let at = 0;
            return new Response(new ReadableStream<Uint8Array>({
              pull(controller) {
                if (outcome === "interrupted" && at) return controller.error(new Error("offline"));
                if (at >= body.length) return controller.close();
                controller.enqueue(body.subarray(at,at + size));
                at += size;
              },
            }));
          };
          const result = ensureManagedLq(target,{fetchFn, platform:"linux",arch:"x64"});
          if (outcome === "valid") assert.equal((await result).updated,true);
          else {
            const code = outcome === "missing" ? "MISSING_ASSET" :
              outcome === "interrupted" ? "NETWORK" : "HASH_MISMATCH";
            await assert.rejects(result,(e:unknown) => e instanceof LqEnsureError && e.code === code);
          }
          assert.deepEqual(requests,outcome === "missing" ? ["SHA256SUMS"] : ["SHA256SUMS","lq_linux64.br"]);
          assert.deepEqual(readFileSync(target),outcome === "valid" ? data : original);
          assert.deepEqual(readdirSync(dir),["lq"]);
        } finally { rmSync(dir,{recursive:true,force:true}); }
      }),{numRuns:36});
  });

  it("keeps a previous install offline only when fallback is allowed", async () => {
    await fc.assert(fc.asyncProperty(fc.boolean(), fc.boolean(), fc.string({ minLength: 1 }),
      async (present, allow, saved) => {
        const dir = mkdtempSync(join(tmpdir(), "lq-offline-"));
        const path = join(dir, "managed");
        try {
          if (present) writeFileSync(path, saved);
          const update = ensureManagedLq(path, {
            fetchFn: async () => { throw new Error("offline"); }, allowOfflineFallback: allow, platform: "darwin", arch: "arm64",
          });
          if (present && allow) assert.equal((await update).updated, false);
          else await assert.rejects(update, (err: unknown) => err instanceof LqEnsureError && err.code === "NETWORK");
          if (present) assert.equal(readFileSync(path, "utf8"), saved);
          else assert.deepEqual(readdirSync(dir), []);
        } finally {
          rmSync(dir, { recursive: true, force: true });
        }
      }), { numRuns: 12 });
  });

  it("never replaces a configured directory as if it were the managed file", async () => {
    const dir = mkdtempSync(join(tmpdir(), "lq-folder-"));
    const target = join(dir, "tools"), saved = join(target, "keep");
    mkdirSync(target);
    writeFileSync(saved, "existing files");
    const payload = Buffer.from("test download");
    try {
      await assert.rejects(ensureManagedLq(target, {
        platform: "linux", arch: "x64",
        fetchFn: async url => new Response(url.endsWith("SHA256SUMS")
          ? createHashHex(payload) + "  lq_linux64" : payload),
      }), (error: unknown) => error instanceof LqEnsureError && error.code === "NOT_WRITABLE");
      assert.deepEqual(readdirSync(dir), ["tools"]);
      assert.equal(readFileSync(saved, "utf8"), "existing files");
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("downloads when missing and verifies hash", async () => {
    const payload = Buffer.from("fake-lq-binary-bytes");
    const hash = createHashHex(payload);
    const dir = join(tmpdir(), `lq-ensure-${Date.now()}`);
    mkdirSync(dir, { recursive: true });
    const managed = join(dir, "lq");
    try {
      const fetchFn = async (url: string): Promise<Response> => {
        if (url.endsWith("SHA256SUMS")) {
          return new Response(`${hash}  lq_linux64\n`, { status: 200 });
        }
        if (url.endsWith("lq_linux64")) {
          return new Response(payload, { status: 200 });
        }
        return new Response("missing", { status: 404 });
      };
      const result = await ensureManagedLq(managed, {
        fetchFn,
        platform: "linux",
        arch: "x64",
      });
      assert.equal(result.updated, true);
      assert.equal(await sha256File(managed), hash);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("skips download when hash already matches", async () => {
    const payload = Buffer.from("already-there");
    const hash = createHashHex(payload);
    const dir = join(tmpdir(), `lq-ensure-skip-${Date.now()}`);
    mkdirSync(dir, { recursive: true });
    const managed = join(dir, "lq");
    writeFileSync(managed, payload);
    let fetches = 0;
    try {
      const fetchFn = async (url: string): Promise<Response> => {
        fetches++;
        if (url.endsWith("SHA256SUMS")) {
          return new Response(`${hash}  lq_linux64\n`, { status: 200 });
        }
        throw new Error(`unexpected fetch ${url}`);
      };
      const result = await ensureManagedLq(managed, {
        fetchFn,
        platform: "linux",
        arch: "x64",
      });
      assert.equal(result.updated, false);
      assert.equal(fetches, 1);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("rejects hash mismatch after download", async () => {
    const dir = join(tmpdir(), `lq-ensure-bad-${Date.now()}`);
    mkdirSync(dir, { recursive: true });
    const managed = join(dir, "lq");
    try {
      const fetchFn = async (url: string): Promise<Response> => {
        if (url.endsWith("SHA256SUMS")) {
          return new Response(
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa  lq_linux64\n",
            { status: 200 },
          );
        }
        return new Response(Buffer.from("wrong-bytes"), { status: 200 });
      };
      await assert.rejects(
        () =>
          ensureManagedLq(managed, {
            fetchFn,
            platform: "linux",
            arch: "x64",
          }),
        (err: unknown) =>
          err instanceof LqEnsureError &&
          err.code === "HASH_MISMATCH" &&
          /lyx-preview\.lqPath/.test(err.message) &&
          /unmanagedLqPath/.test(err.message),
      );
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("rejects SHA256SUMS with no platform asset and names a next step", async () => {
    const dir = join(tmpdir(), `lq-ensure-sums-${Date.now()}`);
    mkdirSync(dir, { recursive: true });
    const managed = join(dir, "lq");
    try {
      const fetchFn = async (url: string): Promise<Response> => {
        if (url.endsWith("SHA256SUMS")) {
          return new Response(
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa  other_asset\n",
            { status: 200 },
          );
        }
        throw new Error(`unexpected fetch ${url}`);
      };
      await assert.rejects(
        () =>
          ensureManagedLq(managed, {
            fetchFn,
            platform: "linux",
            arch: "x64",
          }),
        (err: unknown) =>
          err instanceof LqEnsureError &&
          err.code === "MISSING_ASSET" &&
          /SHA256SUMS/.test(err.message) &&
          /unmanagedLqPath/.test(err.message),
      );
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});

function createHashHex(data: Buffer): string {
  return createHash("sha256").update(data).digest("hex");
}

describe("Managed lq in the Preview host", () => {
  it("runs each managed check once without blocking an available local executable", async () => {
    const Module = require("node:module") as { _load(request: string, parent: unknown, isMain: boolean): unknown };
    const original = Module._load;
    const settings = { unmanagedLqPath: "", lqPath: "" };
    const checks: string[] = [];
    const fake = {
      workspace: { getConfiguration: () => ({ get: (key: keyof typeof settings) => settings[key] }) },
      ProgressLocation: { Notification: 1 },
      window: {
        showInformationMessage() {}, showErrorMessage() {},
        withProgress: (_: unknown, run: (progress: unknown) => unknown) => run({ report() {} }),
      },
    };
    let gate: Promise<void>;
    let client: typeof import("./lqClient");
    try {
      Module._load = (request, parent, isMain) => {
        if (request === "vscode") return fake;
        if (request === "./lqEnsure") return { LqEnsureError, ensureManagedLq: async (target: string) => {
          checks.push(target);
          await gate;
          return { updated: true };
        } };
        return original(request, parent, isMain);
      };
      client = require("./lqClient");
    } finally {
      Module._load = original;
    }
    await fc.assert(fc.asyncProperty(fc.integer({ min: 1, max: 6 }), fc.boolean(), async (repeats, localFirst) => {
      const dir = mkdtempSync(join(tmpdir(), "lq-settings-"));
      const local = join(dir, "local"), one = join(dir, "first"), two = join(dir, "second");
      writeFileSync(local, "developer build");
      checks.length = 0;
      let finish!: () => void;
      gate = new Promise(resolve => { finish = resolve; });
      const work: Promise<void>[] = [];
      try {
        settings.unmanagedLqPath = settings.lqPath = local;
        await client.ensureCompanionLq();
        assert.deepEqual(checks, []);
        let ready = 0;
        for (const unmanaged of [localFirst, !localFirst]) {
          settings.unmanagedLqPath = unmanaged ? local : "";
          settings.lqPath = one;
          assert.equal(client.discoverLqBinary(), unmanaged ? local : one);
          for (let i = 0; i < repeats; ++i) {
            work.push(client.ensureCompanionLq().then(() => { ready++; }));
          }
        }
        settings.unmanagedLqPath = "";
        settings.lqPath = two;
        work.push(client.ensureCompanionLq().then(() => { ready++; }));
        await new Promise<void>(resolve => setImmediate(resolve));
        assert.equal(ready, repeats);
        assert.deepEqual(checks, [one, two]);
        finish();
        await Promise.all(work);
        assert.equal(ready, 2 * repeats + 1);
        await client.ensureCompanionLq();
        assert.deepEqual(checks, [one, two]);
      } finally {
        finish();
        await Promise.allSettled(work);
        rmSync(dir, { recursive: true, force: true });
      }
    }), { numRuns: 10 });
  });
});
