/** Host-aware filesystem path compare for the LyX Preview extension. */

export function normalizeFsPath(p: string): string {
  // A backslash is part of the filename on Unix.
  return process.platform === "win32" ? p.replace(/\\/g, "/") : p;
}

/** Map key only. Keep the original case for display and calls to LyX. */
export function fsPathKey(p: string): string {
  const normalized = normalizeFsPath(p);
  return process.platform === "win32" ? normalized.toLowerCase() : normalized;
}

/** True when `a` and `b` name the same file path on this host. */
export function sameFsPath(a: string, b: string): boolean {
  return fsPathKey(a) === fsPathKey(b);
}
