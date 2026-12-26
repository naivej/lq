import fc from "fast-check";
import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { fsPathKey, normalizeFsPath, sameFsPath } from "./fsPath";

describe("fsPath", () => {
  it("normalizeFsPath unifies backslashes", () => {
    assert.equal(normalizeFsPath("C:\\Docs\\A.lyx"), "C:/Docs/A.lyx");
    assert.equal(normalizeFsPath("/tmp/a.lyx"), "/tmp/a.lyx");
  });

  it("sameFsPath folds case only on Windows", () => {
    if (process.platform === "win32") {
      assert.equal(sameFsPath("C:/Docs/A.LYX", "c:/docs/a.lyx"), true);
    } else {
      assert.equal(sameFsPath("/tmp/A.lyx", "/tmp/a.lyx"), false);
      assert.equal(sameFsPath("/tmp/A.lyx", "/tmp/A.lyx"), true);
    }
  });
});

it("uses the same identity for lookups, equality and mixed path separators", () => {
  fc.assert(fc.property(fc.array(fc.stringMatching(/^[a-zA-Z0-9ÀÉé. -]{1,14}$/), {minLength: 1,maxLength: 8}), parts => {
    const unix = "/" + parts.join("/") + ".lyx";
    const win = unix.replaceAll("/", "\\");
    assert.equal(fsPathKey(win), fsPathKey(unix));
    assert.equal(normalizeFsPath(win), unix);
    assert.ok(sameFsPath(unix, win));
    assert.equal(sameFsPath(win, unix.toUpperCase()), process.platform === "win32");
    assert.equal(sameFsPath(unix, unix + "2"), false);
    assert.equal(fsPathKey(fsPathKey(win)), fsPathKey(win));
  }));
});
