/**
 * Repository-level linking: turns per-file facts into symbols with stable IDs, a static
 * call graph, contract endpoints (HTTP / events) and guard clauses. Identity never uses
 * line numbers (SPEC §5.1), so moving code keeps every ID.
 */
import type { Endpoint, EndpointKind, Occurrence, Service, SymbolFact } from "../model.ts";
import { hash, sortBy } from "../util.ts";
import type { ExtractedSymbol, FileFacts, ValueRef } from "./extract.ts";

export const LINKER_VERSION = "link/3";

export interface LinkedSymbol extends SymbolFact {
  syntaxHash: string;
  docLines: [number, number] | null;
  members: string[] | null;
  readonlyMembers: number;
  paramTypes: string[];
  /** Role hints used when proposing concepts. */
  roles: string[];
}

export interface CallEdge {
  fromSymbolId: string;
  toSymbolId: string;
  path: string;
  line: number;
}

export interface GuardFact {
  id: string;
  repoId: string;
  symbolId: string;
  symbol: string;
  path: string;
  startLine: number;
  endLine: number;
  rejectWhen: string;
  throws: string;
  message: string | null;
  method: "guard-clause" | "assertion";
  syntaxHash: string;
  commit: string;
}

export interface UnresolvedRef {
  repoId: string;
  path: string;
  line: number;
  kind: string;
  detail: string;
  reason: string;
}

export interface LinkedRepo {
  symbols: LinkedSymbol[];
  calls: CallEdge[];
  endpoints: Endpoint[];
  guards: GuardFact[];
  unresolved: UnresolvedRef[];
}

export interface LinkInput {
  repoId: string;
  commit: string;
  services: Service[];
  files: { path: string; facts: FileFacts }[];
}

export function symbolId(repoId: string, path: string, kind: string, qualifiedName: string): string {
  return "sym_" + hash(repoId, path, kind, qualifiedName);
}

export function serviceFor(services: Service[], path: string): Service | null {
  let best: Service | null = null;
  for (const s of services) {
    const root = s.rootDir.replace(/^\.?\/+|\/+$/g, "");
    if (root === "" || path === root || path.startsWith(root + "/")) {
      if (!best || root.length > best.rootDir.replace(/^\.?\/+|\/+$/g, "").length) best = s;
    }
  }
  return best;
}

/** Normalize an HTTP path for matching: drop query/fragment, path params become "{}". */
export function normalizeHttpPath(path: string): string {
  let p = path.split("#")[0].split("?")[0];
  if (!p.startsWith("/")) p = "/" + p;
  return p
    .split("/")
    .map((seg) => (/^:[\w$]+\??$/.test(seg) || /^\{[^}]*\}$/.test(seg) || /^\[[^\].]+\]$/.test(seg) ? "{}" : seg))
    .join("/");
}

export function parseUrl(value: string): { origin: string | null; path: string } | null {
  const m = /^(https?:\/\/[^/?#]+)(.*)$/i.exec(value);
  if (m) {
    if (m[1].includes("{}")) return null; // dynamic host
    const origin = m[1].toLowerCase();
    return { origin, path: m[2] || "/" };
  }
  if (value.startsWith("/")) return { origin: null, path: value };
  return null;
}

const NEXT_APP_ROUTE = /(^|\/)app\/(.*?)\/?route\.(ts|tsx|mts)$/;
const NEXT_PAGES_API = /(^|\/)pages\/(api\/.*?)(\/index)?\.(ts|tsx)$/;

function nextRoutePath(segments: string): string | null {
  const parts = segments
    .split("/")
    .filter((s) => s && !/^\(.*\)$/.test(s) && !s.startsWith("@"));
  if (parts.some((s) => s.startsWith("[..."))) return null;
  return "/" + parts.map((s) => (/^\[.+\]$/.test(s) ? "{}" : s)).join("/");
}

export function link(input: LinkInput): LinkedRepo {
  const { repoId, commit, services } = input;
  const out: LinkedRepo = { symbols: [], calls: [], endpoints: [], guards: [], unresolved: [] };
  const filesByPath = new Map(input.files.map((f) => [f.path, f.facts]));
  const symByFile = new Map<string, Map<string, LinkedSymbol>>();

  // ── Symbols ──
  for (const { path, facts } of input.files) {
    const svc = serviceFor(services, path);
    const table = new Map<string, LinkedSymbol>();
    for (const s of facts.symbols) {
      const ls = toSymbol(repoId, commit, path, svc?.id ?? null, s);
      if (table.has(s.qualifiedName) && table.get(s.qualifiedName)!.kind !== "module") continue;
      table.set(s.qualifiedName, ls);
      out.symbols.push(ls);
    }
    symByFile.set(path, table);
  }

  // ── Module resolution for relative imports ──
  const resolveModule = (fromPath: string, spec: string): string | null => {
    if (!spec.startsWith(".")) return null;
    const dir = fromPath.includes("/") ? fromPath.slice(0, fromPath.lastIndexOf("/")) : "";
    const joined = normalizeJoin(dir, spec);
    const base = joined.replace(/\.(m?js|cjs)$/, "");
    const candidates = [joined, base + ".ts", base + ".tsx", base + ".mts", base + "/index.ts", base + "/index.tsx"];
    return candidates.find((c) => filesByPath.has(c)) ?? null;
  };

  const resolveExport = (path: string, name: string, depth = 0): LinkedSymbol | null => {
    if (depth > 5) return null;
    const table = symByFile.get(path);
    const direct = table?.get(name);
    if (direct && direct.exported) return direct;
    const facts = filesByPath.get(path)!;
    for (const ex of facts.exportsFrom) {
      if (ex.name === name || ex.name === "*") {
        const target = resolveModule(path, ex.from);
        if (target) {
          const r = resolveExport(target, ex.name === "*" ? name : ex.imported, depth + 1);
          if (r) return r;
        }
      }
    }
    // `export { x }` / `export default x` of a local declaration
    if (direct) return direct;
    return null;
  };

  const resolveName = (path: string, name: string): { symbol: LinkedSymbol | null; external: boolean; missing: string | null } => {
    const local = symByFile.get(path)?.get(name);
    if (local && local.kind !== "module") return { symbol: local, external: false, missing: null };
    const facts = filesByPath.get(path)!;
    const imp = facts.imports.find((i) => i.local === name);
    if (!imp) return { symbol: null, external: true, missing: null };
    const target = resolveModule(path, imp.from);
    if (!target) return { symbol: null, external: !imp.from.startsWith("."), missing: imp.from.startsWith(".") ? imp.from : null };
    const sym = imp.imported === "*" ? null : resolveExport(target, imp.imported === "default" ? name : imp.imported);
    return { symbol: sym, external: false, missing: sym ? null : `${imp.from}#${imp.imported}` };
  };

  /** Fold `${BASE}/path` when BASE is an exported string constant of another file. */
  const resolveValue = (path: string, v: ValueRef): ValueRef => {
    if (v.kind !== "template") return v;
    const facts = filesByPath.get(path)!;
    const parts = v.value.split("{}");
    if (parts.length - 1 !== v.holes.length) return v;
    let value = parts[0];
    const holes: (string | null)[] = [];
    v.holes.forEach((name, i) => {
      let folded: string | null = null;
      const imp = name ? facts.imports.find((x) => x.local === name && x.imported !== "*") : undefined;
      if (imp) {
        const target = resolveModule(path, imp.from);
        const tf = target ? filesByPath.get(target) : undefined;
        const key = imp.imported === "default" ? name! : imp.imported;
        if (tf?.constants && key in tf.constants) folded = tf.constants[key];
      }
      if (folded !== null) value += folded;
      else {
        value += "{}";
        holes.push(name);
      }
      value += parts[i + 1];
    });
    return holes.length ? { kind: "template", value, folded: true, holes } : { kind: "literal", value, folded: true };
  };

  const scopeSymbol = (path: string, qn: string): LinkedSymbol => {
    const t = symByFile.get(path)!;
    return t.get(qn) ?? t.get("<module>")!;
  };

  for (const { path, facts } of input.files) {
    const svc = serviceFor(services, path);

    // ── Calls ──
    for (const c of facts.calls) {
      const from = scopeSymbol(path, c.from);
      let target: LinkedSymbol | null = null;
      if (c.callee.kind === "id") {
        const r = resolveName(path, c.callee.name);
        target = r.symbol;
        if (r.missing) out.unresolved.push({ repoId, path, line: c.line, kind: "call", detail: c.callee.name, reason: `import not found: ${r.missing}` });
      } else if (c.callee.kind === "this") {
        const cls = c.from.includes(".") ? c.from.slice(0, c.from.indexOf(".")) : null;
        if (cls) target = symByFile.get(path)?.get(`${cls}.${c.callee.name}`) ?? null;
      } else {
        const imp = facts.imports.find((i) => i.local === (c.callee as { object: string }).object);
        if (imp?.imported === "*") {
          const mod = resolveModule(path, imp.from);
          if (mod) target = resolveExport(mod, c.callee.name);
        } else {
          const r = resolveName(path, c.callee.object);
          if (r.symbol && r.symbol.kind === "class") {
            target = symByFile.get(r.symbol.path)?.get(`${r.symbol.name}.${c.callee.name}`) ?? null;
          }
        }
      }
      if (target && target.id !== from.id) out.calls.push({ fromSymbolId: from.id, toSymbolId: target.id, path, line: c.line });
    }

    const resolveHandler = (h: { kind: "ref"; name: string } | { kind: "inline"; qualifiedName: string } | { kind: "none" }, scope: string) => {
      if (h.kind === "inline") return { symbol: scopeSymbol(path, h.qualifiedName), resolved: true };
      if (h.kind === "ref") {
        const local = symByFile.get(path)?.get(h.name);
        if (local) return { symbol: local, resolved: true };
        const r = resolveName(path, h.name);
        if (r.symbol) return { symbol: r.symbol, resolved: true };
      }
      return { symbol: scopeSymbol(path, scope), resolved: false };
    };

    const addEndpoint = (e: Omit<Endpoint, "id" | "occurrences" | "repoId" | "serviceId"> & { occurrence: Occurrence; idSalt: string }) => {
      const id = "ep_" + hash(repoId, e.kind, e.symbolId, e.idSalt);
      const existing = out.endpoints.find((x) => x.id === id);
      if (existing) {
        existing.occurrences.push(e.occurrence);
        return;
      }
      const { occurrence, idSalt: _salt, ...rest } = e;
      out.endpoints.push({ ...rest, id, repoId, serviceId: svc?.id ?? null, occurrences: [occurrence] });
    };

    // ── HTTP requests ──
    for (const raw of facts.httpRequests) {
      const r = { ...raw, url: resolveValue(path, raw.url) };
      if (r.url.kind === "template" && r.url.value.startsWith("{}")) r.url = { kind: "dynamic", text: r.url.value };
      const from = scopeSymbol(path, r.from);
      const occ = { path, line: r.line, endLine: r.endLine, commit };
      const parsed = r.url.kind === "dynamic" ? null : parseUrl(r.url.value);
      let status: Endpoint["status"] = "no-match";
      let reason: string | null = null;
      if (r.url.kind === "dynamic") [status, reason] = ["unresolved", `動的な宛先 / dynamic URL: ${r.url.text}`];
      else if (!parsed) [status, reason] = ["unresolved", `URL を解釈できません / unparseable URL: ${r.url.value}`];
      else if (r.method === null) [status, reason] = ["unresolved", "動的な HTTP メソッド / dynamic HTTP method"];
      else if (!parsed.origin) [status, reason] = ["config-missing", "相対 URL のため宛先サービスを特定できません / relative URL: destination host unknown"];
      const httpPath = parsed ? normalizeHttpPath(parsed.path) : null;
      const key = parsed && r.method ? `${r.method} ${httpPath}` : null;
      addEndpoint({
        kind: "http-request",
        symbolId: from.id,
        method: r.method,
        url: r.url.kind === "dynamic" ? r.url.text : r.url.value,
        origin: parsed?.origin ?? null,
        httpPath,
        bus: null,
        topic: null,
        key,
        status,
        reason,
        adapter: r.client,
        occurrence: occ,
        idSalt: `${parsed?.origin ?? ""}|${key ?? (r.url.kind === "dynamic" ? r.url.text : r.url.value)}`,
      });
      if (status === "unresolved") out.unresolved.push({ repoId, path, line: r.line, kind: "http-request", detail: r.url.kind === "dynamic" ? r.url.text : r.url.value, reason: reason! });
    }

    // ── HTTP routes (router / NestJS) ──
    for (const rawRt of facts.routes) {
      const rt = { ...rawRt, path: resolveValue(path, rawRt.path) };
      const h = resolveHandler(rt.handler, rt.from);
      const occ = { path, line: rt.line, endLine: rt.endLine, commit };
      const literal = rt.path.kind === "literal";
      const httpPath = rt.path.kind === "literal" ? normalizeHttpPath(rt.path.value) : null;
      const key = httpPath ? `${rt.method} ${httpPath}` : null;
      let status: Endpoint["status"] = "no-match";
      let reason: string | null = null;
      if (!literal) [status, reason] = ["unresolved", "動的なルート / dynamic route path"];
      else if (!h.resolved) [status, reason] = ["unresolved", "ハンドラーを解決できません / handler could not be resolved"];
      h.symbol.roles.includes("http-handler") || h.symbol.roles.push("http-handler");
      addEndpoint({
        kind: "http-serve",
        symbolId: h.symbol.id,
        method: rt.method,
        url: null,
        origin: null,
        httpPath,
        bus: null,
        topic: null,
        key,
        status,
        reason,
        adapter: rt.adapter,
        occurrence: occ,
        idSalt: key ?? `dyn:${rt.line}`,
      });
      if (status === "unresolved") out.unresolved.push({ repoId, path, line: rt.line, kind: "http-route", detail: key ?? "?", reason: reason! });
    }

    // ── Next.js route handlers (file-based routing) ──
    const appMatch = NEXT_APP_ROUTE.exec(path);
    const pagesMatch = NEXT_PAGES_API.exec(path);
    if (appMatch || pagesMatch) {
      const routePath = appMatch ? nextRoutePath(appMatch[2]) : nextRoutePath(pagesMatch![2]);
      for (const s of symByFile.get(path)!.values()) {
        const isAppVerb = appMatch && s.exported && /^(GET|POST|PUT|PATCH|DELETE|HEAD|OPTIONS)$/.test(s.name);
        const isPagesHandler = pagesMatch && s.exported && s.kind === "function" && s.qualifiedName === s.name;
        if (!isAppVerb && !isPagesHandler) continue;
        if (pagesMatch && out.endpoints.some((e) => e.kind === "http-serve" && e.occurrences[0]?.path === path)) continue;
        const method = isAppVerb ? s.name : "ALL";
        const key = routePath ? `${method} ${routePath}` : null;
        s.roles.includes("http-handler") || s.roles.push("http-handler");
        addEndpoint({
          kind: "http-serve",
          symbolId: s.id,
          method,
          url: null,
          origin: null,
          httpPath: routePath,
          bus: null,
          topic: null,
          key,
          status: key ? "no-match" : "unresolved",
          reason: key ? null : "catch-all ルート / catch-all route",
          adapter: "nextjs",
          occurrence: { path, line: s.startLine, endLine: s.startLine, commit },
          idSalt: key ?? `next:${path}`,
        });
      }
    }

    // ── Events ──
    for (const rawP of facts.publishes) {
      const p = { ...rawP, topic: resolveValue(path, rawP.topic) };
      const from = scopeSymbol(path, p.from);
      const occ = { path, line: p.line, endLine: p.endLine, commit };
      const literal = p.topic.kind === "literal";
      from.roles.includes("publisher") || from.roles.push("publisher");
      addEndpoint({
        kind: "event-publish",
        symbolId: from.id,
        method: null,
        url: null,
        origin: null,
        httpPath: null,
        bus: svc?.bus ?? null,
        topic: literal ? (p.topic as { value: string }).value : null,
        key: literal ? (p.topic as { value: string }).value : null,
        status: literal ? "no-match" : "unresolved",
        reason: literal ? null : `動的なトピック / dynamic topic: ${topicText(p.topic)}`,
        adapter: p.receiver,
        occurrence: occ,
        idSalt: literal ? `topic:${(p.topic as { value: string }).value}` : `dyn:${topicText(p.topic)}`,
      });
      if (!literal) out.unresolved.push({ repoId, path, line: p.line, kind: "event-publish", detail: topicText(p.topic), reason: "dynamic topic" });
    }
    for (const rawS of facts.subscribes) {
      const s = { ...rawS, topic: resolveValue(path, rawS.topic) };
      const h = resolveHandler(s.handler, s.from);
      const occ = { path, line: s.line, endLine: s.endLine, commit };
      const literal = s.topic.kind === "literal";
      const wildcard = literal && /[*#>]/.test((s.topic as { value: string }).value);
      let status: Endpoint["status"] = "no-match";
      let reason: string | null = null;
      if (!literal) [status, reason] = ["unresolved", `動的なトピック / dynamic topic: ${topicText(s.topic)}`];
      else if (wildcard) [status, reason] = ["unresolved", "ワイルドカード購読 / wildcard subscription"];
      else if (!h.resolved) [status, reason] = ["unresolved", "ハンドラーを解決できません / handler could not be resolved"];
      h.symbol.roles.includes("event-handler") || h.symbol.roles.push("event-handler");
      addEndpoint({
        kind: "event-subscribe",
        symbolId: h.symbol.id,
        method: null,
        url: null,
        origin: null,
        httpPath: null,
        bus: svc?.bus ?? null,
        topic: literal ? (s.topic as { value: string }).value : null,
        key: literal && !wildcard ? (s.topic as { value: string }).value : null,
        status,
        reason,
        adapter: s.receiver,
        occurrence: occ,
        idSalt: literal ? `topic:${(s.topic as { value: string }).value}` : `dyn:${topicText(s.topic)}`,
      });
      if (status === "unresolved") out.unresolved.push({ repoId, path, line: s.line, kind: "event-subscribe", detail: topicText(s.topic), reason: reason! });
    }

    // ── Guards ──
    const seen = new Map<string, number>();
    for (const g of facts.guards) {
      const sym = scopeSymbol(path, g.function);
      const base = `${sym.id}:${g.syntaxHash}`;
      const n = (seen.get(base) ?? 0) + 1;
      seen.set(base, n);
      out.guards.push({
        id: "gd_" + hash(repoId, path, sym.qualifiedName, g.syntaxHash, n),
        repoId,
        symbolId: sym.id,
        symbol: sym.qualifiedName,
        path,
        startLine: g.line,
        endLine: g.endLine,
        rejectWhen: g.rejectWhen,
        throws: g.throws,
        message: g.message,
        method: g.method,
        syntaxHash: g.syntaxHash,
        commit,
      });
    }

    for (const u of facts.unsupported) out.unresolved.push({ repoId, path, line: u.line, kind: "syntax", detail: u.detail, reason: u.reason });
  }

  // Exported top-level functions are use case candidates too (lower priority).
  for (const s of out.symbols) {
    if (s.exported && (s.kind === "function" || s.kind === "method") && !s.roles.length) s.roles.push("exported-function");
  }

  out.symbols = sortBy(out.symbols, (s) => s.path, (s) => s.startLine, (s) => s.qualifiedName);
  out.calls = sortBy(out.calls, (c) => c.fromSymbolId, (c) => c.toSymbolId, (c) => c.path, (c) => c.line);
  for (const e of out.endpoints) e.occurrences = sortBy(e.occurrences, (o) => o.path, (o) => o.line);
  out.endpoints = sortBy(out.endpoints, (e) => e.id);
  out.guards = sortBy(out.guards, (g) => g.path, (g) => g.startLine);
  out.unresolved = sortBy(out.unresolved, (u) => u.path, (u) => u.line, (u) => u.kind);
  return out;
}

function topicText(v: ValueRef): string {
  return v.kind === "dynamic" ? v.text : v.value;
}

function normalizeJoin(dir: string, spec: string): string {
  const parts = dir ? dir.split("/") : [];
  for (const seg of spec.split("/")) {
    if (seg === "." || seg === "") continue;
    if (seg === "..") parts.pop();
    else parts.push(seg);
  }
  return parts.join("/");
}

function toSymbol(repoId: string, commit: string, path: string, serviceId: string | null, s: ExtractedSymbol): LinkedSymbol {
  return {
    id: symbolId(repoId, path, s.kind === "handler" ? "handler" : s.kind, s.qualifiedName),
    repoId,
    serviceId,
    path,
    kind: s.kind,
    name: s.name,
    qualifiedName: s.qualifiedName,
    signature: s.signature,
    startLine: s.startLine,
    endLine: s.endLine,
    exported: s.exported,
    doc: s.doc,
    commit,
    syntaxHash: s.syntaxHash,
    docLines: s.docLines,
    members: s.members ?? null,
    readonlyMembers: s.readonlyMembers ?? 0,
    paramTypes: s.paramTypes ?? [],
    roles: [],
  };
}

export type { EndpointKind };
