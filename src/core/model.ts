/**
 * The Otoro ontology schema (SPEC §3) and the shared record types.
 * This file has no runtime dependencies so the web UI can import its types.
 */

export const SCHEMA_VERSION = 1;
export const EXPORT_FORMAT = "otoro.ontology/v1";

// ─── Business vocabulary ────────────────────────────────────────────────────

export const CONCEPT_KINDS = ["Context", "Entity", "ValueObject", "UseCase", "BusinessRule", "DomainEvent"] as const;
export type ConceptKind = (typeof CONCEPT_KINDS)[number];
/** Candidates may not have a decided kind yet (SPEC §4.1: "種類未定"). */
export type CandidateKind = ConceptKind | "Unclassified";

export const BUSINESS_KINDS: ConceptKind[] = ["Entity", "ValueObject", "UseCase", "BusinessRule", "DomainEvent"];

// ─── Code-side node kinds ───────────────────────────────────────────────────

export type CodeNodeKind = "Repository" | "Service" | "Symbol" | "HttpOperation" | "EventChannel";
export type NodeKind = CandidateKind | CodeNodeKind;

export type RelationType =
  | "actsOn"
  | "guards"
  | "emits"
  | "handles"
  | "correspondsTo"
  | "realizes"
  | "carries"
  | "calls"
  | "requests"
  | "serves"
  | "publishes"
  | "subscribes"
  | "dependsOn";

export interface RelationRule {
  from: NodeKind[];
  to: NodeKind[];
  symmetric?: boolean;
  reasonRequired?: boolean;
  /** Relations computed from code on every analysis rather than stored in the ontology. */
  derived?: boolean;
  label: { ja: string; en: string };
}

export const RELATION_RULES: Record<RelationType, RelationRule> = {
  actsOn: { from: ["UseCase"], to: ["Entity", "ValueObject"], label: { ja: "処理する", en: "acts on" } },
  guards: { from: ["BusinessRule"], to: ["UseCase"], label: { ja: "制約する", en: "guards" } },
  emits: { from: ["UseCase"], to: ["DomainEvent"], label: { ja: "発生させる", en: "emits" } },
  handles: { from: ["UseCase"], to: ["DomainEvent"], label: { ja: "受け取って処理する", en: "handles" } },
  correspondsTo: {
    from: BUSINESS_KINDS,
    to: BUSINESS_KINDS,
    symmetric: true,
    reasonRequired: true,
    label: { ja: "対応する", en: "corresponds to" },
  },
  realizes: { from: ["Symbol"], to: [...BUSINESS_KINDS], label: { ja: "実装する", en: "realizes" } },
  carries: { from: ["EventChannel"], to: ["DomainEvent"], label: { ja: "運ぶ", en: "carries" } },
  calls: { from: ["Symbol"], to: ["Symbol"], derived: true, label: { ja: "呼び出す", en: "calls" } },
  requests: { from: ["Symbol"], to: ["HttpOperation"], derived: true, label: { ja: "HTTP を利用する", en: "requests" } },
  serves: { from: ["Symbol"], to: ["HttpOperation"], derived: true, label: { ja: "HTTP を提供する", en: "serves" } },
  publishes: { from: ["Symbol"], to: ["EventChannel"], derived: true, label: { ja: "発行する", en: "publishes" } },
  subscribes: { from: ["Symbol"], to: ["EventChannel"], derived: true, label: { ja: "購読する", en: "subscribes" } },
  dependsOn: {
    from: ["Service"],
    to: ["Service"],
    reasonRequired: true,
    label: { ja: "依存する", en: "depends on" },
  },
};

/** Relation types a person may store in the ontology (the rest come from code). */
export const ONTOLOGY_RELATION_TYPES = (Object.keys(RELATION_RULES) as RelationType[]).filter(
  (t) => !RELATION_RULES[t].derived,
);

// ─── Status vocabulary (SPEC §5.2: origin, decision and freshness are independent) ──

export type Origin = "extracted" | "inferred" | "manual";
export type Decision = "candidate" | "accepted" | "rejected";
export type Freshness = "valid" | "stale";

export type RepoStatus = "unanalyzed" | "analyzing" | "ready" | "outdated" | "failed" | "unreachable" | "removed";

// ─── Records ────────────────────────────────────────────────────────────────

export interface Repo {
  id: string;
  name: string;
  path: string;
  ref: string | null;
  refKind: "branch" | "commit";
  include: string[];
  exclude: string[];
  status: RepoStatus;
  publishedSnapshotId: string | null;
  publishedCommit: string | null;
  targetCommit: string | null;
  analyzedAt: string | null;
  lastError: string | null;
  createdAt: string;
  removedAt: string | null;
}

export interface Service {
  id: string;
  repoId: string;
  name: string;
  rootDir: string;
  hosts: string[];
  bus: string | null;
  isDefault: boolean;
}

export interface Concept {
  id: string;
  kind: CandidateKind;
  name: string;
  definition: string;
  aliases: string[];
  contextId: string | null;
  status: Decision;
  origin: Origin;
  freshness: Freshness;
  revision: number;
  /** Why the analyzer proposed this concept, kept after approval. */
  proposalReason: string | null;
  /** Definition draft (e.g. from JSDoc) when the person wrote something else. */
  draftDefinition: string | null;
  createdAt: string;
  updatedAt: string;
}

export type EndpointRef = { kind: NodeKind | "Concept"; id: string };

export interface Relation {
  id: string;
  fromId: string;
  fromKind: NodeKind;
  type: RelationType;
  toId: string;
  toKind: NodeKind;
  origin: Origin;
  status: Decision;
  freshness: Freshness;
  reason: string | null;
  revision: number;
  createdAt: string;
  updatedAt: string;
}

export type EvidenceMethod =
  | "ast"
  | "guard-clause"
  | "assertion"
  | "jsdoc"
  | "http-request"
  | "http-route"
  | "event-publish"
  | "event-subscribe"
  | "manual";

export interface Evidence {
  id: string;
  ownerType: "concept" | "relation" | "connection";
  ownerId: string;
  role: string;
  repoId: string;
  commit: string;
  path: string;
  startLine: number;
  endLine: number;
  symbol: string | null;
  syntaxHash: string | null;
  method: EvidenceMethod;
  note: string | null;
  state: Freshness;
  staleReason: string | null;
  /** When stale: what the analyzer sees now, so old and new can be compared. */
  current: { commit: string; path: string; startLine: number; endLine: number; text?: string } | null;
}

export interface SymbolFact {
  id: string;
  repoId: string;
  serviceId: string | null;
  path: string;
  kind: SymbolKind;
  name: string;
  qualifiedName: string;
  signature: string | null;
  startLine: number;
  endLine: number;
  exported: boolean;
  doc: string | null;
  commit: string;
}

export type SymbolKind =
  | "module"
  | "function"
  | "class"
  | "method"
  | "interface"
  | "type"
  | "enum"
  | "handler";

export type EndpointKind = "http-request" | "http-serve" | "event-publish" | "event-subscribe";

export type EndpointStatus =
  | "matched"
  | "no-match" // 相手未登録・一致なし
  | "config-missing" // 設定不足
  | "ambiguous" // 曖昧
  | "unresolved"; // 動的・未対応

export interface Occurrence {
  path: string;
  line: number;
  endLine: number;
  commit: string;
}

export interface Endpoint {
  id: string;
  repoId: string;
  serviceId: string | null;
  symbolId: string;
  kind: EndpointKind;
  method: string | null;
  url: string | null;
  origin: string | null;
  httpPath: string | null;
  bus: string | null;
  topic: string | null;
  /** Contract key used for matching, e.g. "POST /orders/confirm" or "orders.confirmed.v1". */
  key: string | null;
  status: EndpointStatus;
  reason: string | null;
  occurrences: Occurrence[];
  adapter: string;
}

export interface Connection {
  id: string;
  kind: "http" | "event";
  contract: string;
  fromEndpointId: string;
  toEndpointId: string;
  fromRepoId: string;
  toRepoId: string;
  fromSymbolId: string;
  toSymbolId: string;
  fromSymbol: string;
  toSymbol: string;
  status: Decision;
  freshness: Freshness;
  staleReason: string | null;
  ruleVersion: string;
  config: Record<string, unknown>;
  detached: boolean;
  revision: number;
  createdAt: string;
  updatedAt: string;
}

export interface RevisionRecord {
  id: string;
  targetType: "concept" | "relation" | "connection" | "repo" | "service";
  targetId: string;
  op: string;
  before: unknown;
  after: unknown;
  actor: string;
  at: string;
  reason: string | null;
  evidence: unknown;
}

// ─── Validation ─────────────────────────────────────────────────────────────

export interface ValidationIssue {
  code: string;
  message: string;
}

export function checkRelationKinds(type: RelationType, fromKind: NodeKind, toKind: NodeKind): ValidationIssue | null {
  const rule = RELATION_RULES[type];
  if (!rule) return { code: "unknown-relation", message: `Unknown relation type: ${type}` };
  if (!rule.from.includes(fromKind) || !rule.to.includes(toKind)) {
    return {
      code: "type-constraint",
      message: `${type} は ${rule.from.join(" / ")} → ${rule.to.join(" / ")} の間にだけ結べます（指定: ${fromKind} → ${toKind}） / ${type} only connects ${rule.from.join("|")} → ${rule.to.join("|")} (got ${fromKind} → ${toKind})`,
    };
  }
  return null;
}
