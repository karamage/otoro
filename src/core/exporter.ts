/**
 * Schema-versioned JSON export (SPEC §5.4): concepts, relations, connections, decisions and
 * evidence locations. Source text, credentials and absolute local paths are never included.
 */
import type { Workspace } from "./workspace.ts";
import { EXPORT_FORMAT, SCHEMA_VERSION } from "./model.ts";
import { ANALYZER_VERSION } from "./workspace.ts";
import type { Row } from "./db.ts";

export function exportOntology(ws: Workspace, opts: { includeCandidates?: boolean } = {}) {
  const keep = (status: string) => status === "accepted" || (opts.includeCandidates && status === "candidate");
  const concepts = ws.concepts({ includeRejected: true }).filter((c) => keep(c.status));
  const conceptIds = new Set(concepts.map((c) => c.id));
  const relations = ws.relations({ includeRejected: true }).filter((r) => keep(r.status));
  const connections = ws.connections({ includeRejected: true }).filter((c) => keep(c.status));
  const symbolIds = new Set(relations.flatMap((r) => [r.fromKind === "Symbol" ? r.fromId : null, r.toKind === "Symbol" ? r.toId : null]).filter(Boolean) as string[]);
  for (const c of connections) {
    symbolIds.add(c.fromSymbolId);
    symbolIds.add(c.toSymbolId);
  }
  const evidence = [
    ...concepts.flatMap((c) => ws.evidenceFor("concept", c.id)),
    ...relations.flatMap((r) => ws.evidenceFor("relation", r.id)),
    ...connections.flatMap((c) => ws.evidenceFor("connection", c.id)),
  ];
  const symbols = [...symbolIds].map((id) => {
    const s = ws.store.get<Row>("SELECT id, repo_id, path, kind, qualified_name, signature FROM symbols WHERE id = ?", id);
    if (s) return { id, repoId: String(s.repo_id), path: String(s.path), kind: String(s.kind), qualifiedName: String(s.qualified_name), signature: s.signature ? String(s.signature) : null };
    const ev = ws.store.get<Row>("SELECT repo_id, path, symbol FROM evidence WHERE anchor = ? LIMIT 1", id);
    return { id, repoId: ev ? String(ev.repo_id) : null, path: ev ? String(ev.path) : null, kind: null, qualifiedName: ev?.symbol ? String(ev.symbol) : null, signature: null, missing: true };
  });
  const decisions = ws.store
    .all<Row>("SELECT * FROM revisions WHERE target_type IN ('concept','relation','connection') ORDER BY seq")
    .filter((r) => conceptIds.has(String(r.target_id)) || relations.some((x) => x.id === r.target_id) || connections.some((x) => x.id === r.target_id))
    .map((r) => ({ id: String(r.id), targetType: String(r.target_type), targetId: String(r.target_id), op: String(r.op), actor: String(r.actor), at: String(r.at), reason: r.reason ? String(r.reason) : null }));

  return {
    format: EXPORT_FORMAT,
    schemaVersion: SCHEMA_VERSION,
    generator: { name: "otoro", analyzer: ANALYZER_VERSION },
    exportedAt: new Date().toISOString(),
    workspace: { id: ws.info().id, name: ws.info().name },
    repositories: ws.listRepos().map((r) => ({
      id: r.id,
      name: r.name,
      ref: r.ref,
      commit: r.publishedCommit,
      remote: String(ws.store.get<Row>("SELECT remote_url FROM repos WHERE id = ?", r.id)?.remote_url ?? "") || null,
    })),
    services: ws.listServices().map((s) => ({ id: s.id, repoId: s.repoId, name: s.name, rootDir: s.rootDir, hosts: s.hosts, bus: s.bus })),
    concepts: concepts.map((c) => ({
      id: c.id,
      kind: c.kind,
      contextId: c.contextId ?? undefined,
      name: c.name,
      definition: c.definition,
      aliases: c.aliases,
      status: c.status,
      origin: c.origin,
      freshness: c.freshness,
      revision: c.revision,
      evidenceIds: evidence.filter((e) => e.ownerType === "concept" && e.ownerId === c.id).map((e) => e.id),
    })),
    relations: relations.map((r) => ({
      id: r.id,
      from: r.fromId,
      type: r.type,
      to: r.toId,
      origin: r.origin,
      status: r.status,
      freshness: r.freshness,
      reason: r.reason ?? undefined,
      evidenceIds: evidence.filter((e) => e.ownerType === "relation" && e.ownerId === r.id).map((e) => e.id),
    })),
    connections: connections.map((c) => ({
      id: c.id,
      kind: c.kind,
      contract: c.contract,
      from: { repoId: c.fromRepoId, symbolId: c.fromSymbolId, symbol: c.fromSymbol },
      to: { repoId: c.toRepoId, symbolId: c.toSymbolId, symbol: c.toSymbol },
      status: c.status,
      freshness: c.freshness,
      ruleVersion: c.ruleVersion,
      evidenceIds: evidence.filter((e) => e.ownerType === "connection" && e.ownerId === c.id).map((e) => e.id),
    })),
    symbols,
    evidence: evidence.map((e) => ({
      id: e.id,
      repoId: e.repoId,
      commit: e.commit,
      path: e.path,
      lines: [e.startLine, e.endLine],
      symbol: e.symbol ?? undefined,
      method: e.method,
      state: e.state,
    })),
    decisions,
  };
}
