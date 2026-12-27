import { spawn, type ChildProcess } from "node:child_process";
import { basename, dirname } from "node:path";
import { COLUMN_FORMAT } from "./previewTokens";
import { AdapterError, indexRequest, parseLiveStdout, type LiveRender, type PreviousRender } from "./previewSession";

export const DEFAULT_MAX_STDOUT_BYTES = 16 * 1024 * 1024;
export const DEFAULT_MAX_STDERR_BYTES = 1024 * 1024;

/** Spawn hook used by tests to substitute a fake process (DL132 P1/P3). */
export type PreviewChild = ChildProcess & {
  stdout: NodeJS.ReadableStream;
  stderr: NodeJS.ReadableStream;
};

export type SpawnFn = (
  command: string,
  args: string[],
  options: { cwd: string; windowsHide: boolean; stdio: ["ignore", "pipe", "pipe"]; env?: NodeJS.ProcessEnv },
) => PreviewChild;

export interface RunOptions {
  signal?: AbortSignal;
  assetDir?: string;
  previousAssets?: string;
  previous?: PreviousRender;
  maxStdoutBytes?: number;
  maxStderrBytes?: number;
  spawnFn?: SpawnFn;
}

/**
 * Run `lq preview <file>` and resolve the parsed Preview render (DL132 P1/P3).
 * An aborted signal kills the child; stdout/stderr are byte-capped so a
 * misbehaving process cannot exhaust extension-host memory.
 */
export function runLivePreview(
  lqPath: string,
  filePath: string,
  timeoutMs: number,
  options: RunOptions = {},
): Promise<LiveRender> {
  const {
    signal, assetDir, previousAssets, previous,
    maxStdoutBytes = DEFAULT_MAX_STDOUT_BYTES,
    maxStderrBytes = DEFAULT_MAX_STDERR_BYTES,
    spawnFn = spawn,
  } = options;
  return new Promise((resolve, reject) => {
    const cancelled = () => new AdapterError("CANCELLED", "Preview superseded or panel closed.");
    if (signal?.aborted) {
      reject(cancelled());
      return;
    }
    let stdout = "";
    let html: string | undefined;
    let stderr = "";
    let stdoutBytes = 0;
    let stderrBytes = 0;
    let settled = false;
    let child: PreviewChild;
    const icons = new Map<string, string>();
    for (const {key, src} of previous?.icons ?? []) {
      if (key) icons.set(key, src);
      if (icons.size === 128) break;
    }
    try {
      child = spawnFn(lqPath, ["preview", filePath], {
        cwd: dirname(filePath),
        windowsHide: true,
        stdio: ["ignore", "pipe", "pipe"],
        ...(assetDir ? { env: {
          ...process.env,
          LQ_PREVIEW_ASSET_DIR: assetDir,
          LQ_PREVIEW_PREVIOUS_ASSETS: previousAssets ? basename(previousAssets) : "",
          LQ_PREVIEW_RASTER_CHECKS: previousAssets && previous?.rasterChecks || "",
          LQ_PREVIEW_FORMAT: COLUMN_FORMAT,
          LQ_PREVIEW_HTML: "raw-1",
          LQ_PREVIEW_INDEXES: indexRequest(previous),
          LQ_PREVIEW_ICONS: "keys-1:" + [...icons.keys()].join(""),
        } } : {}),
      });
    } catch (error) {
      reject(new AdapterError("MISSING_BINARY", missingBinaryMessage(lqPath, error)));
      return;
    }

    const timer = setTimeout(() => {
      child.kill();
      finish(new AdapterError(
        "TIMEOUT",
        `lq preview timed out after ${timeoutMs} ms. Increase lyx-preview.timeoutMs if the document is large.`,
      ));
    }, timeoutMs);

    const onAbort = (): void => {
      child.kill();
      finish(cancelled());
    };

    function cleanup(): void {
      clearTimeout(timer);
      signal?.removeEventListener("abort", onAbort);
    }

    function finish(error: Error): void {
      if (settled) return;
      settled = true;
      cleanup();
      stdout = "";
      html = undefined;
      const extra = stderr.trim();
      stderr = "";
      if (extra && !error.message.includes(extra.slice(0, 80))) {
        error.message = `${error.message} (${extra.slice(0, 200)})`;
      }
      // The caller can remove its asset directory once the child stops writing.
      if (assetDir) child.once("close", () => reject(error));
      else reject(error);
    }

    child.on("error", (error: Error) => {
      finish(new AdapterError("MISSING_BINARY", missingBinaryMessage(lqPath, error)));
    });
    child.stdout.setEncoding("utf8");
    child.stderr.setEncoding("utf8");
    child.stdout.on("data", (chunk: string) => {
      if (settled) return;
      stdoutBytes += Buffer.byteLength(chunk, "utf8");
      if (stdoutBytes > maxStdoutBytes) {
        child.kill();
        finish(new AdapterError(
          "OUTPUT_LIMIT",
          `lq preview stdout exceeded ${maxStdoutBytes} bytes. Preview stopped to protect memory. Try a smaller document.`,
        ));
        return;
      }
      // JSON cannot contain a literal NUL. Only the last NUL separates
      // the UTF-8 article from its metadata. Legacy output is all JSON.
      const cut = assetDir ? chunk.lastIndexOf("\0") : -1;
      if (cut < 0) {
        stdout += chunk;
      } else {
        html = (html === undefined ? "" : html + "\0") + stdout + chunk.slice(0, cut);
        stdout = chunk.slice(cut + 1);
      }
    });
    child.stderr.on("data", (chunk: string) => {
      if (settled) return;
      stderrBytes += Buffer.byteLength(chunk, "utf8");
      if (stderrBytes > maxStderrBytes) {
        child.kill();
        finish(new AdapterError(
          "OUTPUT_LIMIT",
          `lq preview stderr exceeded ${maxStderrBytes} bytes. Preview stopped to protect memory. Try a smaller document.`,
        ));
        return;
      }
      stderr += chunk;
    });
    child.on("close", () => {
      if (settled) return;
      settled = true;
      cleanup();
      const payload = stdout, article = html;
      // Release the wire text even if the process and listeners outlive close.
      stdout = stderr = "";
      html = undefined;
      try {
        resolve(parseLiveStdout(payload, article, { previous, sources: icons, remaining: maxStdoutBytes - stdoutBytes }));
      } catch (error) {
        reject(error instanceof Error ? error : new AdapterError("PROCESS_ERROR", String(error)));
      }
    });
    if (signal?.aborted) onAbort();
    else signal?.addEventListener("abort", onAbort, { once: true });
  });
}

function missingBinaryMessage(lqPath: string, error: unknown): string {
  const detail = error instanceof Error ? error.message : String(error);
  return `Could not start lq at '${lqPath}'. Check that file, or set lyx-preview.lqPath / lyx-preview.unmanagedLqPath. ${detail}`;
}
