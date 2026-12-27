import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { tmpdir } from "node:os";
import { ensureManagedLq, parseSha256Sums } from "./lqEnsure";
import fs from "node:fs";
import path from "node:path";
import { describe, it } from "node:test";
import ts from "typescript";
import fc from "fast-check";
import { latestDownloadUrl, releaseAssetForPlatform } from "./lqPlatform";

const EXT_ROOT = path.resolve(__dirname, "..");
const readJson = (file: string) => JSON.parse(fs.readFileSync(path.join(EXT_ROOT, file), "utf8"));
const { listFiles } = require("@vscode/vsce") as {
  listFiles(options: { cwd: string; dependencies: boolean }): Promise<string[]>;
};

describe("packaging and repo invariants", () => {
  it("VSCE ships the entry point and excludes tests, source maps and source files", async () => {
    const packageFiles = await listFiles({ cwd: EXT_ROOT, dependencies: false });
    const files = packageFiles.map((file) => file.replaceAll("\\", "/"));
    const pkg = readJson("package.json");
    assert.deepEqual(files.filter(file => file.endsWith(".js")), [pkg.main.replace(/^\.\//, "")]);
    const assets = new Set<string>([pkg.icon]);
    for (const { icon } of pkg.contributes.commands) {
      if (icon) { assets.add(icon.light); assets.add(icon.dark); }
    }
    for (const { configuration } of pkg.contributes.languages) {
      assets.add(configuration.replace(/^\.\//, ""));
    }
    for (const asset of assets) assert.ok(files.includes(asset), `VSCE omitted ${asset}`);
    assert.deepEqual(
      files.filter((file) => /(?:\.test\.js|\.map)$|^src\//.test(file)),
      [],
      "VSCE must exclude tests, source maps and source files",
    );
  });

  it("package.json has unique commandPalette entries and valid menu command references", () => {
    const pkg = readJson("package.json") as {
      contributes: {
        commands: Array<{ command: string }>;
        menus: Record<string, Array<{ command: string }>>;
      };
    };

    const declared = new Set(pkg.contributes.commands.map((c) => c.command));
    assert.equal(declared.size, pkg.contributes.commands.length, "duplicate contributes.commands");

    const palette = pkg.contributes.menus.commandPalette ?? [];
    const seenPalette = new Set<string>();
    for (const item of palette) {
      assert.ok(declared.has(item.command), `undeclared commandPalette command: ${item.command}`);
      assert.equal(
        seenPalette.has(item.command),
        false,
        `duplicate commandPalette entry: ${item.command}`
      );
      seenPalette.add(item.command);
    }

    for (const [menu, items] of Object.entries(pkg.contributes.menus)) {
      for (const item of items) {
        assert.ok(declared.has(item.command), `undeclared command in menus.${menu}: ${item.command}`);
      }
    }
  });

  it("selects the same LyX files for the language, workspace and custom editor", () => {
    const pkg = readJson("package.json");
    const lang = pkg.contributes.languages.find((item: { id: string }) => item.id === "lyx");
    const configFile = path.resolve(EXT_ROOT, lang.configuration);
    const { config, error } = ts.parseConfigFileTextToJson(configFile, fs.readFileSync(configFile, "utf8"));
    assert.ifError(error);
    assert.equal(config.comments.lineComment.comment, "#");
    const workspace = pkg.activationEvents
      .filter((event: string) => event.startsWith("workspaceContains:"))
      .map((event: string) => event.slice("workspaceContains:".length));
    assert.ok(!pkg.activationEvents.includes("onLanguage:lyx"));
    const editor = pkg.contributes.customEditors.find((item: { viewType: string }) => item.viewType === "lyxPreview.live");
    const component = fc.stringMatching(/^[a-zA-Z字α][a-zA-Z字α0-9_ #.()[\]-]{0,16}$/u);
    fc.assert(fc.property(fc.array(component, { maxLength: 5 }), component,
      fc.constantFrom(".lyx", ".lyx~", ".lyx.bak", ".tex", ".lyx.gz"),
      (folders, name, extension) => {
        const file = name + extension;
        const full = [...folders, file].join("/");
        const matches = extension === ".lyx";
        assert.equal(lang.extensions.includes(path.posix.extname(file)), matches);
        assert.equal(workspace.some((glob: string) => path.posix.matchesGlob(full, glob)), matches);
        assert.equal(editor.selector.some(({ filenamePattern }: { filenamePattern: string }) =>
          path.posix.matchesGlob(file, filenamePattern)), matches);
      }));
  });

  it("requests only published CLI assets with the correct operating system and architecture", () => {
    const workflow = fs.readFileSync(path.join(EXT_ROOT, "../.github/workflows/release.yml"), "utf8");
    const repository = readJson("package.json").repository.url.replace(/\.git$/, "");
    const targets = new Map([...workflow.matchAll(/target:\s*(\S+)\s+asset:\s*(\S+)\s+bin:\s*(\S+)/g)]
      .map(([, target, name, bin]) => [target, { name, bin }] as const));
    const os = { win32: "pc-windows-msvc", darwin: "apple-darwin", linux: "unknown-linux-gnu" };
    const cpus = { x64: "x86_64", arm64: "aarch64" };
    for (const platform of Object.values(os)) {
      for (const arch of Object.values(cpus)) assert.ok(targets.has(`${arch}-${platform}`));
    }
    fc.assert(fc.property(fc.constantFrom("win32", "linux", "darwin", "freebsd", "aix"),
      fc.oneof(fc.constantFrom("x64", "arm64", "ia32", "arm"), fc.string()),
      (platform, arch) => {
        const target = platform in os && Object.hasOwn(cpus, arch)
          ? targets.get(`${cpus[arch as keyof typeof cpus]}-${os[platform as keyof typeof os]}`)
          : undefined;
        const asset = releaseAssetForPlatform(platform, arch);
        assert.equal(asset, target?.name);
        if (!asset || !target) return;
        const url = new URL(latestDownloadUrl(asset));
        assert.equal(path.posix.basename(url.pathname), asset);
        assert.equal(path.posix.extname(asset), path.posix.extname(target.bin));
        assert.ok(url.href.startsWith(`${repository}/releases/latest/download/`));
      }));
  });

  it("round-trips the compressed release and keeps the six standalone assets intact", async () => {
    const workflow = fs.readFileSync(path.join(EXT_ROOT, "../.github/workflows/release.yml"), "utf8");
    const names = Array.from(workflow.matchAll(/^\s+asset:\s+(\S+)$/gm), m => m[1]);
    assert.equal(names.length, 6);
    const command = workflow.match(/node \.\.\/tools\/prepare-release\.cjs ([^\r\n]+)/);
    assert.deepEqual(command?.[1].trim().split(/\s+/), names);
    assert.match(workflow, /release\/\*\.br\b/);
    const { prepareRelease } = require("../../tools/prepare-release.cjs") as {
      prepareRelease(dir: string, names: string[]): void;
    };
    await fc.assert(fc.asyncProperty(fc.uint8Array({minLength:1, maxLength:200}), fc.integer({min:2, max:100}),
      async (seed, repeat) => {
        const dir = fs.mkdtempSync(path.join(tmpdir(),"lq-assets-"));
        try {
          for (const name of names) {
            const raw = Buffer.concat([Buffer.from(name),...Array<Uint8Array>(repeat).fill(seed)]);
            fs.writeFileSync(path.join(dir,name),raw);
          }
          prepareRelease(dir,names);
          const read = (file: string) => fs.readFileSync(path.join(dir,file));
          const sums = parseSha256Sums(read("SHA256SUMS").toString());
          assert.equal(sums.size, 2*names.length);
          for (const platform of ["linux","win32","darwin"] as const) {
            for (const arch of ["x64","arm64"]) {
              const name = releaseAssetForPlatform(platform,arch)!;
              const raw = read(name);
              assert.deepEqual(raw,Buffer.concat([Buffer.from(name),...Array<Uint8Array>(repeat).fill(seed)]));
              for (const file of [name,name+".br"]) {
                assert.equal(sums.get(file),createHash("sha256").update(read(file)).digest("hex"));
              }
              const requested: string[] = [];
              const fetchFn = async (url: string) => {
                const key = path.posix.basename(url);
                requested.push(key);
                return new Response(read(key));
              };
              const target = path.join(dir,"managed");
              const deps = {platform,arch,fetchFn};
              assert.deepEqual(await ensureManagedLq(target,deps),{asset:name,updated:true});
              assert.deepEqual(read("managed"),raw);
              assert.equal((await ensureManagedLq(target,deps)).updated,false);
              assert.deepEqual(requested,["SHA256SUMS",name+".br","SHA256SUMS"]);
            }
          }
        } finally { fs.rmSync(dir,{recursive:true,force:true}); }
      }), {numRuns:4});
  });

  it("keeps version metadata aligned with the lockfile", () => {
    const pkg = readJson("package.json");
    const lock = readJson("package-lock.json");
    assert.equal(lock.version, pkg.version);
    assert.equal(lock.packages[""].version, pkg.version);
  });

  it("sameFsPath and normalizeFsPath are defined only in src/fsPath.ts", () => {
    const srcDir = path.join(EXT_ROOT, "src");
    for (const entry of fs.readdirSync(srcDir)) {
      if (!entry.endsWith(".ts") || entry === "fsPath.ts") continue;
      const body = fs.readFileSync(path.join(srcDir, entry), "utf8");
      assert.equal(
        /function\s+(sameFsPath|normalizeFsPath)\b/.test(body),
        false,
        `${entry} redefines path helper (import from ./fsPath instead)`
      );
    }
  });

  it("Preview tests use fixtures or mocks at the LyX process boundary", () => {
    const src = path.join(EXT_ROOT, "src");
    const launchers = new Set(["spawn", "spawnSync", "exec", "execSync", "execFile", "execFileSync"]);
    const lyxExecutable = /(?:^|[\\/])(?:tex2)?lyx(?:\.exe)?(?:$|\s)/i;
    for (const file of fs.readdirSync(src, { recursive: true, encoding: "utf8" })) {
      if (!file.endsWith(".test.ts")) continue;
      const source = ts.createSourceFile(
        file, fs.readFileSync(path.join(src, file), "utf8"), ts.ScriptTarget.Latest,
      );
      const visit = (node: ts.Node): void => {
        if (ts.isCallExpression(node)) {
          const callee = node.expression;
          const name = ts.isIdentifier(callee) ? callee.text
            : ts.isPropertyAccessExpression(callee) ? callee.name.text : "";
          const [program] = node.arguments;
          if (launchers.has(name) && program && ts.isStringLiteralLike(program)) {
            assert.equal(
              lyxExecutable.test(program.text.trim().replace(/^["']|["']/g, "")),
              false,
              `${file} launches LyX directly (inject a fake launcher or use a fixture)`,
            );
          }
        }
        ts.forEachChild(node, visit);
      };
      visit(source);
    }
  });
});
