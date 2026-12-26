/** Called by vscode:prepublish after type checking. Webview content
 * runs in Chromium under its own CSP, separately from the Node host. */
import { build, transformSync } from "esbuild";
import { script, style } from "./webviewAssets";

const target = "chrome120";
export const packed = {
  script: transformSync(script, { loader: "js", target, minify: true }).code,
  // Keep authored values (e.g. font-weight: normal) for the cascade checks.
  style: transformSync(style, { loader: "css", target, minifyWhitespace: true }).code,
};

if (require.main === module) {
  void build({
    entryPoints: ["src/extension.ts"],
    bundle: true,
    minify: true,
    platform: "node",
    target: "node20",
    external: ["vscode"],
    outfile: "out/extension.js",
    plugins: [{
      name: "webview",
      setup(builder) {
        builder.onLoad({ filter: /[/\\]webviewAssets\.ts$/ }, () => ({
          contents: JSON.stringify(packed),
          loader: "json",
        }));
      },
    }],
  }).catch(() => { process.exitCode = 1; });
}
