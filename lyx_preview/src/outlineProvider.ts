/** Outline + navigate cache shared by Preview and Explorer LyX Outline tree. */

import type { LiveChanges } from "./previewChanges";
import { fsPathKey } from "./fsPath";
import type { LiveNavigate, LiveOutlineEntry } from "./previewSession";
import { emptyNavigate } from "./previewSession";

interface CachedNav {
  outline: LiveOutlineEntry[];
  navigate: LiveNavigate;
  changes: LiveChanges;
}

const cacheByPath = new Map<string, CachedNav>();

/** Bound on the module-level outline cache (DL132 P7). */
const MAX_CACHE_ENTRIES = 32;

export function getCachedNavigation(filePath: string): CachedNav | undefined {
  const key = fsPathKey(filePath);
  const entry = cacheByPath.get(key);
  if (entry) {
    cacheByPath.delete(key);
    cacheByPath.set(key, entry);
  }
  return entry;
}

export function rememberOutline(
  filePath: string,
  outline: LiveOutlineEntry[],
  navigate?: LiveNavigate,
  changes?: LiveChanges,
): void {
  const key = fsPathKey(filePath);
  const prev = cacheByPath.get(key);
  cacheByPath.delete(key);
  cacheByPath.set(key, {
    outline,
    navigate: navigate ?? prev?.navigate ?? emptyNavigate(),
    changes: changes ?? prev?.changes ?? [],
  });
  while (cacheByPath.size > MAX_CACHE_ENTRIES) {
    const oldest = cacheByPath.keys().next().value;
    if (oldest === undefined) break;
    cacheByPath.delete(oldest);
  }
}

export function getCachedOutline(filePath: string): LiveOutlineEntry[] | undefined {
  return getCachedNavigation(filePath)?.outline;
}

export function getCachedNavigate(filePath: string): LiveNavigate | undefined {
  return getCachedNavigation(filePath)?.navigate;
}

export function getCachedChanges(filePath: string): LiveChanges | undefined {
  return getCachedNavigation(filePath)?.changes;
}

export function forgetOutline(filePath: string): void {
  cacheByPath.delete(fsPathKey(filePath));
}
