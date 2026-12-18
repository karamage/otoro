import type { Store, Row } from "./db.ts";
import { json } from "./db.ts";
import type { Concept, Connection, Endpoint, Evidence, Relation, Repo, RevisionRecord, Service, SymbolFact } from "./model.ts";
import type { GuardFact, LinkedSymbol, UnresolvedRef } from "./analyzer/link.ts";
import { nowIso, uuid } from "./util.ts";

const s = (v: unknown) => (v === null || v === undefined ? null : String(v));
const n = (v: unknown) => Number(v);

export function rowToRepo(r: Row): Repo {
  return {
    id: String(r.id),
    name: String(r.name),
    path: String(r.path),
    ref: s(r.ref),
    refKind: r.ref_kind === "commit" ? "commit" : "branch",
    include: json(r.include_json, []),
    exclude: json(r.exclude_json, []),
    status: r.status as Repo["status"],
    publishedSnapshotId: s(r.published_snapshot_id),
    publishedCommit: s(r.published_commit),
    targetCommit: s(r.target_sha),
    analyzedAt: s(r.analyzed_at),
    lastError: s(r.last_error),
    createdAt: String(r.created_at),
    removedAt: s(r.removed_at),
  };
}

export const REPO_SELECT = `SELECT r.*, sn.commit_sha AS published_commit, sn.finished_at AS analyzed_at
  FROM repos r LEFT JOIN snapshots sn ON sn.id = r.published_snapshot_id`;

export function rowToService(r: Row): Service {
  return {
    id: String(r.id),
    repoId: String(r.repo_id),
    name: String(r.name),
    rootDir: String(r.root_dir ?? ""),
    hosts: json(r.hosts_json, []),
    bus: s(r.bus),
    isDefault: !!r.is_default,
  };
}

export function rowToConcept(r: Row): Concept {
  return {
    id: String(r.id),
    kind: r.kind as Concept["kind"],
    name: String(r.name),
    definition: String(r.definition ?? ""),
    aliases: json(r.aliases_json, []),
    contextId: s(r.context_id),
    status: r.status as Concept["status"],
    origin: r.origin as Concept["origin"],
    freshness: r.freshness as Concept["freshness"],
    revision: n(r.revision),
    proposalReason: s(r.proposal_reason),
    draftDefinition: s(r.draft_definition),
    createdAt: String(r.created_at),
    updatedAt: String(r.updated_at),
  };
}

export function rowToRelation(r: Row): Relation {
  return {
    id: String(r.id),
    fromId: String(r.from_id),
    fromKind: r.from_kind as Relation["fromKind"],
    type: r.type as Relation["type"],
    toId: String(r.to_id),
    toKind: r.to_kind as Relation["toKind"],
    origin: r.origin as Relation["origin"],
    status: r.status as Relation["status"],
    freshness: r.freshness as Relation["freshness"],
    reason: s(r.reason),
    revision: n(r.revision),
    createdAt: String(r.created_at),
    updatedAt: String(r.updated_at),
  };
}

export function rowToConnection(r: Row): Connection {
  return {
    id: String(r.id),
    kind: r.kind as Connection["kind"],
    contract: String(r.contract),
    fromEndpointId: String(r.from_endpoint),
    toEndpointId: String(r.to_endpoint),
    fromRepoId: String(r.from_repo),
    toRepoId: String(r.to_repo),
    fromSymbolId: String(r.from_symbol_id),
    toSymbolId: String(r.to_symbol_id),
    fromSymbol: String(r.from_symbol),
    toSymbol: String(r.to_symbol),
    status: r.status as Connection["status"],
    freshness: r.freshness as Connection["freshness"],
    staleReason: s(r.stale_reason),
    ruleVersion: String(r.rule_version),
    config: json(r.config_json, {}),
    detached: !!r.detached,
    revision: n(r.revision),
    createdAt: String(r.created_at),
    updatedAt: String(r.updated_at),
  };
}

export function rowToEvidence(r: Row): Evidence {
  return {
    id: String(r.id),
    ownerType: r.owner_type as Evidence["ownerType"],
    ownerId: String(r.owner_id),
    role: String(r.role),
    repoId: String(r.repo_id),
    commit: String(r.commit_sha),
    path: String(r.path),
    startLine: n(r.start_line),
    endLine: n(r.end_line),
    symbol: s(r.symbol),
    syntaxHash: s(r.syntax_hash),
    method: r.method as Evidence["method"],
    note: s(r.note),
    state: r.state as Evidence["state"],
    staleReason: s(r.stale_reason),
    current: json(r.current_json, null),
  };
}

export function rowToEndpoint(r: Row): Endpoint {
  return {
    id: String(r.id),
    repoId: String(r.repo_id),
    serviceId: s(r.service_id),
    symbolId: String(r.symbol_id),
    kind: r.kind as Endpoint["kind"],
    method: s(r.method),
    url: s(r.url),
    origin: s(r.origin),
    httpPath: s(r.http_path),
    bus: s(r.bus),
    topic: s(r.topic),
    key: s(r.contract_key),
    status: r.status as Endpoint["status"],
    reason: s(r.reason),
    occurrences: json(r.occurrences_json, []),
    adapter: String(r.adapter),
  };
}

export function rowToSymbol(r: Row): LinkedSymbol {
  const extra = json<{ docLines?: [number, number] | null; members?: string[] | null; readonlyMembers?: number; paramTypes?: string[]; roles?: string[] }>(r.extra_json, {});
  return {
    id: String(r.id),
    repoId: String(r.repo_id),
    serviceId: s(r.service_id),
    path: String(r.path),
    kind: r.kind as SymbolFact["kind"],
    name: String(r.name),
    qualifiedName: String(r.qualified_name),
    signature: s(r.signature),
    startLine: n(r.start_line),
    endLine: n(r.end_line),
    exported: !!r.exported,
    doc: s(r.doc),
    commit: String(r.commit_sha),
    syntaxHash: String(r.syntax_hash),
    docLines: extra.docLines ?? null,
    members: extra.members ?? null,
    readonlyMembers: extra.readonlyMembers ?? 0,
    paramTypes: extra.paramTypes ?? [],
    roles: extra.roles ?? [],
  };
}

export function rowToGuard(r: Row): GuardFact {
  return {
    id: String(r.id),
    repoId: String(r.repo_id),
    symbolId: String(r.symbol_id),
    symbol: String(r.symbol),
    path: String(r.path),
    startLine: n(r.start_line),
    endLine: n(r.end_line),
    rejectWhen: String(r.reject_when),
    throws: String(r.throws),
    message: s(r.message),
    method: r.method as GuardFact["method"],
    syntaxHash: String(r.syntax_hash),
    commit: String(r.commit_sha),
  };
}

export function rowToUnresolved(r: Row): UnresolvedRef {
  return { repoId: String(r.repo_id), path: String(r.path), line: n(r.line), kind: String(r.kind), detail: String(r.detail), reason: String(r.reason) };
}

export function rowToRevision(r: Row): RevisionRecord {
  return {
    id: String(r.id),
    targetType: r.target_type as RevisionRecord["targetType"],
    targetId: String(r.target_id),
    op: String(r.op),
    before: json(r.before_json, null),
    after: json(r.after_json, null),
    actor: String(r.actor),
    at: String(r.at),
    reason: s(r.reason),
    evidence: json(r.evidence_json, null),
  };
}

export function recordRevision(
  store: Store,
  rec: { targetType: RevisionRecord["targetType"]; targetId: string; op: string; before?: unknown; after?: unknown; actor?: string; reason?: string | null; evidence?: unknown },
) {
  const seq = Number(store.get<{ m: number }>("SELECT COALESCE(MAX(seq), 0) + 1 AS m FROM revisions")?.m ?? 1);
  store.run(
    "INSERT INTO revisions(id, seq, target_type, target_id, op, before_json, after_json, actor, at, reason, evidence_json) VALUES (?,?,?,?,?,?,?,?,?,?,?)",
    uuid(),
    seq,
    rec.targetType,
    rec.targetId,
    rec.op,
    rec.before === undefined ? null : JSON.stringify(rec.before),
    rec.after === undefined ? null : JSON.stringify(rec.after),
    rec.actor ?? "local",
    nowIso(),
    rec.reason ?? null,
    rec.evidence === undefined ? null : JSON.stringify(rec.evidence),
  );
}
