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
  ids: (string | number)[];
  selectors: (string | number)[];
  lines?: (number | null)[];
  includes: IncludeRange[];
}

// Standard token and change IDs have disjoint sequences. Preserve the
// literal spelling of any other name, including leading zeroes.
function idNumber(id: string, count: number): number | undefined {
  const parts = /^(tok|change)-([1-9]\d*)$/.exec(id);
  if (!parts) return;
  const ordinal = Number(parts[2]);
  if (ordinal > count) return;
  return parts[1] === "tok" ? ordinal : -ordinal;
}

function ownerName(id: string | number): string {
  return typeof id === "string" ? id : id > 0 ? "tok-" + id : "change-" + -id;
}

const ordinal = /:nth-match\(([1-9]\d*)\)$/;

/** Column-coded IDs use positive numbers for tok-N and negative for
 * change-N. A selector zero reuses the last literal. A positive number
 * replaces its final nth-match rank. Each item still occupies one slot,
 * so a malformed number cannot expand into a huge set of owners. */
export class TokenIndex {
  private readonly named = new Map<string, number>();
  private readonly numbered: Uint32Array;
  private readonly literals: Uint32Array;

  constructor(private readonly columns: TokenColumns, fail: (message: string) => never) {
    const {ids, selectors} = columns;
    this.numbered = new Uint32Array(2 * ids.length + 1);
    this.literals = new Uint32Array(ids.length);
    let last = -1;
    let ranked = false;
    for (let i = 0; i < ids.length; i++) {
      const id = ids[i];
      const number = typeof id === "string" ? idNumber(id, ids.length) : id;
      if (number !== undefined) {
        if (!Number.isInteger(number) || number === 0 || Math.abs(number) > ids.length) {
          fail("Invalid numeric token ID.");
        }
        const index = ids.length + number;
        if (this.numbered[index]) fail("token.id '" + ownerName(id) + "' is not unique.");
        this.numbered[index] = i + 1;
      } else if (typeof id === "string" && id) {
        if (this.named.has(id)) fail("token.id '" + id + "' is not unique.");
        this.named.set(id, i);
      } else fail("token.id must be a non-empty string or a valid ordinal.");

      const selector = selectors[i];
      if (typeof selector === "string" && selector) {
        last = i;
        ranked = ordinal.test(selector);
      } else if (!Number.isInteger(selector) || typeof selector !== "number" ||
          last < 0 || selector < 0 || selector > 0xffff_ffff || (selector && !ranked)) {
        fail("Invalid token selector or nth-match rank.");
      }
      this.literals[i] = last;
    }
  }

  get length(): number { return this.columns.ids.length; }

  private selector(index: number): string {
    const {selectors} = this.columns;
    const entry = selectors[index];
    if (typeof entry === "string") return entry;
    const literal = selectors[this.literals[index]] as string;
    if (!entry) return literal;
    return literal.slice(0, literal.lastIndexOf("(") + 1) + entry + ")";
  }

  at(index: number): LiveToken | undefined {
    if (index < 0) index += this.length;
    if (index < 0 || index >= this.length) return undefined;
    const {ids, lines, includes} = this.columns;
    const bundle: LiveTokenBundle = {selector: this.selector(index)};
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
    return {id: ownerName(ids[index]), bundle};
  }

  get(id: string): LiveToken | undefined {
    const number = idNumber(id, this.length);
    if (number === undefined) {
      const index = this.named.get(id);
      return index === undefined ? undefined : this.at(index);
    }
    const slot = this.numbered[this.length + number];
    return slot ? this.at(slot - 1) : undefined;
  }

  findSelector(selector: string, accepts: (token: LiveToken) => boolean): LiveToken | undefined {
    const {selectors} = this.columns;
    const match = ordinal.exec(selector);
    const rank = match ? +match[1] : -1;
    const prefix = match && selector.slice(0, match.index);
    let literalMatches = false, prefixMatches = false;
    for (let i = 0; i < selectors.length; i++) {
      const value = selectors[i];
      if (typeof value === "string") {
        literalMatches = value === selector;
        prefixMatches = prefix !== null && value.lastIndexOf(":nth-match(") === prefix.length && value.startsWith(prefix);
      }
      const matches = typeof value === "number" && value !== 0
        ? value === rank && prefixMatches : literalMatches;
      if (matches) {
        const candidate = this.at(i)!;
        if (accepts(candidate)) return candidate;
      }
    }
    return undefined;
  }
}

export function tokenById(tokens: LiveTokens, id: string): LiveToken | undefined {
  return Array.isArray(tokens) ? tokens.find(t => t.id === id) : tokens.get(id);
}
