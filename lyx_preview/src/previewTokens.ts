/** Provenance when the owner lives in an included child `.lyx` (DL136). */
export interface LiveTokenVia {
  file: string;
  selector: string;
  /** One-based line of the Include in the saved parent file. */
  line?: number;
}

/** Read-first lq bundle: selector path. Not a mutation selector. */
export interface LiveTokenBundle {
  selector: string;
  /** One-based line in the saved target file. */
  line?: number;
  /** Edit-target file when different from the previewed master (included child). */
  file?: string;
  /** SHA-256 of `file` when `file` is set. */
  diskHash?: string;
  /** Master/parent Include that inlined this owner. */
  via?: LiveTokenVia;
}

/** One mapped Preview owner (HTML id/`data-ref` equals token id). */
export interface LiveToken {
  id: string;
  bundle: LiveTokenBundle;
}

export const COLUMN_FORMAT = "lyx-preview/columns-1";
export type LiveTokens = LiveToken[] | TokenIndex;

interface IncludeRange {
  start: number;
  end: number;
  file: string;
  diskHash: string;
  via: LiveTokenVia;
}

export interface TokenColumns {
  ids: string[];
  selectors: string[];
  lines?: (number | null)[];
  includes: IncludeRange[];
}

/** Keep the validated columns and reuse the uniqueness index for clicks.
 * A full token object is needed only for the owner being selected. */
export class TokenIndex {
  constructor(
    private readonly columns: TokenColumns,
    private readonly byId: Map<string, number>,
  ) {}

  get length(): number { return this.byId.size; }

  at(index: number): LiveToken | undefined {
    if (index < 0) index += this.length;
    if (index < 0 || index >= this.length) return undefined;
    const {ids, selectors, lines, includes} = this.columns;
    const bundle: LiveTokenBundle = {selector: selectors[index]};
    const line = lines?.[index];
    if (line != null) bundle.line = line;
    let lo = 0, hi = includes.length;
    while (lo < hi) {
      const mid = (lo + hi) >>> 1;
      const range = includes[mid];
      if (index < range.start) hi = mid;
      else if (index >= range.end) lo = mid + 1;
      else {
        bundle.file = range.file;
        bundle.diskHash = range.diskHash;
        bundle.via = range.via;
        break;
      }
    }
    return {id: ids[index], bundle};
  }

  get(id: string): LiveToken | undefined {
    const index = this.byId.get(id);
    return index === undefined ? undefined : this.at(index);
  }

  findSelector(selector: string, accepts: (token: LiveToken) => boolean): LiveToken | undefined {
    const { selectors } = this.columns;
    let index = selectors.indexOf(selector);
    while (index !== -1) {
      const candidate = this.at(index)!;
      if (accepts(candidate)) return candidate;
      index = selectors.indexOf(selector, index + 1);
    }
    return undefined;
  }
}

export function tokenById(tokens: LiveTokens, id: string): LiveToken | undefined {
  return Array.isArray(tokens) ? tokens.find(t => t.id === id) : tokens.get(id);
}
