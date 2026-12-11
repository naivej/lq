import { realpathSync, statSync } from "node:fs";
import { homedir } from "node:os";
import { isAbsolute, join, resolve } from "node:path";
import { sameFsPath } from "./fsPath";

export type LqResolveResult =
  | { kind: "unmanaged"; path: string }
  | { kind: "managed"; path: string }
  | { kind: "unset" };

export type LqResolveDeps = {
  home?: string;
  platform?: NodeJS.Platform;
  isFile?: (path: string) => boolean;
};

export const UNSET_LQ_MESSAGE =
  "Set lyx-preview.lqPath to download lq, or lyx-preview.unmanagedLqPath to a local file.";

function defaultIsFile(path: string): boolean {
  const stat = statSync(path, { throwIfNoEntry: false });
  return stat?.isFile() ?? false;
}

/** Expand a leading `~/` or `~\\` to `home`. Other paths are unchanged. */
export function expandUserPath(input: string, home: string = homedir()): string {
  const trimmed = input.trim();
  if (trimmed === "~") return home;
  if (trimmed.startsWith("~/") || trimmed.startsWith("~\\")) {
    return join(home, trimmed.slice(2));
  }
  return trimmed;
}

function executablePath(setting: string, home?: string): string {
  const path = expandUserPath(setting, home);
  // The extension host checks/downloads the file, but lq runs in the document's directory.
  return isAbsolute(path) ? path : resolve(path);
}

/** Protect an unmanaged executable even when the managed setting names a filesystem alias. */
export function sameExecutable(managed: string, unmanaged: string): boolean {
  if (sameFsPath(managed, unmanaged)) return true;
  const target = statSync(managed, { bigint: true, throwIfNoEntry: false });
  if (!target) return false;
  const local = statSync(unmanaged, { bigint: true });
  if (target.ino && local.ino) return target.dev === local.dev && target.ino === local.ino;
  return sameFsPath(realpathSync.native(managed), realpathSync.native(unmanaged));
}

/**
 * Unmanaged spawn candidate (DL035): empty/missing → undefined.
 * Windows: if `path` is missing, try `path.exe` (unless already `.exe`).
 */
export function resolveUnmanagedFile(
  unmanagedSetting: string | undefined,
  deps: LqResolveDeps = {},
): string | undefined {
  const raw = unmanagedSetting?.trim();
  if (!raw) return undefined;
  const home = deps.home ?? homedir();
  const platform = deps.platform ?? process.platform;
  const isFile = deps.isFile ?? defaultIsFile;
  const expanded = executablePath(raw, home);
  if (isFile(expanded)) return expanded;
  if (platform === "win32" && !/\.exe$/i.test(expanded)) {
    const withExe = `${expanded}.exe`;
    if (isFile(withExe)) return withExe;
  }
  return undefined;
}

/**
 * Resolve which lq binary to spawn (DL035 / DL034):
 * 1. Unmanaged file if the setting is non-empty and the file exists
 * 2. Else `lqPath` setting if set
 * 3. Else unset — no PATH fallback
 *
 * Management of `lqPath` is independent: when the setting is non-empty,
 * the extension still hash-checks / downloads that file (DL034).
 */
export function resolveLqBinary(
  lqPathSetting: string | undefined,
  unmanagedSetting: string | undefined,
  deps: LqResolveDeps = {},
): LqResolveResult {
  const unmanaged = resolveUnmanagedFile(unmanagedSetting, deps);
  if (unmanaged) return { kind: "unmanaged", path: unmanaged };
  const configured = managedEnsureTarget(lqPathSetting, deps.home);
  if (configured) return { kind: "managed", path: configured };
  return { kind: "unset" };
}

/** Non-empty `lqPath` is the managed download target (even when spawn is unmanaged). */
export function managedEnsureTarget(lqPathSetting: string | undefined, home?: string): string | undefined {
  const configured = lqPathSetting?.trim();
  return configured ? executablePath(configured, home) : undefined;
}

/**
 * Home-relative display path for the unmanaged-loaded toast (strip `.exe`; use `~/…`).
 * Example: `Using local lq at ~/GitHub/lq_dev/lq/target/release/lq`
 */
export function formatUnmanagedLqLoadedMessage(
  absolutePath: string,
  home: string = homedir(),
): string {
  const normPath = absolutePath.replace(/\\/g, "/");
  const normHome = home.replace(/\\/g, "/").replace(/\/$/, "");
  let display = normPath;
  if (normPath.toLowerCase().startsWith(normHome.toLowerCase() + "/")) {
    display = `~/${normPath.slice(normHome.length + 1)}`;
  } else if (normPath.toLowerCase() === normHome.toLowerCase()) {
    display = "~";
  }
  display = display.replace(/\.exe$/i, "");
  return `Using local lq at ${display}`;
}
