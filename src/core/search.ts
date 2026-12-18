/**
 * Cross-cutting search (SPEC §2.1): Japanese name, English name, alias, symbol, path,
 * HTTP path and topic. The index is in memory and rebuilt when data changes, so a query
 * is a linear scan over folded strings (well under the 300 ms p95 target at 100k LOC).
 */
import type { Workspace } from "./workspace.ts";
import { foldForSearch } from "./util.ts";

export type SearchType = "concept" | "symbol" | "http" | "event" | "repo" | "file";

export interface SearchHit {
  type: SearchType;
  id: string;
  title: string;
  subtitle: string;
  kind: string;
  status: string | null;
  context: string | null;
  repoId: string | null;
  repoName: string | null;
  path: string | null;
  line: number | null;
  commit: string | null;
  matched: string;
  score: number;
}

interface Entry {
  hit: Omit<SearchHit, "score" | "matched">;
  terms: { text: string; folded: string; weight: number }[];
}

export class SearchIndex {
  private entries: Entry[] = [];
  private builtFor = -1;
  private ws: Workspace;
  constructor(ws: Workspace) {
    this.ws = ws;
  }

  private build() {
    if (this.builtFor === this.ws.dataVersion) return;
    const ws = this.ws;
    const entries: Entry[] = [];
    const repos = new Map(ws.listRepos().map((r) => [r.id, r]));
    const concepts = ws.concepts();
    const byId = new Map(concepts.map((c) => [c.id, c]));
    const term = (text: string, weight: number) => ({ text, folded: foldForSearch(text), weight });

    for (const c of concepts) {
      const ctx = c.contextId ? byId.get(c.contextId)?.name ?? null : null;
      entries.push({
        hit: { type: "concept", id: c.id, title: c.name, subtitle: c.definition, kind: c.kind, status: c.status, context: ctx, repoId: null, repoName: null, path: null, line: null, commit: null },
        terms: [term(c.name, 1), ...c.aliases.map((a) => term(a, 0.92)), ...(c.definition ? [term(c.definition, 0.4)] : [])],
      });
    }
    const facts = ws.loadFacts();
    for (const s of facts.symbols) {
      if (s.kind === "module") continue;
      const repo = repos.get(s.repoId);
      entries.push({
        hit: { type: "symbol", id: s.id, title: s.qualifiedName, subtitle: `${s.path}:${s.startLine}`, kind: s.kind, status: null, context: null, repoId: s.repoId, repoName: repo?.name ?? null, path: s.path, line: s.startLine, commit: s.commit },
        terms: [term(s.name, 0.85), term(s.qualifiedName, 0.8), ...(s.doc ? [term(s.doc, 0.3)] : [])],
      });
    }
    const seenOps = new Set<string>();
    for (const e of facts.endpoints) {
      if (!e.key) continue;
      const isHttp = e.kind.startsWith("http");
      const repo = repos.get(e.repoId);
      const occ = e.occurrences[0];
      const k = `${e.id}`;
      if (seenOps.has(k)) continue;
      seenOps.add(k);
      const label = isHttp ? (e.kind === "http-serve" ? "serves" : "requests") : e.kind === "event-publish" ? "publishes" : "subscribes";
      entries.push({
        hit: {
          type: isHttp ? "http" : "event",
          id: e.id,
          title: isHttp ? e.key : e.topic ?? e.key,
          subtitle: `${label} · ${occ?.path ?? ""}:${occ?.line ?? ""}`,
          kind: e.kind,
          status: e.status,
          context: null,
          repoId: e.repoId,
          repoName: repo?.name ?? null,
          path: occ?.path ?? null,
          line: occ?.line ?? null,
          commit: occ?.commit ?? null,
        },
        terms: [term(e.key, 0.85), ...(e.url ? [term(e.url, 0.6)] : []), ...(e.httpPath ? [term(e.httpPath, 0.8)] : [])],
      });
    }
    for (const r of repos.values()) {
      entries.push({
        hit: { type: "repo", id: r.id, title: r.name, subtitle: r.path, kind: "Repository", status: r.status, context: null, repoId: r.id, repoName: r.name, path: null, line: null, commit: r.publishedCommit },
        terms: [term(r.name, 0.9)],
      });
      for (const f of ws.files(r.id)) {
        entries.push({
          hit: { type: "file", id: `${r.id}:${f.path}`, title: f.path, subtitle: r.name, kind: "File", status: null, context: null, repoId: r.id, repoName: r.name, path: f.path, line: 1, commit: r.publishedCommit },
          terms: [term(f.path, 0.5)],
        });
      }
    }
    this.entries = entries;
    this.builtFor = ws.dataVersion;
  }

  search(query: string, opts: { limit?: number; types?: SearchType[]; repoIds?: string[] } = {}): SearchHit[] {
    this.build();
    const q = foldForSearch(query).trim();
    if (!q) return [];
    const tokens = q.split(/\s+/).filter(Boolean);
    const compact = q.replace(/\s+/g, "");
    const out: SearchHit[] = [];
    for (const e of this.entries) {
      if (opts.types && !opts.types.includes(e.hit.type)) continue;
      if (opts.repoIds?.length && e.hit.repoId && !opts.repoIds.includes(e.hit.repoId)) continue;
      let best = 0;
      let matched = "";
      for (const t of e.terms) {
        const f = t.folded;
        const fc = f.replace(/\s+/g, "");
        let s = 0;
        if (f === q || fc === compact) s = 100;
        else if (f.startsWith(q) || fc.startsWith(compact)) s = 75;
        else if (f.includes(q) || fc.includes(compact)) s = 55;
        else if (tokens.length > 1 && tokens.every((tok) => f.includes(tok))) s = 45;
        s *= t.weight;
        if (s > best) {
          best = s;
          matched = t.text;
        }
      }
      if (best <= 0) continue;
      // Accepted knowledge first, rejected last.
      if (e.hit.status === "accepted") best += 8;
      if (e.hit.status === "rejected") best -= 30;
      if (e.hit.type === "concept") best += 4;
      out.push({ ...e.hit, matched, score: Math.round(best * 10) / 10 });
    }
    out.sort((a, b) => b.score - a.score || a.title.localeCompare(b.title));
    return out.slice(0, opts.limit ?? 50);
  }
}
