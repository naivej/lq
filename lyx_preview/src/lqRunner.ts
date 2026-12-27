import { spawn, type ChildProcess } from "node:child_process";
import { basename, dirname } from "node:path";
import { StringDecoder } from "node:string_decoder";
import { PreviewPipe, processKey, type PreviewProcesses } from "./previewProcess";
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
  options: { cwd: string; windowsHide: boolean; stdio: ["ignore" | "pipe", "pipe", "pipe"]; env?: NodeJS.ProcessEnv },
) => ChildProcess;

export interface RunOptions {
  signal?: AbortSignal;
  assetDir?: string;
  previousAssets?: string;
  previous?: PreviousRender;
  maxStdoutBytes?: number;
  maxStderrBytes?: number;
  spawnFn?: SpawnFn;
  processes?: PreviewProcesses;
}

/** An aborted request kills its child. A completed page can leave an idle
 * reader for this document. Old lq versions still signal completion by exit. */
export async function runLivePreview(
  lqPath: string,
  filePath: string,
  timeoutMs: number,
  options: RunOptions = {},
): Promise<LiveRender> {
  const { processes, signal, assetDir, previousAssets, previous, spawnFn = spawn } = options;
  const start = performance.now();
  if (signal?.aborted) throw cancelled();
  const key = processes && assetDir ? await processKey(lqPath, filePath, assetDir) : undefined;
  if (signal?.aborted) throw cancelled();
  const icons = new Map<string, string>();
  for (const {key, src} of previous?.icons ?? []) {
    if (key) icons.set(key, src);
    if (icons.size === 128) break;
  }
  const offers = {
    previous: previousAssets ? basename(previousAssets) : "",
    checks: previousAssets && previous?.rasterChecks || "",
    indexes: indexRequest(previous),
    icons: "keys-1:" + [...icons.keys()].join(""),
  };
  const warm = key && processes?.take(key);
  let pipe: PreviewPipe;
  if (warm) {
    pipe = warm;
  } else {
    try {
      const child = spawnFn(lqPath, ["preview", filePath], {
        cwd: dirname(filePath),
        windowsHide: true,
        stdio: [key ? "pipe" : "ignore", "pipe", "pipe"],
        ...(assetDir ? { env: {
          ...process.env,
          LQ_PREVIEW_ASSET_DIR: assetDir,
          LQ_PREVIEW_PREVIOUS_ASSETS: offers.previous,
          LQ_PREVIEW_RASTER_CHECKS: offers.checks,
          LQ_PREVIEW_FORMAT: COLUMN_FORMAT,
          LQ_PREVIEW_HTML: "raw-1",
          LQ_PREVIEW_DOM: "owners-1",
          LQ_PREVIEW_INDEXES: offers.indexes,
          LQ_PREVIEW_ICONS: offers.icons,
          LQ_PREVIEW_SESSION: key ? "frames-1" : "",
        } } : {}),
      });
      pipe = new PreviewPipe(child);
    } catch (error) {
      throw new AdapterError("MISSING_BINARY", missingBinaryMessage(lqPath, error));
    }
  }

  const retry = Symbol("disconnected");
  const result = await new Promise<LiveRender | typeof retry>((resolve, reject) => {
    const {maxStdoutBytes = DEFAULT_MAX_STDOUT_BYTES, maxStderrBytes = DEFAULT_MAX_STDERR_BYTES} = options;
    const decoder = new StringDecoder("utf8");
    const diagnostic = new StringDecoder("utf8");
    let stdout = "", stderr = "";
    let html: string | undefined;
    let stdoutBytes = 0, stderrBytes = 0;
    let failure: Error | undefined;
    const timer = setTimeout(() => fail(timeout(timeoutMs)), timeoutMs - (performance.now() - start));

    const onAbort = () => fail(cancelled());

    function cleanup(): void {
      clearTimeout(timer);
      signal?.removeEventListener("abort", onAbort);
      pipe.reader = undefined;
    }

    function fail(error: Error): void {
      if (failure) return;
      failure = error;
      const extra = stderr.trim();
      if (extra && !error.message.includes(extra.slice(0, 80))) {
        error.message = `${error.message} (${extra.slice(0, 200)})`;
      }
      stdout = stderr = "";
      html = undefined;
      pipe.stop();
      // Do not release the private asset directory until writes have stopped.
      if (!assetDir) {
        cleanup();
        reject(error);
      }
    }

    function finish(framed: boolean): void {
      if (!framed) {
        cleanup();
        if (failure) return reject(failure);
        if (warm && !stdoutBytes && !stderrBytes) return resolve(retry);
      }
      try {
        const render = parseLiveStdout(stdout + decoder.end(), html, {
          previous, sources: icons, remaining: maxStdoutBytes - stdoutBytes,
        });
        if ((warm && !framed) || (framed && html === undefined)) {
          throw incomplete();
        }
        if (framed && key) {
          cleanup();
          processes?.keep(key, pipe);
        }
        resolve(render);
      } catch (error) {
        const cause = error instanceof Error ? error : new AdapterError("PROCESS_ERROR", String(error));
        if (framed) fail(cause);
        else reject(cause);
      }
    }

    pipe.reader = {
      stdout(bytes) {
        if (failure) return;
        // UTF-8 cannot contain ff. The marker follows a complete page and is
        // separate from its byte budget, even if the pipe splits it off.
        const marker = key ? bytes.indexOf(255) : -1;
        if (marker >= 0 && marker !== bytes.length - 1) return fail(incomplete());
        stdoutBytes += marker < 0 ? bytes.length : marker;
        if (stdoutBytes > maxStdoutBytes) return fail(limit("stdout", maxStdoutBytes));
        const chunk = decoder.write(marker < 0 ? bytes : bytes.subarray(0, marker));
        // JSON cannot contain a literal NUL. Only the final NUL separates the
        // UTF-8 article from its metadata. Legacy output is all JSON.
        const cut = assetDir ? chunk.lastIndexOf("\0") : -1;
        if (cut < 0) {
          stdout += chunk;
        } else {
          html = (html === undefined ? "" : html + "\0") + stdout + chunk.slice(0, cut);
          stdout = chunk.slice(cut + 1);
        }
        if (marker >= 0) finish(true);
      },
      stderr(bytes) {
        if (failure) return;
        stderrBytes += bytes.length;
        if (stderrBytes > maxStderrBytes) return fail(limit("stderr", maxStderrBytes));
        stderr += diagnostic.write(bytes);
      },
      error(error) {
        fail(new AdapterError("MISSING_BINARY", missingBinaryMessage(lqPath, error)));
      },
      close() {
        finish(false);
      },
    };
    signal?.addEventListener("abort", onAbort, { once: true });
    if (signal?.aborted) onAbort();
    else if (warm && assetDir) {
      const request = { assets: basename(assetDir), offers };
      warm.refresh(request);
    }
  });
  if (result !== retry) return result;
  const remaining = timeoutMs - (performance.now() - start);
  if (remaining <= 0) throw timeout(timeoutMs);
  return runLivePreview(lqPath, filePath, remaining, { ...options, processes: undefined });
}

function cancelled(): AdapterError {
  return new AdapterError("CANCELLED", "Preview superseded or panel closed.");
}

function timeout(ms: number): AdapterError {
  return new AdapterError("TIMEOUT",
    `lq preview timed out after ${ms} ms. Increase lyx-preview.timeoutMs if the document is large.`);
}

function incomplete(): AdapterError {
  return new AdapterError("PROCESS_ERROR", "Incomplete Preview response. Reopen the preview to retry.");
}

function limit(stream: string, bytes: number): AdapterError {
  return new AdapterError("OUTPUT_LIMIT",
    `lq preview ${stream} exceeded ${bytes} bytes. Preview stopped to protect memory. Try a smaller document.`);
}

function missingBinaryMessage(lqPath: string, error: unknown): string {
  const detail = error instanceof Error ? error.message : String(error);
  return `Could not start lq at '${lqPath}'. Check that file, or set lyx-preview.lqPath / lyx-preview.unmanagedLqPath. ${detail}`;
}
