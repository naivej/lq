// Run in the staging directory with the six standalone CLI asset names.
// Keep those names stable for existing installers. Newer Preview builds
// discover compressed transfers through the same checksum manifest.
const { createHash } = require("node:crypto");
const { readFileSync, writeFileSync } = require("node:fs");
const { join } = require("node:path");
const { brotliCompressSync } = require("node:zlib");

function prepareRelease(dir, names) {
  if (names.length === 0) throw new Error("Pass the release binary names to prepare-release.cjs.");
  const binaries = [], archives = [];
  const line = (name, data) => createHash("sha256").update(data).digest("hex") + "  " + name + "\n";
  for (const name of names) {
    const raw = readFileSync(join(dir, name));
    if (!raw.length) throw new Error("Empty release binary " + name);
    const compressed = brotliCompressSync(raw);
    writeFileSync(join(dir, name + ".br"), compressed);
    binaries.push(line(name, raw));
    archives.push(line(name + ".br", compressed));
  }
  writeFileSync(join(dir, "SHA256SUMS"), binaries.concat(archives).join(""));
}

module.exports = { prepareRelease };
if (require.main === module) prepareRelease(process.cwd(), process.argv.slice(2));
