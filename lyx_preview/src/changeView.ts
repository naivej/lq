import type { LiveChangeEntry } from "./previewSession";

export type ChangeViewMode = "original" | "tracked" | "clean";

/** null follows all authors, including those introduced by a later save. */
export type AuthorFilter = string[] | null;

export function changesByAuthor(changes: readonly LiveChangeEntry[]): Map<string, LiveChangeEntry[]> {
  const groups = new Map<string, LiveChangeEntry[]>();
  for (const entry of changes) {
    const group = groups.get(entry.author);
    if (group) group.push(entry);
    else groups.set(entry.author, [entry]);
  }
  return groups;
}

export function retainAuthors(filter: AuthorFilter, changes: readonly LiveChangeEntry[]): AuthorFilter {
  if (filter === null) return null;
  const available = new Set(changes.map(entry => entry.author));
  return [...new Set(filter)].filter(name => available.has(name));
}

export function parseAuthorFilterMessage(message: unknown): AuthorFilter | undefined {
  if (!message || typeof message !== "object" || !("type" in message) ||
      message.type !== "changeAuthors" || !("authors" in message)) return undefined;
  const authors = message.authors;
  if (authors === null) return null;
  if (Array.isArray(authors) && authors.every(name => typeof name === "string")) return authors;
  return undefined;
}

export function isChangeViewMode(value: unknown): value is ChangeViewMode {
  return value === "original" || value === "tracked" || value === "clean";
}

export function parseChangeViewMessage(message: unknown): ChangeViewMode | undefined {
  if (!message || typeof message !== "object") return undefined;
  const msg = message as { type?: unknown; mode?: unknown };
  return msg.type === "changeView" && isChangeViewMode(msg.mode) ? msg.mode : undefined;
}
