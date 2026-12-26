import type { LiveChanges } from "./previewChanges";

export type ChangeViewMode = "original" | "tracked" | "clean";

/** null follows all authors, including those introduced by a later save. */
export type AuthorFilter = string[] | null;

export function retainAuthors(filter: AuthorFilter, changes: LiveChanges): AuthorFilter {
  if (filter === null) return null;
  const available = Array.isArray(changes) ? new Set(changes.map(entry => entry.author)) : changes.groups;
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
