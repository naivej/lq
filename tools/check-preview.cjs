// Integration check after cargo build --release and npm run compile in lyx_preview.
const { spawnSync } = require("node:child_process");
const fs = require("node:fs");
const path = require("node:path");
const assert = require("node:assert/strict");
const { createHash } = require("node:crypto");
const { COLUMN_FORMAT } = require("../lyx_preview/out/previewTokens.js");
const { parseLiveStdout } = require("../lyx_preview/out/previewSession.js");
const { locateOutline, buildNavigateRoots } = require("../lyx_preview/out/outlineNest.js");

// Generated markup escapes prose and uses quoted IDs. Every tree click
// should identify exactly one element, even on a page with repeated titles
// or a deletion showing the same counter as the next active figure.
function checkDestinations({html, tokens, outline, navigate}) {
  const counts = new Map();
  for (const [, id] of html.matchAll(/ id="([^"]+)"/g)) {
    counts.set(id, (counts.get(id) ?? 0) + 1);
  }
  const seen = new Set();
  function visit(rows) {
    for (const row of rows) {
      assert.equal(counts.get(row.id), 1, "missing or duplicate destination " + row.id);
      assert.ok(!seen.has(row.id), "shared navigation destination " + row.id);
      seen.add(row.id);
      if (row.children) visit(row.children);
    }
  }
  visit(outline);
  for (const rows of Object.values(navigate)) visit(rows);
  for (const row of outline) {
    const token = tokens.get(row.id);
    assert.ok(token, "missing heading token " + row.id);
    if (token.bundle.line !== undefined) assert.equal(row.line, token.bundle.line - 1, row.id);
  }
}

// The compact page keeps each toolbar image once, including when the
// same file is reached by a bare command or an alias.
function inlineIcons(html) {
  const table = /<template data-lq-icons>([^<]*)<\/template>/.exec(html);
  if (!table) return html;
  const images = table[1].split("\n");
  return html.replace(table[0], "").replace(/ data-lq-icon="(\d+)"/g, (_, index) => {
    const uri = images[index];
    assert.match(uri, /^data:image\/(?:png|svg\+xml);base64,[a-zA-Z0-9+/]+=*$/);
    return ' src="' + uri + '"';
  });
}

const root = path.resolve(__dirname, "../tests/fixtures");
const inputs = fs.readdirSync(root, { recursive: true }).filter(file => file.endsWith(".lyx"));
assert.ok(inputs.length, "no fixtures");
for (const binary of process.argv.slice(2)) {
  const cwd = fs.mkdtempSync(path.join(__dirname, "../target/live-"));
  const assets = path.join(cwd, "assets");
  try {
    fs.mkdirSync(assets);
    fs.mkdirSync(path.join(cwd, ".lq"));
    fs.writeFileSync(path.join(cwd, ".lq/config.json"), JSON.stringify({ sourceLines: true }));
    const env = { ...process.env, HOME: cwd, USERPROFILE: cwd, LQ_PREVIEW_ASSET_DIR: assets };
    delete env.LQ_PREVIEW_ICONS;
    let rendered = 0, errors = 0, scanned = 0, indexed = 0, streamed = 0, reusedIcons = 0;
    for (const fixture of inputs) {
      const file = path.join(root, fixture);
      const run = (format, html = "", icons = {}) => spawnSync(path.resolve(binary), ["preview", file], {
        cwd, env: { ...env, LQ_PREVIEW_FORMAT: format, LQ_PREVIEW_HTML: html, ...icons }, encoding: "utf8",
        maxBuffer: 64 << 20, windowsHide: true, timeout: 60000,
      });
      const result = run(COLUMN_FORMAT);
      if (result.error) throw result.error;
      if (result.status !== 0) {
        const payload = JSON.parse(result.stdout);
        assert.equal(typeof payload.code, "string", file);
        assert.throws(() => parseLiveStdout(result.stdout), {code: payload.code === "PARSE_ERROR" ? "PARSE_ERROR" : "PROCESS_ERROR"});
        errors++;
        continue;
      }
      const data = fs.readFileSync(file);
      try {
        const render = parseLiveStdout(result.stdout);
        assert.equal(render.source.diskHash, createHash("sha256").update(data).digest("hex"));
        if (!Array.isArray(render.tokens)) {
          const raw = run(COLUMN_FORMAT, "raw-1");
          if (raw.error) throw raw.error;
          assert.equal(raw.status, 0, "Streamed Preview failed");
          const split = raw.stdout.lastIndexOf("\0");
          if (split >= 0) {
            const page = parseLiveStdout(raw.stdout.slice(split+1), raw.stdout.slice(0,split));
            assert.ok(render.html === page.html, "raw and JSON articles differ");
            assert.deepEqual({...page, html:""}, {...render, html:""});
            streamed++;
          }
          const standard = run("");
          if (standard.error) throw standard.error;
          const legacy = parseLiveStdout(standard.stdout);
          assert.ok(Array.isArray(legacy.tokens));
          assert.equal(render.tokens.length, legacy.tokens.length);
          legacy.tokens.forEach((row, index) => {
            assert.deepEqual(render.tokens.at(index), row);
            assert.deepEqual(render.tokens.get(row.id), row);
          });
          assert.equal(render.changes.length, legacy.changes.length);
          legacy.changes.forEach((entry, index) => {
            assert.deepEqual(render.changes.at(index), entry);
            if (!Array.isArray(render.changes)) assert.deepEqual(render.changes.get(entry.anchorId), entry);
          });
          if (render.html.includes("data-lq-icon")) {
            assert.ok(inlineIcons(render.html) === legacy.html, "icon expansion changed the page");
            const keys = new Map();
            for (let pass = 0; pass < 2; pass++) {
              const frame = run(COLUMN_FORMAT, "raw-1", {LQ_PREVIEW_ICONS:"keys-1:" + [...keys.keys()].join("")});
              assert.equal(frame.status,0);
              const at = frame.stdout.lastIndexOf("\0");
              if (at < 0) break; // Older CLI
              const metadata = frame.stdout.slice(at+1);
              const page = parseLiveStdout(metadata, frame.stdout.slice(0,at), {sources:keys, remaining:64<<20});
              if (!page.icons) break;
              const images = page.icons.map(row=>row.src).join("\n");
              const expanded = page.html.replace("</article>", () => "<template data-lq-icons>"+images+"</template></article>");
              assert.ok(expanded === render.html, "the streamed toolbar changed the page");
              const rows = JSON.parse(metadata).icons;
              assert.equal(rows.length,page.icons.length);
              for (const row of rows) {
                if (row.key && keys.has(row.key)) {
                  assert.equal(row.src,undefined);
                  reusedIcons++;
                }
              }
              for (const row of page.icons) {
                if (row.key && keys.size < 128) keys.set(row.key,row.src);
              }
            }
          }
          checkDestinations(render);
          indexed++;
        }
        const {outline, navigate} = locateOutline(render.outline, render.navigate, () => {
          scanned++;
          return data.toString("utf8").split(/\r?\n/);
        });
        buildNavigateRoots(outline, navigate, render.changes);
        rendered++;
      } catch (error) {
        throw new Error("Preview rejected " + file, {cause: error});
      }
    }
    console.log({binary, rendered, errors, scanned, indexed, streamed, reusedIcons});
    assert.ok(rendered > 0);
  } finally {
    fs.rmSync(cwd, { recursive: true, force: true, maxRetries: 3 });
  }
}
if (process.argv.length < 3) throw Error("Pass one or more lq executables.");
