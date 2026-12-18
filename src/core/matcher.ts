/**
 * Cross-repository contract matching (SPEC §4.2). A pure, order-independent function of all
 * registered endpoints and service settings, so the result never depends on the order in
 * which repositories were registered or analyzed (AC-01, AC-02, AC-12).
 */
import type { Endpoint, EndpointStatus, Service } from "./model.ts";
import { hash, sortBy, stableJson } from "./util.ts";

export const MATCH_RULES_VERSION = "match/2";

export interface ConnectionCandidate {
  id: string;
  kind: "http" | "event";
  contract: string;
  from: Endpoint;
  to: Endpoint;
  matchedBy: "exact" | "path-template";
  config: Record<string, unknown>;
}

export interface MatchResult {
  candidates: ConnectionCandidate[];
  status: Map<string, { status: EndpointStatus; reason: string | null; options?: string[] }>;
}

export function normalizeHost(h: string): string {
  return h.trim().toLowerCase().replace(/\/+$/, "");
}

function hostMatches(configured: string, origin: string): boolean {
  const c = normalizeHost(configured);
  if (/^https?:\/\//.test(c)) return c === origin;
  return origin.replace(/^https?:\/\//, "") === c;
}

function templateMatch(servePath: string, reqPath: string): boolean {
  const a = servePath.split("/");
  const b = reqPath.split("/");
  if (a.length !== b.length) return false;
  return a.every((seg, i) => seg === b[i] || (seg === "{}" && b[i] !== ""));
}

export function connectionId(kind: string, fromEndpoint: string, toEndpoint: string, contract: string): string {
  return "cn_" + hash(kind, fromEndpoint, toEndpoint, contract);
}

export function matchContracts(endpoints: Endpoint[], services: Service[]): MatchResult {
  const status: MatchResult["status"] = new Map();
  const candidates: ConnectionCandidate[] = [];
  const svcById = new Map(services.map((s) => [s.id, s]));
  const sorted = sortBy(endpoints, (e) => e.id);

  for (const e of sorted) status.set(e.id, { status: e.status, reason: e.reason });

  // ── HTTP ──
  const serves = sorted.filter((e) => e.kind === "http-serve" && e.key && e.status !== "unresolved");
  const matchedServes = new Set<string>();
  for (const req of sorted.filter((e) => e.kind === "http-request")) {
    if (req.status === "unresolved" || !req.key || !req.origin) continue;
    const owners = services.filter((s) => s.hosts.some((h) => hostMatches(h, req.origin!)));
    if (owners.length === 0) {
      status.set(req.id, {
        status: "config-missing",
        reason: `宛先 ${req.origin} に対応するサービスが未設定です / no service is mapped to ${req.origin}`,
      });
      continue;
    }
    const ownerIds = new Set(owners.map((s) => s.id));
    const pool = serves.filter((s) => s.serviceId && ownerIds.has(s.serviceId));
    const sameMethod = (s: Endpoint) => s.method === req.method || s.method === "ALL";
    let matches = pool.filter((s) => sameMethod(s) && s.httpPath === req.httpPath);
    let matchedBy: ConnectionCandidate["matchedBy"] = "exact";
    if (matches.length === 0) {
      matches = pool.filter((s) => sameMethod(s) && templateMatch(s.httpPath!, req.httpPath!));
      matchedBy = "path-template";
    }
    if (matches.length === 0) {
      const samePath = pool.filter((s) => s.httpPath === req.httpPath);
      status.set(req.id, {
        status: "no-match",
        reason: samePath.length
          ? `同じパスはあるがメソッドが異なります (${samePath.map((s) => s.method).join(", ")}) / path exists with a different method`
          : `${owners.map((o) => o.name).join(", ")} に ${req.key} の提供先がありません / no provider for ${req.key}`,
      });
      continue;
    }
    if (matches.length > 1) {
      status.set(req.id, {
        status: "ambiguous",
        reason: `提供先が ${matches.length} 件あるため自動選択しません / ${matches.length} providers match; not choosing automatically`,
        options: matches.map((m) => m.id),
      });
      continue;
    }
    const to = matches[0];
    matchedServes.add(to.id);
    status.set(req.id, { status: "matched", reason: null });
    const svc = svcById.get(to.serviceId!);
    candidates.push({
      id: connectionId("http", req.id, to.id, `${req.key}@${to.serviceId}`),
      kind: "http",
      contract: req.key,
      from: req,
      to,
      matchedBy,
      config: { service: svc?.name ?? to.serviceId, serviceId: to.serviceId, hosts: svc?.hosts ?? [], origin: req.origin, rules: MATCH_RULES_VERSION },
    });
  }
  for (const s of serves) {
    if (matchedServes.has(s.id)) status.set(s.id, { status: "matched", reason: null });
    else status.set(s.id, { status: "no-match", reason: "このルートを呼び出す登録済みリポジトリはありません / no registered caller" });
  }

  // ── Events ──
  const subs = sorted.filter((e) => e.kind === "event-subscribe" && e.key && e.status !== "unresolved");
  const pubs = sorted.filter((e) => e.kind === "event-publish" && e.key && e.status !== "unresolved");
  const matchedSubs = new Set<string>();
  for (const s of subs) {
    if (!s.bus) status.set(s.id, { status: "config-missing", reason: "イベントバスが未設定です / no event bus configured for this service" });
  }
  for (const p of pubs) {
    if (!p.bus) {
      status.set(p.id, { status: "config-missing", reason: "イベントバスが未設定です / no event bus configured for this service" });
      continue;
    }
    const targets = subs.filter((s) => s.bus === p.bus && s.key === p.key);
    if (targets.length === 0) {
      const otherBus = subs.filter((s) => s.key === p.key && s.bus && s.bus !== p.bus);
      status.set(p.id, {
        status: "no-match",
        reason: otherBus.length
          ? `同じトピックの購読は別のバスにあります (${[...new Set(otherBus.map((s) => s.bus))].join(", ")}) / subscribers exist on another bus`
          : `${p.bus} 上に ${p.key} の購読がありません / no subscriber for ${p.key} on ${p.bus}`,
      });
      continue;
    }
    status.set(p.id, { status: "matched", reason: null });
    for (const t of targets) {
      matchedSubs.add(t.id);
      candidates.push({
        id: connectionId("event", p.id, t.id, `${p.bus}:${p.key}`),
        kind: "event",
        contract: p.key!,
        from: p,
        to: t,
        matchedBy: "exact",
        config: { bus: p.bus, rules: MATCH_RULES_VERSION },
      });
    }
  }
  for (const s of subs) {
    if (!s.bus) continue;
    if (matchedSubs.has(s.id)) status.set(s.id, { status: "matched", reason: null });
    else {
      const versions = pubs.filter((p) => p.bus === s.bus && p.key && sameFamily(p.key, s.key!));
      status.set(s.id, {
        status: "no-match",
        reason: versions.length
          ? `発行されているのは ${versions.map((v) => v.key).join(", ")} です / only ${versions.map((v) => v.key).join(", ")} is published`
          : `${s.bus} 上に ${s.key} の発行がありません / nothing publishes ${s.key} on ${s.bus}`,
      });
    }
  }

  return { candidates: sortBy(candidates, (c) => c.id), status };
}

/** "orders.confirmed.v1" and "orders.confirmed.v2" belong to the same event family. */
export function topicFamily(topic: string): string {
  return topic.replace(/([._:\-/])v\d+$/i, "").replace(/@v?\d+$/i, "");
}

function sameFamily(a: string, b: string): boolean {
  return topicFamily(a) === topicFamily(b);
}

export function configFingerprint(services: Service[]): string {
  return hash(stableJson(sortBy(services, (s) => s.id).map((s) => ({ id: s.id, root: s.rootDir, hosts: [...s.hosts].sort(), bus: s.bus }))));
}
