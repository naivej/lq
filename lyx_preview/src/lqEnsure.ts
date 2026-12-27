import { createHash, randomUUID } from "node:crypto";
import { createReadStream, createWriteStream, type WriteStream } from "node:fs";
import { createBrotliDecompress } from "node:zlib";
import { pipeline } from "node:stream/promises";
import { chmod, mkdir, rename, rm, stat } from "node:fs/promises";
import { dirname, join } from "node:path";
import { latestDownloadUrl, releaseAssetForPlatform, type LqReleaseAsset } from "./lqPlatform";

export class LqEnsureError extends Error {
  constructor(
    message: string,
    readonly code:
      | "UNSUPPORTED_PLATFORM"
      | "NETWORK"
      | "HASH_MISMATCH"
      | "NOT_WRITABLE"
      | "MISSING_ASSET",
  ) {
    super(message);
    this.name = "LqEnsureError";
  }
}

export type FetchFn = (url: string) => Promise<Response>;

export type EnsureProgress = (message: string) => void;

export interface EnsureDeps {
  fetchFn?: FetchFn;
  platform?: NodeJS.Platform;
  arch?: string;
  onProgress?: EnsureProgress;
  /** When sums fetch fails and local file exists, keep local (default true). */
  allowOfflineFallback?: boolean;
}

/** Parse classic `SHA256SUMS` lines (`hash  name` or `hash *name`). */
export function parseSha256Sums(text: string): Map<string, string> {
  const map = new Map<string, string>();
  for (const line of text.split(/\r?\n/)) {
    const trimmed = line.trim();
    if (!trimmed || trimmed.startsWith("#")) continue;
    const m = /^([0-9a-fA-F]{64})\s+\*?(\S+)\s*$/.exec(trimmed);
    if (!m) continue;
    map.set(m[2], m[1].toLowerCase());
  }
  return map;
}

export function sha256File(path: string): Promise<string> {
  return new Promise((resolve, reject) => {
    const hash = createHash("sha256");
    const stream = createReadStream(path);
    stream.on("data", (chunk) => hash.update(chunk));
    stream.on("error", reject);
    stream.on("end", () => resolve(hash.digest("hex")));
  });
}

/** The pipeline consumes this iterable with backpressure, keeping only the active
 * network chunk in memory. A reader error is separate from a disk failure. */
async function* download(response: Response, hash: ReturnType<typeof createHash>) {
  if (!response.body) throw new LqEnsureError("The lq download was empty. Reopen the preview to retry.", "NETWORK");
  const reader = response.body.getReader();
  try {
    for (;;) {
      const { value, done } = await reader.read();
      if (done) return;
      hash.update(value);
      yield value;
    }
  } catch (error) {
    const detail = error instanceof Error ? error.message : String(error);
    throw new LqEnsureError(`Could not finish downloading lq: ${detail}. Reopen the preview to retry.`, "NETWORK");
  } finally {
    await reader.cancel().catch(() => undefined);
    reader.releaseLock();
  }
}

// Check the advertised transfer before decoding it. Only the raw binary
// with its own checksum may replace the managed CLI. Both writes stream
// to private files alongside the target so promotion stays atomic.
async function stage(path: string, write: (file: WriteStream) => Promise<void>): Promise<void> {
  const file = createWriteStream(path, { flags: "wx", mode: 0o600, highWaterMark: 512 * 1024 });
  // A response can fail before the asynchronous open completes. Wait for
  // close even on that path so cleanup cannot run before the file exists.
  const closed = new Promise<void>(resolve => file.once("close", resolve));
  try {
    await write(file);
  } finally {
    file.destroy();
    await closed;
  }
}

async function receive(response: Response, path: string, name: string, expected: string): Promise<void> {
  const hash = createHash("sha256");
  await stage(path, file => pipeline(download(response, hash), file));
  const got = hash.digest("hex");
  if (got !== expected) {
    throw new LqEnsureError(
      `Downloaded ${name} hash mismatch (expected ${expected}, got ${got}). Reopen the preview to retry, check that lyx-preview.lqPath is writable, or set lyx-preview.unmanagedLqPath to a binary you built.`,
      "HASH_MISMATCH",
    );
  }
}

async function unpack(path: string, tmp: string): Promise<void> {
  try {
    await stage(tmp, file => pipeline(createReadStream(path), createBrotliDecompress(), file));
  } catch (error) {
    if ((error as NodeJS.ErrnoException).syscall) throw error;
    throw new LqEnsureError(
      "Could not unpack the lq download. Reopen the preview to retry, or set lyx-preview.unmanagedLqPath to an existing binary.",
      "HASH_MISMATCH",
    );
  }
}

async function install(tmp: string, target: string): Promise<void> {
  try {
    await rename(tmp, target);
    return;
  } catch (error) {
    // On Windows, an executable in use may allow a move but not replacement.
    // Never move an existing directory or overwrite an unrelated .old file.
    if (process.platform !== "win32" || !(await stat(target)).isFile()) throw error;
  }
  const aside = tmp + ".old";
  await rename(target, aside);
  try {
    await rename(tmp, target);
  } catch (error) {
    try {
      await rename(aside, target);
    } catch {
      throw new LqEnsureError(`Could not restore lq. Move ${aside} back to ${target}, then reopen the preview to retry.`, "NOT_WRITABLE");
    }
    throw error;
  }
  await rm(aside, { force: true }).catch(() => undefined);
}

async function fetchOk(url: string, fetchFn: FetchFn): Promise<Response> {
  let res: Response;
  try {
    res = await fetchFn(url);
  } catch (error) {
    const detail = error instanceof Error ? error.message : String(error);
    throw new LqEnsureError(`Network error fetching ${url}: ${detail}`, "NETWORK");
  }
  if (!res.ok) {
    throw new LqEnsureError(`HTTP ${res.status} fetching ${url}`, res.status === 404 ? "MISSING_ASSET" : "NETWORK");
  }
  return res;
}

/**
 * Ensure the managed binary at `managedPath` matches the latest GitHub Release
 * asset for this platform (DL155). No-op when hashes already match.
 */
export async function ensureManagedLq(
  managedPath: string,
  deps: EnsureDeps = {},
): Promise<{ updated: boolean; asset: LqReleaseAsset }> {
  const fetchFn = deps.fetchFn ?? fetch;
  const asset = releaseAssetForPlatform(deps.platform, deps.arch);
  if (!asset) {
    throw new LqEnsureError(
      `Unsupported platform (${deps.platform ?? process.platform}/${deps.arch ?? process.arch}). Set lyx-preview.unmanagedLqPath to a binary you built and leave lyx-preview.lqPath empty.`,
      "UNSUPPORTED_PLATFORM",
    );
  }

  const sumsUrl = latestDownloadUrl("SHA256SUMS");

  let sumsText: string;
  try {
    deps.onProgress?.("Checking latest lq release…");
    const sumsRes = await fetchOk(sumsUrl, fetchFn);
    sumsText = await sumsRes.text();
  } catch (error) {
    if (deps.allowOfflineFallback !== false) {
      try {
        await sha256File(managedPath);
        deps.onProgress?.("Offline — using existing lq.");
        return { updated: false, asset };
      } catch {
        // missing local file
      }
    }
    throw error;
  }

  const sums = parseSha256Sums(sumsText);
  const expected = sums.get(asset);
  if (!expected) {
    throw new LqEnsureError(
      `SHA256SUMS has no entry for ${asset}. The GitHub release looks incomplete. Try later, or set lyx-preview.unmanagedLqPath to a binary you built.`,
      "MISSING_ASSET",
    );
  }

  try {
    const local = await sha256File(managedPath);
    if (local === expected) {
      return { updated: false, asset };
    }
  } catch {
    // missing — download
  }

  deps.onProgress?.("Updating lq…");
  const packed = sums.get(asset + ".br");
  const name = packed ? asset + ".br" : asset;
  const binRes = await fetchOk(latestDownloadUrl(name), fetchFn);
  const dir = dirname(managedPath);
  const tmp = join(dir, `.lq-download-${randomUUID()}.tmp`);
  try {
    await mkdir(dir, { recursive: true });
    if (packed) {
      await receive(binRes, tmp + ".br", name, packed);
      await unpack(tmp + ".br", tmp);
    } else {
      await receive(binRes, tmp, name, expected);
    }
    // Verify the bytes on disk before making the download executable or visible.
    if (await sha256File(tmp) !== expected) {
      throw new LqEnsureError(
        "Post-write hash mismatch. Reopen the preview to retry, check that lyx-preview.lqPath is writable, or set lyx-preview.unmanagedLqPath to a binary you built.",
        "HASH_MISMATCH",
      );
    }
    if (process.platform !== "win32") await chmod(tmp, 0o755);
    await install(tmp, managedPath);
  } catch (error) {
    if (error instanceof LqEnsureError) throw error;
    const detail = error instanceof Error ? error.message : String(error);
    throw new LqEnsureError(`Cannot write ${managedPath}: ${detail}. Check that lyx-preview.lqPath names a writable file.`, "NOT_WRITABLE");
  } finally {
    await rm(tmp, { force: true }).catch(() => undefined);
    if (packed) await rm(tmp + ".br", { force: true }).catch(() => undefined);
  }

  deps.onProgress?.("lq is ready to use.");
  return { updated: true, asset };
}
