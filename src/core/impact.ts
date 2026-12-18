/**
 * Impact analysis (SPEC §4.3).
 *
 * From the implementations of a starting concept, follow
 *   - code calls and HTTP towards the callers,
 *   - events from publisher to subscribers,
 *   - manual service dependencies towards the depending side,
 *   - rules towards the use cases they guard.
 * Context membership, aliases and correspondsTo never propagate impact.
 * Moving through "realizes" or a contract does not count as a hop; calls / HTTP / events /
 * dependencies do (default limit: 3). Visited nodes stop cycles; each hit keeps the
 * shortest path with evidence for every step.
 */
import type { Workspace } from "./workspace.ts";
import type { Row } from "./db.ts";
import type { Concept, Connection, Relation } from "./model.ts";
import { rowToConnection, rowToRelation } from "./records.ts";
import { OtoroError } from "./util.ts";

export type ImpactVia = "realizes" | "guards" | "actsOn" | "emits" | "handles" | "calls" | "http" | "event" | "dependsOn" | "service";
export type ImpactDirection = "caller" | "downstream" | "dependent" | "internal";

export interface ImpactNode {
  key: string;
  type: "symbol" | "concept" | "service";
  id: string;
  label: string;
  repoId: string | null;
  repoName: string | null;
  path: string | null;
  line: number | null;
  kind: string;
}

export interface ImpactStep {
  from: string;
  to: string;
  via: ImpactVia;
  direction: ImpactDirection;
  counted: boolean;
  basis: "fact" | "accepted" | "candidate";
  label: string;
  evidence: { repoId: string; commit: string; path: string; line: number; endLine: number }[];
  refId: string | null;
}

export interface ImpactHit {
  node: ImpactNode;
  depth: number;
  direction: ImpactDirection;
  inferred: boolean;
  path: ImpactStep[];
  concepts: { id: string; name: string; kind: string; status: string }[];
}

export interface ImpactResult {
  start: { id: string; name: string; kind: string };
  options: { maxDepth: number; includeCandidates: boolean };
  origins: ImpactNode[];
  hits: ImpactHit[];
  nodes: Record<string, ImpactNode>;
  stale: { connections: Connection[]; relations: Relation[] };
  warnings: { code: string; message: string; detail?: unknown }[];
  complete: boolean;
  truncated: boolean;
}

interface Edge {
  to: string;
  step: Omit<ImpactStep, "from" | "to">;
}

export function analyzeImpact(ws: Workspace, startId: string, opts: { maxDepth?: number; includeCandidates?: boolean } = {}): ImpactResult {
  const maxDepth = opts.maxDepth ?? 3;
  const includeCandidates = !!opts.includeCandidates;
  const store = ws.store;
  const repos = new Map(ws.listRepos().map((r) => [r.id, r]));
  const okStatus = (s: string) => s === "accepted" || (includeCandidates && s === "candidate");

  let start: Concept | null = null;
  try {
    start = ws.getConcept(startId);
  } catch {
    start = ws.findConcept(startId);
  }
  const startSymbol = !start ? ws.getSymbol(startId) : null;
  if (!start && !startSymbol) throw new OtoroError("not-found", `Unknown concept or symbol: ${startId}`);

  const relations = store.all<Row>("SELECT * FROM relations WHERE status IN ('accepted','candidate')").map(rowToRelation);
  const connections = store.all<Row>("SELECT * FROM connections WHERE detached = 0 AND status IN ('accepted','candidate')").map(rowToConnection);
  const concepts = new Map(ws.concepts().map((c) => [c.id, c]));
  const symbolRow = (id: string) => store.get<Row>("SELECT id, repo_id, service_id, path, qualified_name, kind, start_line, end_line, commit_sha FROM symbols WHERE id = ?", id);

  const nodes: Record<string, ImpactNode> = {};
  const nodeFor = (key: string): ImpactNode => {
    if (nodes[key]) return nodes[key];
    const [type, id] = [key.slice(0, 1), key.slice(2)];
    let n: ImpactNode;
    if (type === "s") {
      const s = symbolRow(id);
      const repo = s ? repos.get(String(s.repo_id)) : undefined;
      n = {
        key,
        type: "symbol",
        id,
        label: s ? String(s.qualified_name) : id,
        repoId: s ? String(s.repo_id) : null,
        repoName: repo?.name ?? null,
        path: s ? String(s.path) : null,
        line: s ? Number(s.start_line) : null,
        kind: s ? String(s.kind) : "symbol",
      };
    } else if (type === "c") {
      const c = concepts.get(id);
      n = { key, type: "concept", id, label: c?.name ?? id, repoId: null, repoName: null, path: null, line: null, kind: c?.kind ?? "Concept" };
    } else {
      const svc = store.get<Row>("SELECT * FROM services WHERE id = ?", id);
      const repo = svc ? repos.get(String(svc.repo_id)) : undefined;
      n = { key, type: "service", id, label: svc ? String(svc.name) : id, repoId: svc ? String(svc.repo_id) : null, repoName: repo?.name ?? null, path: null, line: null, kind: "Service" };
    }
    nodes[key] = n;
    return n;
  };

  const evidenceOf = (ownerType: "relation" | "connection", id: string) =>
    ws.evidenceFor(ownerType, id).filter((e) => e.state === "valid").map((e) => ({ repoId: e.repoId, commit: e.commit, path: e.path, line: e.startLine, endLine: e.endLine }));

  const usable = (r: Relation) => okStatus(r.status) && r.freshness === "valid";
  const basisOf = (status: string): ImpactStep["basis"] => (status === "accepted" ? "accepted" : "candidate");

  // ── Adjacency in the direction impact travels ──
  const adj = new Map<string, Edge[]>();
  const add = (from: string, to: string, step: Edge["step"]) => {
    const arr = adj.get(from) ?? [];
    arr.push({ to, step });
    adj.set(from, arr);
  };

  for (const r of relations) {
    if (!usable(r)) continue;
    if (r.type === "realizes") {
      const ev = evidenceOf("relation", r.id);
      add(`c:${r.toId}`, `s:${r.fromId}`, { via: "realizes", direction: "internal", counted: false, basis: basisOf(r.status), label: "realizes", evidence: ev, refId: r.id });
      add(`s:${r.fromId}`, `c:${r.toId}`, { via: "realizes", direction: "internal", counted: false, basis: basisOf(r.status), label: "realizes", evidence: ev, refId: r.id });
    } else if (r.type === "guards") {
      add(`c:${r.fromId}`, `c:${r.toId}`, { via: "guards", direction: "internal", counted: false, basis: basisOf(r.status), label: "guards", evidence: evidenceOf("relation", r.id), refId: r.id });
    } else if (r.type === "dependsOn") {
      // A depends on B: impact on B reaches A.
      add(`v:${r.toId}`, `v:${r.fromId}`, { via: "dependsOn", direction: "dependent", counted: true, basis: basisOf(r.status), label: r.reason ?? "dependsOn", evidence: [], refId: r.id });
    }
  }

  for (const c of connections) {
    if (!okStatus(c.status) || c.freshness !== "valid") continue;
    const ev = evidenceOf("connection", c.id);
    if (c.kind === "http") {
      add(`s:${c.toSymbolId}`, `s:${c.fromSymbolId}`, { via: "http", direction: "caller", counted: true, basis: basisOf(c.status), label: c.contract, evidence: ev, refId: c.id });
    } else {
      add(`s:${c.fromSymbolId}`, `s:${c.toSymbolId}`, { via: "event", direction: "downstream", counted: true, basis: basisOf(c.status), label: c.contract, evidence: ev, refId: c.id });
    }
  }

  const callersOf = (symbolId: string): Edge[] =>
    store.all<Row>("SELECT c.*, s.commit_sha FROM calls c JOIN symbols s ON s.id = c.from_symbol WHERE c.to_symbol = ?", symbolId).map((r) => ({
      to: `s:${r.from_symbol}`,
      step: {
        via: "calls" as const,
        direction: "caller" as const,
        counted: true,
        basis: "fact" as const,
        label: "calls",
        evidence: [{ repoId: String(r.repo_id), commit: String(r.commit_sha), path: String(r.path), line: Number(r.line), endLine: Number(r.line) }],
        refId: null,
      },
    }));

  const serviceOf = (symbolId: string): Edge[] => {
    const s = symbolRow(symbolId);
    if (!s?.service_id) return [];
    return [{ to: `v:${s.service_id}`, step: { via: "service", direction: "internal", counted: false, basis: "fact", label: "service", evidence: [], refId: null } }];
  };

  const edgesFrom = (key: string): Edge[] => {
    const base = adj.get(key) ?? [];
    if (key.startsWith("s:")) return [...base, ...callersOf(key.slice(2)), ...serviceOf(key.slice(2))];
    return base;
  };

  // ── Start set ──
  const startKeys: string[] = [];
  const startSteps = new Map<string, ImpactStep[]>();
  if (start) {
    startKeys.push(`c:${start.id}`);
    // Entities / events: start from the use cases that act on / emit / handle them.
    for (const r of relations) {
      if (!usable(r)) continue;
      if (r.toId === start.id && (r.type === "actsOn" || r.type === "emits" || r.type === "handles")) {
        startKeys.push(`c:${r.fromId}`);
        startSteps.set(`c:${r.fromId}`, [{ from: `c:${start.id}`, to: `c:${r.fromId}`, via: r.type, direction: "internal", counted: false, basis: basisOf(r.status), label: r.type, evidence: evidenceOf("relation", r.id), refId: r.id }]);
      }
    }
  } else {
    startKeys.push(`s:${startSymbol!.id}`);
  }

  // ── 0-1 BFS ──
  const dist = new Map<string, number>();
  const prev = new Map<string, ImpactStep[]>();
  const deque: string[] = [];
  for (const k of startKeys) {
    dist.set(k, 0);
    prev.set(k, startSteps.get(k) ?? []);
    deque.push(k);
  }
  let truncated = false;
  while (deque.length) {
    const cur = deque.shift()!;
    const d = dist.get(cur)!;
    for (const e of edgesFrom(cur)) {
      const nd = d + (e.step.counted ? 1 : 0);
      if (nd > maxDepth) {
        if (!dist.has(e.to)) truncated = true;
        continue;
      }
      if (dist.has(e.to) && dist.get(e.to)! <= nd) continue;
      dist.set(e.to, nd);
      prev.set(e.to, [...prev.get(cur)!, { ...e.step, from: cur, to: e.to }]);
      if (e.step.counted) deque.push(e.to);
      else deque.unshift(e.to);
    }
  }

  // ── Collect results ──
  const conceptsOfSymbol = (sid: string) =>
    relations
      .filter((r) => r.type === "realizes" && r.fromId === sid && (r.status === "accepted" || includeCandidates) && r.freshness === "valid")
      .map((r) => concepts.get(r.toId))
      .filter((c): c is Concept => !!c)
      .map((c) => ({ id: c.id, name: c.name, kind: c.kind, status: c.status }));

  const origins: ImpactNode[] = [];
  const hits: ImpactHit[] = [];
  for (const [key, d] of dist) {
    if (key.startsWith("c:")) continue;
    const node = nodeFor(key);
    const path = prev.get(key)!;
    if (d === 0) {
      if (key.startsWith("s:")) origins.push(node);
      continue;
    }
    // A service is only a result when a manual dependency reached it.
    if (key.startsWith("v:") && path[path.length - 1]?.via !== "dependsOn") continue;
    const firstCounted = path.find((s) => s.counted);
    hits.push({
      node,
      depth: d,
      direction: firstCounted?.direction ?? "internal",
      inferred: path.some((s) => s.basis === "candidate"),
      path,
      concepts: key.startsWith("s:") ? conceptsOfSymbol(key.slice(2)) : [],
    });
  }
  for (const s of [...prev.values()].flat()) {
    nodeFor(s.from);
    nodeFor(s.to);
  }
  hits.sort((a, b) => a.depth - b.depth || a.direction.localeCompare(b.direction) || a.node.label.localeCompare(b.node.label));

  // ── Stale items touching what we reached (shown separately) ──
  const reachedSymbols = new Set([...dist.keys()].filter((k) => k.startsWith("s:")).map((k) => k.slice(2)));
  const reachedConcepts = new Set([...dist.keys()].filter((k) => k.startsWith("c:")).map((k) => k.slice(2)));
  const staleConnections = store
    .all<Row>("SELECT * FROM connections WHERE detached = 0 AND status = 'accepted' AND freshness = 'stale'")
    .map(rowToConnection)
    .filter((c) => reachedSymbols.has(c.fromSymbolId) || reachedSymbols.has(c.toSymbolId));
  const staleRelations = store
    .all<Row>("SELECT * FROM relations WHERE status = 'accepted' AND freshness = 'stale'")
    .map(rowToRelation)
    .filter((r) => reachedConcepts.has(r.fromId) || reachedConcepts.has(r.toId) || reachedSymbols.has(r.fromId));

  // ── Never claim "no impact" when the picture is incomplete ──
  const warnings: ImpactResult["warnings"] = [];
  const notReady = [...repos.values()].filter((r) => r.status !== "ready");
  if (notReady.length) {
    warnings.push({ code: "repos-not-ready", message: `未解析・失敗・更新ありのリポジトリがあります / some repositories are not analyzed or out of date: ${notReady.map((r) => `${r.name} (${r.status})`).join(", ")}`, detail: notReady.map((r) => r.id) });
  }
  const reachedRepos = new Set([...reachedSymbols].map((s) => String(symbolRow(s)?.repo_id ?? "")).filter(Boolean));
  for (const repoId of reachedRepos) {
    const n = Number(
      store.get<Row>("SELECT COUNT(*) AS n FROM endpoints WHERE repo_id = ? AND status IN ('unresolved','config-missing','ambiguous')", repoId)?.n ?? 0,
    );
    if (n) warnings.push({ code: "unresolved", message: `${repos.get(repoId)?.name ?? repoId} に未解決・設定不足・曖昧な通信が ${n} 件あります / ${n} unresolved, unconfigured or ambiguous contract(s)`, detail: { repoId, count: n } });
  }
  if (staleConnections.length || staleRelations.length) {
    warnings.push({ code: "stale", message: `要再確認の関係が ${staleConnections.length + staleRelations.length} 件あり、通常の経路から除外しています / ${staleConnections.length + staleRelations.length} stale link(s) excluded from paths` });
  }
  if (truncated) warnings.push({ code: "depth-limit", message: `深さ ${maxDepth} で打ち切りました / stopped at depth ${maxDepth}` });
  if (origins.length === 0 && start) {
    warnings.push({ code: "no-implementation", message: "承認済みの実装が紐付いていません / no accepted implementation is linked to this concept" });
  }
  const candidatesPending = !includeCandidates && connections.some((c) => c.status === "candidate" && (reachedSymbols.has(c.fromSymbolId) || reachedSymbols.has(c.toSymbolId)));
  if (candidatesPending) warnings.push({ code: "candidates-excluded", message: "未承認の接続候補を除外しています / unreviewed connection candidates are excluded" });

  return {
    start: start ? { id: start.id, name: start.name, kind: start.kind } : { id: startSymbol!.id, name: startSymbol!.qualifiedName, kind: "Symbol" },
    options: { maxDepth, includeCandidates },
    origins,
    hits,
    nodes,
    stale: { connections: staleConnections, relations: staleRelations },
    warnings,
    complete: warnings.filter((w) => w.code !== "candidates-excluded").length === 0,
    truncated,
  };
}
