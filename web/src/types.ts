export type {
  Concept,
  Relation,
  Connection,
  Evidence,
  Repo,
  Service,
  Endpoint,
  RevisionRecord,
  ConceptKind,
  CandidateKind,
  RelationType,
  RelationRule,
} from "../../src/core/model.ts";
import type { Concept, Connection, Evidence, Relation, Repo, Service, RevisionRecord, Endpoint, RelationRule } from "../../src/core/model.ts";

export interface Info {
  dir: string;
  id: string;
  name: string;
  schemaVersion: number;
  analyzerVersion: string;
  locale: "ja" | "en";
  dataVersion: number;
  schema: { conceptKinds: string[]; relationTypes: string[]; relationRules: Record<string, RelationRule> };
}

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

export type RepoWithServices = Repo & { services: Service[] };

export interface RepoMapData {
  repos: (Repo & { services: Service[]; counts: { symbols: number; files: number; endpoints: number; unresolved: number; rules: number } })[];
  edges: { id: string; from: string; to: string; http: number; event: number; manual: number; accepted: number; candidate: number; stale: number; connections: Connection[]; dependencies: Relation[] }[];
  shared: { id: string; a: string; b: string; concepts: { id: string; name: string }[] }[];
  internal: Connection[];
}

export interface ModelData {
  concepts: (Concept & { implementations: number; score: number; repoIds: string[] })[];
  relations: Relation[];
}

export interface ConceptDetail {
  concept: Concept;
  context: Concept | null;
  relations: (Relation & { other: NodeLabel; outgoing: boolean; evidence: Evidence[] })[];
  evidence: Evidence[];
  history: RevisionRecord[];
  proposals: { key: string; active: boolean; decision: string; payload: any; previous: any }[];
  members: Concept[];
}

export interface ConnectionDetail {
  connection: Connection;
  fromRepo: string;
  toRepo: string;
  fromEndpoint: { id: string; kind: string; key: string | null; status: string; reason: string | null; url: string | null; bus: string | null } | null;
  toEndpoint: ConnectionDetail["fromEndpoint"];
  from: Evidence[];
  to: Evidence[];
  history: RevisionRecord[];
}

export interface SearchHit {
  type: "concept" | "symbol" | "http" | "event" | "repo" | "file";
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

export interface CodeData {
  repoId: string;
  repoName: string;
  path: string;
  commit: string;
  isPublished: boolean;
  ok: boolean;
  content?: string;
  reason?: string;
  annotations: { evidence: Evidence; owner: { type: string; id: string; label: string; kind: string; status: string } }[];
  symbols: { id: string; name: string; qualifiedName: string; kind: string; startLine: number; endLine: number }[];
  endpoints: Endpoint[];
  guards: { id: string; line: number; endLine: number; rejectWhen: string; symbol: string }[];
}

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
  via: string;
  direction: string;
  counted: boolean;
  basis: "fact" | "accepted" | "candidate";
  label: string;
  evidence: { repoId: string; commit: string; path: string; line: number; endLine: number }[];
  refId: string | null;
}

export interface ImpactData {
  start: { id: string; name: string; kind: string };
  options: { maxDepth: number; includeCandidates: boolean };
  origins: ImpactNode[];
  hits: { node: ImpactNode; depth: number; direction: string; inferred: boolean; path: ImpactStep[]; concepts: { id: string; name: string; kind: string; status: string }[] }[];
  nodes: Record<string, ImpactNode>;
  stale: { connections: Connection[]; relations: Relation[] };
  warnings: { code: string; message: string }[];
  complete: boolean;
  truncated: boolean;
}

export interface ReviewData {
  candidates: (Concept & { score: number; reproposed: boolean })[];
  relationCandidates: (Relation & { from: NodeLabel; to: NodeLabel })[];
  connectionCandidates: (Connection & { fromRepo: string; toRepo: string })[];
  stale: { concepts: Concept[]; relations: (Relation & { from: NodeLabel; to: NodeLabel })[]; connections: (Connection & { fromRepo: string; toRepo: string })[] };
  counts: { candidates: number; relations: number; connections: number; stale: number };
}

export interface Progress {
  repoId: string;
  repoName: string;
  phase: string;
  done: number;
  total: number;
  message?: string;
}

export interface AnalysisResult {
  repoId: string;
  repoName: string;
  ok: boolean;
  status: string;
  commit: string | null;
  stats: Record<string, number> | null;
  reconcile: Record<string, number> | null;
  errors: { path: string; line?: number; column?: number; message: string }[];
  durationMs: number;
}
