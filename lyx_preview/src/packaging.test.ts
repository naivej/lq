import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { describe, it } from "node:test";
import ts from "typescript";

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
