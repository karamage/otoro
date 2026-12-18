/**
 * Candidate generation (SPEC §4.1). Proposals are a deterministic function of the published
 * code facts of every registered repository: no external AI, every proposal carries the
 * code location it came from, and the same input always yields the same keys.
 */
import type { CandidateKind, Endpoint, EvidenceMethod, RelationType, Service } from "./model.ts";
import type { GuardFact, LinkedSymbol } from "./analyzer/link.ts";
import { topicFamily } from "./matcher.ts";
import { hash, sortBy } from "./util.ts";

export type Locale = "ja" | "en";

export interface EvidenceDraft {
  role: string;
  /** Stable anchor (symbol / endpoint / guard function) so line moves keep the same evidence. */
  anchor: string;
  repoId: string;
  commit: string;
  path: string;
  startLine: number;
  endLine: number;
  symbol: string | null;
  syntaxHash: string | null;
  method: EvidenceMethod;
  note: string | null;
}

export interface ConceptProposal {
  key: string;
  kind: "concept";
  conceptKind: CandidateKind;
  name: string;
  definition: string;
  aliases: string[];
  reason: string;
  score: number;
  contextKey: string | null;
  family: string | null;
  inputHash: string;
  evidence: EvidenceDraft[];
}

export type ProposalEnd = { proposal: string } | { node: string; nodeKind: "Symbol" | "EventChannel" };

export interface RelationProposal {
  key: string;
  kind: "relation";
  type: RelationType;
  from: ProposalEnd;
  to: ProposalEnd;
  reason: string;
  inputHash: string;
  evidence: EvidenceDraft[];
}

export interface FactSet {
  services: Service[];
  symbols: LinkedSymbol[];
  endpoints: Endpoint[];
  guards: GuardFact[];
}

const INFRA_NAMES = /(Error|Exception|Controller|Service|Repository|Repo|Module|Client|Provider|Factory|Builder|Util|Utils|Helper|Helpers|Middleware|Plugin|Adapter|Gateway|Logger|Router|Handler|Component|Hook|Store|Mock|Test|Spec)$/;
const DTO_NAMES = /(Props|Options|Opts|Config|Settings|Params|Args|Request|Response|Dto|DTO|Input|Output|Payload|Result|State|Context|Env|Schema|Type|Types)$/;
const VALUE_NAMES = /(Money|Amount|Price|Address|Email|Phone|Period|Range|Quantity|Qty|Currency|Name|Code|Coordinates|Percentage|Rate|Duration|Date|Time|Url|Uri|Sku|Id)$/;

const T = {
  ja: {
    typeReason: (k: string, n: string) => `${k} \`${n}\` の宣言から提案`,
    entityHint: "識別子 (id) を持つため Entity と推定",
    voHint: "すべてのプロパティが readonly、または値を表す名前のため ValueObject と推定",
    unknownHint: "Entity と ValueObject を判断する材料が不足しているため種類未定",
    httpHandler: (route: string) => `HTTP ハンドラー (${route})`,
    eventHandler: (topic: string) => `イベント購読ハンドラー (${topic})`,
    publisher: "イベントを発行する関数",
    guarded: "業務ルールの条件式を含む関数",
    exported: "公開関数",
    usecaseReason: (n: string, why: string) => `\`${n}\` は${why}のため UseCase 候補として提案`,
    ruleName: (fn: string, cond: string) => `${fn}: ${cond}`,
    ruleDef: (fn: string, cond: string, ex: string) => `\`${cond}\` のとき \`${fn}\` を中断する（${ex}）`,
    ruleReason: (method: string) => (method === "assertion" ? "アサーションの条件から推定。条件の業務上の意味は確認が必要です" : "`if (条件) throw` から推定。条件の業務上の意味は確認が必要です"),
    eventReason: (topics: string[]) => `トピック ${topics.join(", ")} の発行・購読から提案。トピックの一致だけでは業務上の意味やペイロード互換性は確定しません`,
    contextReason: (s: string) => `サービス「${s}」から提案した業務領域`,
    realizes: "宣言と候補の対応",
    guards: "条件式を含む関数への制約",
    emits: "発行処理を含む関数",
    handles: "購読ハンドラー",
    carries: "トピックとイベントの対応",
    actsOn: (t: string) => `引数の型 \`${t}\``,
  },
  en: {
    typeReason: (k: string, n: string) => `Proposed from the ${k} declaration \`${n}\``,
    entityHint: "has an identifier (id), so probably an Entity",
    voHint: "all properties are readonly or the name denotes a value, so probably a ValueObject",
    unknownHint: "not enough information to decide between Entity and ValueObject",
    httpHandler: (route: string) => `an HTTP handler (${route})`,
    eventHandler: (topic: string) => `an event handler (${topic})`,
    publisher: "a function that publishes events",
    guarded: "a function containing a business-rule condition",
    exported: "an exported function",
    usecaseReason: (n: string, why: string) => `\`${n}\` is ${why}, proposed as a UseCase`,
    ruleName: (fn: string, cond: string) => `${fn}: ${cond}`,
    ruleDef: (fn: string, cond: string, ex: string) => `Rejects \`${fn}\` when \`${cond}\` (${ex})`,
    ruleReason: (method: string) => (method === "assertion" ? "Inferred from an assertion. The business meaning of the condition needs review" : "Inferred from `if (condition) throw`. The business meaning of the condition needs review"),
    eventReason: (topics: string[]) => `Proposed from publish/subscribe of ${topics.join(", ")}. Matching topics alone does not settle business meaning or payload compatibility`,
    contextReason: (s: string) => `Business context proposed from service "${s}"`,
    realizes: "declaration ↔ candidate",
    guards: "condition inside the function",
    emits: "function that publishes",
    handles: "subscription handler",
    carries: "topic ↔ event",
    actsOn: (t: string) => `parameter type \`${t}\``,
  },
};

export function channelId(bus: string | null, topic: string): string {
  return `channel:${bus ?? "-"}:${topic}`;
}

export function httpOperationId(serviceId: string | null, key: string): string {
  return `http:${serviceId ?? "-"}:${key}`;
}

function symEvidence(s: LinkedSymbol, role = "declaration", method: EvidenceMethod = "ast"): EvidenceDraft {
  return {
    role,
    anchor: s.id,
    repoId: s.repoId,
    commit: s.commit,
    path: s.path,
    startLine: s.startLine,
    endLine: s.endLine,
    symbol: s.qualifiedName,
    syntaxHash: null, // a symbol's body may change freely without invalidating what it realizes
    method,
    note: null,
  };
}

function epEvidence(e: Endpoint, s: LinkedSymbol | undefined, role: string): EvidenceDraft[] {
  const method: EvidenceMethod =
    e.kind === "http-request" ? "http-request" : e.kind === "http-serve" ? "http-route" : e.kind === "event-publish" ? "event-publish" : "event-subscribe";
  return e.occurrences.map((o, i) => ({
    role,
    anchor: `${e.id}#${i}`,
    repoId: e.repoId,
    commit: o.commit,
    path: o.path,
    startLine: o.line,
    endLine: o.endLine,
    symbol: s?.qualifiedName ?? null,
    syntaxHash: hash(e.kind, e.key ?? ""),
    method,
    note: e.key,
  }));
}

export function generateProposals(facts: FactSet, locale: Locale = "ja"): { concepts: ConceptProposal[]; relations: RelationProposal[] } {
  const t = T[locale];
  const concepts = new Map<string, ConceptProposal>();
  const relations = new Map<string, RelationProposal>();
  const symById = new Map(facts.symbols.map((s) => [s.id, s]));
  const svcById = new Map(facts.services.map((s) => [s.id, s]));

  const addRelation = (type: RelationType, from: ProposalEnd, to: ProposalEnd, reason: string, evidence: EvidenceDraft[]) => {
    const endKey = (e: ProposalEnd) => ("proposal" in e ? e.proposal : e.node);
    const key = `${type}:${endKey(from)}->${endKey(to)}`;
    const existing = relations.get(key);
    if (existing) {
      for (const ev of evidence) if (!existing.evidence.some((x) => x.anchor === ev.anchor && x.role === ev.role)) existing.evidence.push(ev);
      return;
    }
    relations.set(key, { key, kind: "relation", type, from, to, reason, inputHash: hash(key), evidence: [...evidence] });
  };

  const contextKey = (s: LinkedSymbol | Endpoint | GuardFact) => {
    const sid = "serviceId" in s ? s.serviceId : symById.get(s.symbolId)?.serviceId;
    return sid ? `context:${sid}` : null;
  };

  // ── Contexts (one per service) ──
  for (const svc of facts.services) {
    concepts.set(`context:${svc.id}`, {
      key: `context:${svc.id}`,
      kind: "concept",
      conceptKind: "Context",
      name: svc.name,
      definition: "",
      aliases: [],
      reason: t.contextReason(svc.name),
      score: 0.3,
      contextKey: null,
      family: null,
      inputHash: hash("context", svc.name),
      evidence: [],
    });
  }

  // ── Entity / ValueObject candidates from type declarations ──
  for (const s of facts.symbols) {
    if (!(s.kind === "class" || s.kind === "interface" || s.kind === "type" || s.kind === "enum")) continue;
    if (!s.exported || INFRA_NAMES.test(s.name)) continue;
    if (s.kind !== "enum" && s.kind !== "class" && !(s.members && s.members.length)) continue;
    const members = s.members ?? [];
    const hasId = members.some((m) => m === "id" || m === "uuid" || /^[a-z]+Id$/.test(m) && m.toLowerCase() === s.name.toLowerCase() + "id");
    const allReadonly = members.length > 0 && s.readonlyMembers === members.length;
    let kind: CandidateKind = "Unclassified";
    let hint = t.unknownHint;
    if (hasId) [kind, hint] = ["Entity", t.entityHint];
    else if (s.kind === "enum" || allReadonly || VALUE_NAMES.test(s.name)) [kind, hint] = ["ValueObject", t.voHint];
    const key = `type:${s.id}`;
    const evidence = [symEvidence(s)];
    if (s.doc && s.docLines) evidence.push({ ...symEvidence(s, "jsdoc", "jsdoc"), startLine: s.docLines[0], endLine: s.docLines[1] });
    concepts.set(key, {
      key,
      kind: "concept",
      conceptKind: kind,
      name: s.name,
      definition: s.doc ?? "",
      aliases: [s.name],
      reason: `${t.typeReason(s.kind, s.name)}。${hint}`.replace("。", locale === "ja" ? "。" : ". "),
      score: DTO_NAMES.test(s.name) ? 0.15 : kind === "Unclassified" ? 0.45 : 0.6,
      contextKey: contextKey(s),
      family: null,
      inputHash: hash(s.name, kind),
      evidence,
    });
    addRelation("realizes", { node: s.id, nodeKind: "Symbol" }, { proposal: key }, t.realizes, [symEvidence(s)]);
  }

  // ── UseCase candidates ──
  const guardedSymbols = new Set(facts.guards.map((g) => g.symbolId));
  const usecaseKey = (s: LinkedSymbol) => `usecase:${s.id}`;
  const endpointsBySymbol = new Map<string, Endpoint[]>();
  for (const e of facts.endpoints) {
    const arr = endpointsBySymbol.get(e.symbolId) ?? [];
    arr.push(e);
    endpointsBySymbol.set(e.symbolId, arr);
  }
  for (const s of facts.symbols) {
    if (s.kind === "module" || s.kind === "class" || s.kind === "interface" || s.kind === "type" || s.kind === "enum") continue;
    const eps = endpointsBySymbol.get(s.id) ?? [];
    const serve = eps.find((e) => e.kind === "http-serve");
    const sub = eps.find((e) => e.kind === "event-subscribe");
    let why: string | null = null;
    let score = 0;
    if (serve) [why, score] = [t.httpHandler(serve.key ?? "?"), 0.9];
    else if (sub) [why, score] = [t.eventHandler(sub.topic ?? "?"), 0.85];
    else if (s.roles.includes("publisher")) [why, score] = [t.publisher, 0.6];
    else if (guardedSymbols.has(s.id)) [why, score] = [t.guarded, 0.55];
    else if (s.roles.includes("exported-function") && s.kind === "function") [why, score] = [t.exported, 0.3];
    if (!why) continue;
    const key = usecaseKey(s);
    const evidence = [symEvidence(s)];
    if (s.doc && s.docLines) evidence.push({ ...symEvidence(s, "jsdoc", "jsdoc"), startLine: s.docLines[0], endLine: s.docLines[1] });
    for (const e of eps.filter((e) => e.kind === "http-serve" || e.kind === "event-subscribe")) evidence.push(...epEvidence(e, s, "entrypoint"));
    const routeName = serve?.key && (s.kind === "handler" || /^(GET|POST|PUT|PATCH|DELETE|HEAD|OPTIONS|handler|default)$/.test(s.name)) ? serve.key : null;
    const subName = !routeName && sub?.topic && s.kind === "handler" ? `on ${sub.topic}` : null;
    concepts.set(key, {
      key,
      kind: "concept",
      conceptKind: "UseCase",
      name: routeName ?? subName ?? s.name,
      definition: s.doc ?? "",
      aliases: s.kind === "handler" ? [] : [s.name],
      reason: t.usecaseReason(s.qualifiedName, why),
      score,
      contextKey: contextKey(s),
      family: null,
      inputHash: hash(s.qualifiedName, "UseCase"),
      evidence,
    });
    addRelation("realizes", { node: s.id, nodeKind: "Symbol" }, { proposal: key }, t.realizes, [symEvidence(s)]);
  }

  // ── actsOn: UseCase → Entity/ValueObject via parameter types ──
  const typeByRepoName = new Map<string, LinkedSymbol[]>();
  for (const s of facts.symbols) {
    if (!concepts.has(`type:${s.id}`)) continue;
    const k = `${s.repoId}:${s.name}`;
    typeByRepoName.set(k, [...(typeByRepoName.get(k) ?? []), s]);
  }
  for (const s of facts.symbols) {
    if (!concepts.has(usecaseKey(s))) continue;
    for (const tn of s.paramTypes) {
      const options = typeByRepoName.get(`${s.repoId}:${tn}`) ?? [];
      const sameFile = options.filter((o) => o.path === s.path);
      const target = sameFile.length === 1 ? sameFile[0] : options.length === 1 ? options[0] : null;
      if (!target) continue;
      addRelation("actsOn", { proposal: usecaseKey(s) }, { proposal: `type:${target.id}` }, t.actsOn(tn), [symEvidence(s, "parameter")]);
    }
  }

  // ── BusinessRule candidates from guard clauses ──
  for (const g of facts.guards) {
    const fn = symById.get(g.symbolId);
    const fnName = fn?.qualifiedName ?? g.symbol;
    const key = `rule:${g.id}`;
    const ex = g.throws || g.message || "throw";
    const evidence: EvidenceDraft = {
      role: "condition",
      anchor: `${g.symbolId}`,
      repoId: g.repoId,
      commit: g.commit,
      path: g.path,
      startLine: g.startLine,
      endLine: g.endLine,
      symbol: fnName,
      syntaxHash: g.syntaxHash,
      method: g.method,
      note: g.rejectWhen,
    };
    concepts.set(key, {
      key,
      kind: "concept",
      conceptKind: "BusinessRule",
      name: t.ruleName(fn?.name ?? fnName, g.rejectWhen),
      definition: t.ruleDef(fnName, g.rejectWhen, ex),
      aliases: [],
      reason: t.ruleReason(g.method),
      score: 0.8,
      contextKey: contextKey(g),
      family: `rule-family:${g.symbolId}`,
      inputHash: g.syntaxHash,
      evidence: [evidence],
    });
    if (fn && concepts.has(usecaseKey(fn))) {
      addRelation("guards", { proposal: key }, { proposal: usecaseKey(fn) }, t.guards, [{ ...evidence, role: "condition" }]);
    }
  }

  // ── DomainEvent candidates: one per (bus, topic family) ──
  const eventEndpoints = facts.endpoints.filter((e) => (e.kind === "event-publish" || e.kind === "event-subscribe") && e.topic && e.key);
  const families = new Map<string, Endpoint[]>();
  for (const e of eventEndpoints) {
    const fam = `${e.bus ?? "-"}:${topicFamily(e.topic!)}`;
    families.set(fam, [...(families.get(fam) ?? []), e]);
  }
  for (const [fam, eps] of sortBy([...families.entries()], ([k]) => k)) {
    const key = `event:${fam}`;
    const topics = [...new Set(eps.map((e) => e.topic!))].sort();
    const ctx = eps.find((e) => e.kind === "event-publish") ?? eps[0];
    concepts.set(key, {
      key,
      kind: "concept",
      conceptKind: "DomainEvent",
      name: topicFamily(topics[0]),
      definition: "",
      aliases: topics,
      reason: t.eventReason(topics),
      score: 0.75,
      contextKey: ctx.serviceId ? `context:${ctx.serviceId}` : null,
      family: null,
      inputHash: hash(fam),
      evidence: eps.flatMap((e) => epEvidence(e, symById.get(e.symbolId), e.kind === "event-publish" ? "publish" : "subscribe")),
    });
    for (const e of eps) {
      const ch = channelId(e.bus, e.topic!);
      addRelation("carries", { node: ch, nodeKind: "EventChannel" }, { proposal: key }, t.carries, epEvidence(e, symById.get(e.symbolId), "topic"));
      const sym = symById.get(e.symbolId);
      if (sym && concepts.has(usecaseKey(sym))) {
        addRelation(e.kind === "event-publish" ? "emits" : "handles", { proposal: usecaseKey(sym) }, { proposal: key }, e.kind === "event-publish" ? t.emits : t.handles, epEvidence(e, sym, e.kind === "event-publish" ? "publish" : "subscribe"));
      }
    }
  }

  // Drop contexts for services with nothing proposed in them.
  const usedContexts = new Set([...concepts.values()].map((c) => c.contextKey).filter(Boolean));
  for (const svc of facts.services) if (!usedContexts.has(`context:${svc.id}`)) concepts.delete(`context:${svc.id}`);
  void svcById;

  return {
    concepts: sortBy([...concepts.values()], (c) => c.key),
    relations: sortBy([...relations.values()], (r) => r.key),
  };
}
