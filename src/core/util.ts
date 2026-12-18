import { createHash, randomUUID } from "node:crypto";

/** Short, stable content hash used for identities derived from code facts. */
export function hash(...parts: (string | number | null | undefined)[]): string {
  const h = createHash("sha1");
  for (const p of parts) {
    h.update(String(p ?? ""));
    h.update("\u0000");
  }
  return h.digest("hex").slice(0, 16);
}

export function uuid(): string {
  return randomUUID();
}

export function nowIso(): string {
  return new Date().toISOString();
}

/** Collapse whitespace so that re-indentation or line moves do not change a syntax hash. */
export function normalizeCode(text: string): string {
  return text.replace(/\s+/g, " ").replace(/\s*([(){}\[\],;:!.?&|=<>+*%^~-])\s*/g, "$1").trim();
}

/** Deterministic JSON (sorted keys) for hashing configuration. */
export function stableJson(value: unknown): string {
  return JSON.stringify(value, (_k, v) => {
    if (v && typeof v === "object" && !Array.isArray(v)) {
      return Object.fromEntries(Object.entries(v).sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0)));
    }
    return v;
  });
}

export function sortBy<T>(items: T[], ...keys: ((t: T) => string | number)[]): T[] {
  return [...items].sort((a, b) => {
    for (const k of keys) {
      const x = k(a);
      const y = k(b);
      if (x < y) return -1;
      if (x > y) return 1;
    }
    return 0;
  });
}

export function groupBy<T, K>(items: Iterable<T>, key: (t: T) => K): Map<K, T[]> {
  const m = new Map<K, T[]>();
  for (const it of items) {
    const k = key(it);
    const arr = m.get(k);
    if (arr) arr.push(it);
    else m.set(k, [it]);
  }
  return m;
}

export class OtoroError extends Error {
  readonly code: string;
  readonly details?: unknown;
  constructor(code: string, message: string, details?: unknown) {
    super(message);
    this.code = code;
    this.details = details;
  }
}

/** Fold text for search: NFKC, lowercase, katakana → hiragana, split camelCase/snake_case. */
export function foldForSearch(text: string): string {
  const spaced = text
    .replace(/([a-z0-9])([A-Z])/g, "$1 $2")
    .replace(/([A-Z]+)([A-Z][a-z])/g, "$1 $2")
    .replace(/[_\-./:]+/g, " ");
  return spaced
    .normalize("NFKC")
    .toLowerCase()
    .replace(/[\u30a1-\u30f6]/g, (c) => String.fromCharCode(c.charCodeAt(0) - 0x60));
}

export function yieldToEventLoop(): Promise<void> {
  return new Promise((resolve) => setImmediate(resolve));
}
