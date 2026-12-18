import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { Workspace } from "../src/core/workspace.ts";
import { createSpecSample, SPEC_SETTINGS } from "../src/demo/samples.ts";
import type { Row } from "../src/core/db.ts";

export type RepoName = "storefront" | "orders" | "warehouse";

export function tempDir(prefix = "otoro-test-"): string {
  return mkdtempSync(join(tmpdir(), prefix));
}

export async function setupSpec(order: RepoName[] = ["storefront", "orders", "warehouse"], opts: { analyze?: boolean } = {}) {
  const root = tempDir();
  const paths = createSpecSample(join(root, "repos"));
  const ws = Workspace.open(join(root, "ws"), { create: true });
  const ids = {} as Record<RepoName, string>;
  for (const name of order) {
    const { repo } = await ws.addRepo({ path: paths[name], hosts: SPEC_SETTINGS[name].hosts, bus: SPEC_SETTINGS[name].bus });
    ids[name] = repo.id;
  }
  if (opts.analyze !== false) await ws.analyze();
  return { root, paths, ws, ids, cleanup: () => (ws.close(), rmSync(root, { recursive: true, force: true })) };
}

export function repoName(ws: Workspace, id: string) {
  return ws.getRepo(id).name;
}

/** Connection candidates described without generated IDs. */
export function connectionSignature(ws: Workspace) {
  return ws
    .connections()
    .map((c) => `${c.kind}|${c.contract}|${repoName(ws, c.fromRepoId)}:${c.fromSymbol}|${repoName(ws, c.toRepoId)}:${c.toSymbol}`)
    .sort();
}

export function conceptByName(ws: Workspace, name: string, kind?: string) {
  const c = ws.concepts({ includeRejected: true }).find((x) => x.name === name && (!kind || x.kind === kind));
  if (!c) throw new Error(`concept not found: ${name}`);
  return c;
}

export function symbolId(ws: Workspace, repoId: string, qualifiedName: string) {
  const r = ws.store.get<Row>("SELECT id FROM symbols WHERE repo_id = ? AND qualified_name = ?", repoId, qualifiedName);
  if (!r) throw new Error(`symbol not found: ${qualifiedName}`);
  return String(r.id);
}

/**
 * Review the spec scenario the way a person would (SPEC §1 step 3):
 * name the contexts, accept rule / use cases with Japanese names and aliases, accept
 * implementations and both connections.
 */
export function acceptSpecScenario(ws: Workspace, ids: Record<RepoName, string>) {
  const ctx = (svcRepo: RepoName, name: string) => {
    const svc = ws.listServices(ids[svcRepo])[0];
    const c = ws.concepts().find((x) => x.kind === "Context" && x.name === svc.name)!;
    return ws.acceptConcept(c.id, { name });
  };
  const ordersCtx = ctx("orders", "受注");
  const storeCtx = ctx("storefront", "購買");
  const whCtx = ctx("warehouse", "物流");

  const confirm = conceptByName(ws, "confirmOrder", "UseCase");
  const uc = ws.acceptConcept(confirm.id, { name: "注文確定", definition: "受け付けた注文を確定する", aliases: ["confirmOrder"], contextId: ordersCtx.id });
  const rule = ws.concepts().find((c) => c.kind === "BusinessRule")!;
  const ruleAccepted = ws.acceptConcept(rule.id, { name: "支払条件", definition: "注文確定には支払済みであることが必要", contextId: ordersCtx.id });
  const guards = ws.relations({ type: "guards" }).find((r) => r.fromId === rule.id)!;
  ws.acceptRelation(guards.id);

  const checkout = ws.acceptConcept(conceptByName(ws, "checkout", "UseCase").id, { name: "購入手続き", aliases: ["checkout"], contextId: storeCtx.id });
  const reserve = ws.acceptConcept(conceptByName(ws, "reserveStock", "UseCase").id, { name: "在庫引当", aliases: ["reserveStock"], contextId: whCtx.id });

  for (const r of ws.relations({ type: "realizes", status: ["candidate"] })) {
    if ([uc.id, checkout.id, reserve.id].includes(r.toId)) ws.acceptRelation(r.id);
  }
  for (const c of ws.connections({ status: ["candidate"] })) ws.acceptConnection(c.id);
  return { ordersCtx, storeCtx, whCtx, uc, rule: ruleAccepted, checkout, reserve };
}

export function dumpFacts(ws: Workspace) {
  const q = (sql: string) => ws.store.all<Row>(sql);
  return {
    symbols: q("SELECT id, repo_id, service_id, path, kind, name, qualified_name, signature, start_line, end_line, exported, doc, commit_sha, syntax_hash, extra_json FROM symbols ORDER BY id"),
    calls: q("SELECT repo_id, from_symbol, to_symbol, path, line FROM calls ORDER BY from_symbol, to_symbol, path, line"),
    endpoints: q("SELECT * FROM endpoints ORDER BY id"),
    guards: q("SELECT * FROM guards ORDER BY id"),
    unresolved: q("SELECT * FROM unresolved ORDER BY repo_id, path, line, kind, detail"),
    connections: q("SELECT id, kind, contract, from_endpoint, to_endpoint, from_symbol, to_symbol, status, freshness FROM connections ORDER BY id"),
  };
}
