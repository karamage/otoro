/**
 * Read models for the IDE: repository map, domain model, detail panes, code annotations
 * and the review queue. Pure reads over the workspace.
 */
import type { Workspace } from "./workspace.ts";
import type { Row } from "./db.ts";
import { json } from "./db.ts";
import type { Concept, Connection, Evidence, Relation } from "./model.ts";
import { rowToConnection } from "./records.ts";

export interface NodeLabel {
  id: string;
  kind: string;
  label: string;
  sublabel: string | null;
  status: string | null;
  repoId: string | null;
  path: string | null;
  line: number | null;
  commit: string | null;
}

export function labelNode(ws: Workspace, id: string, kindHint?: string): NodeLabel {
  const c = ws.store.get<Row>("SELECT * FROM concepts WHERE id = ?", id);
  if (c) {
    const ctx = c.context_id ? ws.store.get<Row>("SELECT name FROM concepts WHERE id = ?", String(c.context_id)) : undefined;
    return { id, kind: String(c.kind), label: String(c.name), sublabel: ctx ? String(ctx.name) : null, status: String(c.status), repoId: null, path: null, line: null, commit: null };
  }
  const s = ws.store.get<Row>("SELECT s.*, r.name AS repo_name FROM symbols s JOIN repos r ON r.id = s.repo_id WHERE s.id = ?", id);
  if (s) {
    return { id, kind: "Symbol", label: String(s.qualified_name), sublabel: `${s.repo_name} · ${s.path}:${s.start_line}`, status: null, repoId: String(s.repo_id), path: String(s.path), line: Number(s.start_line), commit: String(s.commit_sha) };
  }
  if (id.startsWith("channel:")) {
    const [, bus, ...topic] = id.split(":");
    return { id, kind: "EventChannel", label: topic.join(":"), sublabel: bus === "-" ? null : `bus ${bus}`, status: null, repoId: null, path: null, line: null, commit: null };
  }
  if (id.startsWith("http:")) {
    const rest = id.slice(5);
    const sid = rest.slice(0, rest.indexOf(":"));
    const svc = ws.store.get<Row>("SELECT name FROM services WHERE id = ?", sid);
    return { id, kind: "HttpOperation", label: rest.slice(rest.indexOf(":") + 1), sublabel: svc ? String(svc.name) : null, status: null, repoId: null, path: null, line: null, commit: null };
  }
  const svc = ws.store.get<Row>("SELECT s.*, r.name AS repo_name FROM services s JOIN repos r ON r.id = s.repo_id WHERE s.id = ?", id);
  if (svc) return { id, kind: "Service", label: String(svc.name), sublabel: String(svc.repo_name), status: null, repoId: String(svc.repo_id), path: null, line: null, commit: null };
  // A symbol that disappeared: recover a label from its evidence.
  const ev = ws.store.get<Row>("SELECT * FROM evidence WHERE anchor = ? LIMIT 1", id);
  if (ev) return { id, kind: kindHint ?? "Symbol", label: String(ev.symbol ?? id), sublabel: `${ev.path}:${ev.start_line} (消失 / gone)`, status: "gone", repoId: String(ev.repo_id), path: String(ev.path), line: Number(ev.start_line), commit: String(ev.commit_sha) };
  return { id, kind: kindHint ?? "Unknown", label: id, sublabel: null, status: null, repoId: null, path: null, line: null, commit: null };
}

// ─── Repository map ──────────────────────────────────────────────────────

export function repoMap(ws: Workspace, opts: { includeCandidates?: boolean; repoIds?: string[] } = {}) {
  const repos = ws.listRepos().filter((r) => !opts.repoIds?.length || opts.repoIds.includes(r.id));
  const ids = new Set(repos.map((r) => r.id));
  const conns = ws.connections().filter((c) => ids.has(c.fromRepoId) && ids.has(c.toRepoId));
  const services = ws.listServices();
  const counts = (repoId: string) => ({
    symbols: Number(ws.store.get<Row>("SELECT COUNT(*) AS n FROM symbols WHERE repo_id = ? AND kind <> 'module'", repoId)?.n ?? 0),
    files: ws.files(repoId).length,
    endpoints: Number(ws.store.get<Row>("SELECT COUNT(*) AS n FROM endpoints WHERE repo_id = ?", repoId)?.n ?? 0),
    unresolved: Number(ws.store.get<Row>("SELECT COUNT(*) AS n FROM endpoints WHERE repo_id = ? AND status IN ('unresolved','config-missing','ambiguous')", repoId)?.n ?? 0),
    rules: Number(ws.store.get<Row>("SELECT COUNT(*) AS n FROM guards WHERE repo_id = ?", repoId)?.n ?? 0),
  });

  const edges = new Map<string, { id: string; from: string; to: string; http: number; event: number; manual: number; accepted: number; candidate: number; stale: number; connections: Connection[]; dependencies: Relation[] }>();
  const edge = (from: string, to: string) => {
    const key = `${from}->${to}`;
    let e = edges.get(key);
    if (!e) {
      e = { id: key, from, to, http: 0, event: 0, manual: 0, accepted: 0, candidate: 0, stale: 0, connections: [], dependencies: [] };
      edges.set(key, e);
    }
    return e;
  };
  for (const c of conns) {
    if (c.fromRepoId === c.toRepoId) continue;
    if (c.status === "candidate" && opts.includeCandidates === false) continue;
    const e = edge(c.fromRepoId, c.toRepoId);
    e.connections.push(c);
    e[c.kind]++;
    if (c.freshness === "stale") e.stale++;
    else if (c.status === "accepted") e.accepted++;
    else e.candidate++;
  }
  const svcRepo = new Map(services.map((s) => [s.id, s.repoId]));
  for (const r of ws.relations({ type: "dependsOn" })) {
    const a = svcRepo.get(r.fromId);
    const b = svcRepo.get(r.toId);
    if (!a || !b || a === b || !ids.has(a) || !ids.has(b)) continue;
    // Arrow follows the call direction: the dependent calls the dependency.
    const e = edge(a, b);
    e.manual++;
    e.dependencies.push(r);
    if (r.status === "accepted") e.accepted++;
    else e.candidate++;
  }

  // Shared business concepts: a different line style, never counted as communication.
  const realizes = ws.store.all<Row>(
    "SELECT r.to_id AS concept_id, s.repo_id FROM relations r JOIN symbols s ON s.id = r.from_id WHERE r.type = 'realizes' AND r.status = 'accepted'",
  );
  const reposByConcept = new Map<string, Set<string>>();
  for (const r of realizes) {
    const set = reposByConcept.get(String(r.concept_id)) ?? new Set();
    set.add(String(r.repo_id));
    reposByConcept.set(String(r.concept_id), set);
  }
  // correspondsTo between concepts realized in different repositories also counts as shared.
  const shared = new Map<string, { id: string; a: string; b: string; concepts: { id: string; name: string }[] }>();
  const addShared = (a: string, b: string, conceptId: string) => {
    if (a === b || !ids.has(a) || !ids.has(b)) return;
    const [x, y] = a < b ? [a, b] : [b, a];
    const key = `${x}~${y}`;
    const s = shared.get(key) ?? { id: key, a: x, b: y, concepts: [] };
    if (!s.concepts.some((c) => c.id === conceptId)) {
      s.concepts.push({ id: conceptId, name: String(ws.store.get<Row>("SELECT name FROM concepts WHERE id = ?", conceptId)?.name ?? conceptId) });
    }
    shared.set(key, s);
  };
  for (const [cid, set] of reposByConcept) {
    const arr = [...set];
    for (let i = 0; i < arr.length; i++) for (let j = i + 1; j < arr.length; j++) addShared(arr[i], arr[j], cid);
  }
  for (const r of ws.relations({ type: "correspondsTo", status: ["accepted"] })) {
    for (const a of reposByConcept.get(r.fromId) ?? []) for (const b of reposByConcept.get(r.toId) ?? []) addShared(a, b, r.fromId);
  }

  return {
    repos: repos.map((r) => ({ ...r, services: services.filter((s) => s.repoId === r.id), counts: counts(r.id) })),
    edges: [...edges.values()],
    shared: [...shared.values()],
    internal: conns.filter((c) => c.fromRepoId === c.toRepoId),
  };
}

// ─── Domain model ────────────────────────────────────────────────────────

export function domainModel(ws: Workspace, opts: { includeCandidates?: boolean } = {}) {
  const include = opts.includeCandidates !== false;
  const concepts = ws.concepts().filter((c) => include || c.status === "accepted");
  const ids = new Set(concepts.map((c) => c.id));
  const relations = ws.relations().filter((r) => ids.has(r.fromId) && ids.has(r.toId) && (include || r.status === "accepted"));
  const impl = new Map<string, number>();
  for (const r of ws.store.all<Row>("SELECT to_id, COUNT(*) AS n FROM relations WHERE type = 'realizes' AND status <> 'rejected' GROUP BY to_id")) impl.set(String(r.to_id), Number(r.n));
  const scores = new Map<string, number>();
  for (const p of ws.store.all<Row>("SELECT target_id, payload_json FROM proposals WHERE kind = 'concept' AND active = 1")) {
    const score = json<{ score?: number }>(p.payload_json, {}).score ?? 0;
    const id = String(p.target_id);
    scores.set(id, Math.max(scores.get(id) ?? 0, score));
  }
  const repoIds = new Map<string, Set<string>>();
  const addRepo = (cid: string, rid: string) => {
    const set = repoIds.get(cid) ?? new Set<string>();
    set.add(rid);
    repoIds.set(cid, set);
  };
  for (const r of ws.store.all<Row>("SELECT DISTINCT owner_id, repo_id FROM evidence WHERE owner_type = 'concept'")) addRepo(String(r.owner_id), String(r.repo_id));
  for (const r of ws.store.all<Row>("SELECT DISTINCT r.to_id, s.repo_id FROM relations r JOIN symbols s ON s.id = r.from_id WHERE r.type = 'realizes' AND r.status <> 'rejected'")) addRepo(String(r.to_id), String(r.repo_id));
  return {
    concepts: concepts.map((c) => ({ ...c, implementations: impl.get(c.id) ?? 0, score: scores.get(c.id) ?? (c.origin === "manual" ? 1 : 0), repoIds: [...(repoIds.get(c.id) ?? [])] })),
    relations,
  };
}

// ─── Detail panes ────────────────────────────────────────────────────────

export function conceptDetail(ws: Workspace, id: string) {
  const concept = ws.getConcept(id);
  const context = concept.contextId ? ws.getConcept(concept.contextId) : null;
  const relations = ws.relations({ nodeId: id, includeRejected: true }).map((r) => ({
    ...r,
    other: labelNode(ws, r.fromId === id ? r.toId : r.fromId, r.fromId === id ? r.toKind : r.fromKind),
    outgoing: r.fromId === id,
    evidence: ws.evidenceFor("relation", r.id),
  }));
  const proposals = ws.store.all<Row>("SELECT * FROM proposals WHERE kind = 'concept' AND target_id = ? ORDER BY updated_at DESC", id).map((p) => ({
    key: String(p.key),
    active: !!p.active,
    decision: String(p.decision),
    payload: json<Record<string, unknown> | null>(p.payload_json, null),
    previous: json<Record<string, unknown> | null>(p.previous_json, null),
  }));
  const members = concept.kind === "Context" ? ws.concepts().filter((c) => c.contextId === id) : [];
  return {
    concept,
    context,
    relations,
    evidence: ws.evidenceFor("concept", id),
    history: ws.history("concept", id),
    proposals,
    members,
  };
}

export function relationDetail(ws: Workspace, id: string) {
  const relation = ws.getRelation(id);
  return {
    relation,
    from: labelNode(ws, relation.fromId, relation.fromKind),
    to: labelNode(ws, relation.toId, relation.toKind),
    evidence: ws.evidenceFor("relation", id),
    history: ws.history("relation", id),
  };
}

export function connectionDetail(ws: Workspace, id: string) {
  const connection = ws.getConnection(id);
  const ep = (eid: string) => {
    const r = ws.store.get<Row>("SELECT * FROM endpoints WHERE id = ?", eid);
    return r ? { id: String(r.id), kind: String(r.kind), key: r.contract_key ? String(r.contract_key) : null, status: String(r.status), reason: r.reason ? String(r.reason) : null, url: r.url ? String(r.url) : null, bus: r.bus ? String(r.bus) : null } : null;
  };
  const evidence = ws.evidenceFor("connection", id);
  const repoName = (rid: string) => {
    try {
      return ws.getRepo(rid).name;
    } catch {
      return rid;
    }
  };
  return {
    connection,
    fromRepo: repoName(connection.fromRepoId),
    toRepo: repoName(connection.toRepoId),
    fromEndpoint: ep(connection.fromEndpointId),
    toEndpoint: ep(connection.toEndpointId),
    from: evidence.filter((e) => e.role === "from"),
    to: evidence.filter((e) => e.role === "to"),
    history: ws.history("connection", id),
  };
}

export function symbolDetail(ws: Workspace, id: string) {
  const symbol = ws.getSymbol(id);
  if (!symbol) return null;
  const realizes = ws.relations({ nodeId: id, type: "realizes", includeRejected: false }).map((r) => ({ relation: r, concept: labelNode(ws, r.toId) }));
  const callers = ws.store.all<Row>("SELECT DISTINCT from_symbol FROM calls WHERE to_symbol = ?", id).map((r) => labelNode(ws, String(r.from_symbol)));
  const callees = ws.store.all<Row>("SELECT DISTINCT to_symbol FROM calls WHERE from_symbol = ?", id).map((r) => labelNode(ws, String(r.to_symbol)));
  const endpoints = ws.endpoints({ repoId: symbol.repoId }).filter((e) => e.symbolId === id);
  const connections = ws.connections().filter((c) => c.fromSymbolId === id || c.toSymbolId === id);
  return { symbol, realizes, callers, callees, endpoints, connections };
}

/** Lines in a file that carry evidence, so code can lead back to rules and terms. */
export function codeAnnotations(ws: Workspace, repoId: string, path: string) {
  const rows = ws.store.all<Row>("SELECT * FROM evidence WHERE repo_id = ? AND path = ? ORDER BY start_line", repoId, path);
  const out: { evidence: Evidence; owner: { type: string; id: string; label: string; kind: string; status: string } }[] = [];
  for (const r of rows) {
    const ownerType = String(r.owner_type);
    const ownerId = String(r.owner_id);
    let owner: { type: string; id: string; label: string; kind: string; status: string } | null = null;
    if (ownerType === "concept") {
      const c = ws.store.get<Row>("SELECT name, kind, status FROM concepts WHERE id = ?", ownerId);
      if (c) owner = { type: "concept", id: ownerId, label: String(c.name), kind: String(c.kind), status: String(c.status) };
    } else if (ownerType === "relation") {
      const rel = ws.store.get<Row>("SELECT * FROM relations WHERE id = ?", ownerId);
      if (rel) {
        const conceptId = rel.from_kind === "Symbol" ? String(rel.to_id) : String(rel.from_id);
        const c = ws.store.get<Row>("SELECT name, kind FROM concepts WHERE id = ?", conceptId);
        owner = { type: "relation", id: ownerId, label: `${rel.type} → ${c?.name ?? conceptId}`, kind: String(rel.type), status: String(rel.status) };
        if (c && rel.type !== "realizes") owner.label = `${c.name} (${rel.type})`;
      }
    } else if (ownerType === "connection") {
      const c = ws.store.get<Row>("SELECT * FROM connections WHERE id = ?", ownerId);
      if (c && !c.detached) owner = { type: "connection", id: ownerId, label: `${c.kind === "http" ? "HTTP" : "Event"} ${c.contract}`, kind: String(c.kind), status: String(c.status) };
    }
    if (!owner || owner.status === "rejected") continue;
    out.push({ evidence: { ...(r as unknown as Evidence), id: String(r.id), startLine: Number(r.start_line), endLine: Number(r.end_line), commit: String(r.commit_sha), state: r.state as Evidence["state"], role: String(r.role), path: String(r.path), repoId: String(r.repo_id) } as Evidence, owner });
  }
  const symbols = ws.symbols({ repoId, path });
  const endpoints = ws.endpoints({ repoId }).filter((e) => e.occurrences.some((o) => o.path === path));
  const guards = ws.store.all<Row>("SELECT * FROM guards WHERE repo_id = ? AND path = ? ORDER BY start_line", repoId, path);
  return { annotations: out, symbols, endpoints, guards: guards.map((g) => ({ id: String(g.id), line: Number(g.start_line), endLine: Number(g.end_line), rejectWhen: String(g.reject_when), symbol: String(g.symbol) })) };
}

// ─── Review queue ────────────────────────────────────────────────────────

export function reviewQueue(ws: Workspace) {
  const scores = new Map<string, number>();
  for (const p of ws.store.all<Row>("SELECT target_id, payload_json FROM proposals WHERE kind = 'concept' AND active = 1")) {
    const s = json<{ score?: number }>(p.payload_json, {}).score ?? 0;
    const id = String(p.target_id);
    scores.set(id, Math.max(scores.get(id) ?? 0, s));
  }
  const reproposed = new Set(
    ws.store.all<Row>("SELECT DISTINCT target_id FROM revisions WHERE op = 'reproposed'").map((r) => String(r.target_id)),
  );
  const candidates = ws
    .concepts({ status: ["candidate"] })
    .map((c: Concept) => ({ ...c, score: scores.get(c.id) ?? 0, reproposed: reproposed.has(c.id) }))
    .sort((a, b) => Number(b.reproposed) - Number(a.reproposed) || b.score - a.score || a.name.localeCompare(b.name));
  const relationCandidates = ws
    .relations({ status: ["candidate"] })
    .filter((r) => r.type !== "realizes" && r.type !== "carries")
    .map((r) => ({ ...r, from: labelNode(ws, r.fromId, r.fromKind), to: labelNode(ws, r.toId, r.toKind) }));
  const connectionCandidates = ws.connections({ status: ["candidate"] }).map((c) => ({ ...c, fromRepo: safeRepoName(ws, c.fromRepoId), toRepo: safeRepoName(ws, c.toRepoId) }));
  const staleConcepts = ws.concepts({ status: ["accepted"] }).filter((c) => c.freshness === "stale");
  const staleRelations = ws
    .relations({ status: ["accepted"] })
    .filter((r) => r.freshness === "stale")
    .map((r) => ({ ...r, from: labelNode(ws, r.fromId, r.fromKind), to: labelNode(ws, r.toId, r.toKind) }));
  const staleConnections = ws
    .store.all<Row>("SELECT * FROM connections WHERE detached = 0 AND status = 'accepted' AND freshness = 'stale'")
    .map(rowToConnection)
    .map((c) => ({ ...c, fromRepo: safeRepoName(ws, c.fromRepoId), toRepo: safeRepoName(ws, c.toRepoId) }));
  return {
    candidates,
    relationCandidates,
    connectionCandidates,
    stale: { concepts: staleConcepts, relations: staleRelations, connections: staleConnections },
    counts: {
      candidates: candidates.length,
      relations: relationCandidates.length,
      connections: connectionCandidates.length,
      stale: staleConcepts.length + staleRelations.length + staleConnections.length,
    },
  };
}

function safeRepoName(ws: Workspace, id: string) {
  try {
    return ws.getRepo(id).name;
  } catch {
    return id;
  }
}
