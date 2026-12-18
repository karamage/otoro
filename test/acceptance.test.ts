/**
 * SPEC §6 acceptance criteria AC-01 … AC-12, run against real Git repositories built from
 * the three files in docs/graphify.md §4.
 */
import { describe, expect, it } from "vitest";
import { execFileSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync, renameSync } from "node:fs";
import { join } from "node:path";
import { Workspace } from "../src/core/workspace.ts";
import { SearchIndex } from "../src/core/search.ts";
import { analyzeImpact } from "../src/core/impact.ts";
import { codeAnnotations, connectionDetail, repoMap } from "../src/core/views.ts";
import { exportOntology } from "../src/core/exporter.ts";
import { commitFiles } from "../src/demo/gitfixture.ts";
import { SPEC_FILES } from "../src/demo/samples.ts";
import { acceptSpecScenario, conceptByName, connectionSignature, dumpFacts, setupSpec, symbolId, tempDir, type RepoName } from "./helpers.ts";

function permutations<T>(xs: T[]): T[][] {
  if (xs.length <= 1) return [xs];
  return xs.flatMap((x, i) => permutations([...xs.slice(0, i), ...xs.slice(i + 1)]).map((p) => [x, ...p]));
}

describe("AC-01 registration order does not matter", () => {
  it("keeps three index.ts files and yields the same connection candidates for all 6 orders", async () => {
    const signatures: string[] = [];
    for (const order of permutations<RepoName>(["storefront", "orders", "warehouse"])) {
      const { ws, cleanup } = await setupSpec(order);
      try {
        const files = new SearchIndex(ws).search("index.ts", { types: ["file"] });
        expect(files.map((f) => f.repoName).sort()).toEqual(["orders", "storefront", "warehouse"]);
        signatures.push(JSON.stringify(connectionSignature(ws)));
      } finally {
        cleanup();
      }
    }
    expect(new Set(signatures).size).toBe(1);
    expect(JSON.parse(signatures[0])).toEqual([
      "event|orders.confirmed.v1|orders:confirmOrder|warehouse:reserveStock",
      "http|POST /orders/confirm|storefront:checkout|orders:confirmOrder",
    ]);
  });
});

describe("AC-02 analyzing one repository first, then adding the rest", () => {
  it("keeps the lone publish, then finds exactly one HTTP and one event connection", async () => {
    const { ws, paths, cleanup } = await setupSpec(["orders"]);
    try {
      const pub = ws.endpoints().find((e) => e.kind === "event-publish")!;
      expect(pub.key).toBe("orders.confirmed.v1");
      expect(pub.status).toBe("no-match");
      expect(ws.connections()).toHaveLength(0);

      const { repo: sf } = await ws.addRepo({ path: paths.storefront });
      const { repo: wh } = await ws.addRepo({ path: paths.warehouse, bus: "commerce" });
      await ws.analyze([sf.id, wh.id]);

      const conns = ws.connections();
      expect(conns.filter((c) => c.kind === "http")).toHaveLength(1);
      expect(conns.filter((c) => c.kind === "event")).toHaveLength(1);
      expect(conns.filter((c) => c.fromRepoId === sf.id && c.toRepoId === wh.id)).toHaveLength(0);
      const map = repoMap(ws);
      expect(map.edges.find((e) => e.from === sf.id && e.to === wh.id)).toBeUndefined();
    } finally {
      cleanup();
    }
  });
});

describe("AC-03 connection details", () => {
  it("shows both ends with line numbers and commit SHAs", async () => {
    const { ws, paths, ids, cleanup } = await setupSpec();
    try {
      const head = (p: string) => execFileSync("git", ["-C", p, "rev-parse", "HEAD"], { encoding: "utf8" }).trim();
      const http = ws.connections().find((c) => c.kind === "http")!;
      const hd = connectionDetail(ws, http.id);
      expect(hd.fromRepo).toBe("storefront");
      expect(hd.from.map((e) => [e.path, e.startLine, e.commit])).toEqual([["index.ts", 2, head(paths.storefront)]]);
      expect(hd.to.map((e) => [e.path, e.startLine, e.commit])).toEqual([["index.ts", 8, head(paths.orders)]]);

      const ev = ws.connections().find((c) => c.kind === "event")!;
      const ed = connectionDetail(ws, ev.id);
      expect(ed.from.map((e) => [e.repoId, e.path, e.startLine, e.commit])).toEqual([[ids.orders, "index.ts", 6, head(paths.orders)]]);
      expect(ed.to.map((e) => [e.repoId, e.path, e.startLine, e.commit])).toEqual([[ids.warehouse, "index.ts", 4, head(paths.warehouse)]]);
    } finally {
      cleanup();
    }
  });
});

describe("AC-04 definitions survive a restart and link both ways", () => {
  it("opens the same concept by Japanese name and alias, and navigates rule ⇄ code", async () => {
    const { ws, root, ids, cleanup } = await setupSpec();
    try {
      const { uc, rule } = acceptSpecScenario(ws, ids);
      ws.close();
      const reopened = Workspace.open(join(root, "ws"));
      try {
        expect(reopened.findConcept("注文確定")?.id).toBe(uc.id);
        expect(reopened.findConcept("confirmOrder")?.id).toBe(uc.id);
        const index = new SearchIndex(reopened);
        expect(index.search("注文確定")[0].id).toBe(uc.id);
        expect(index.search("confirmOrder")[0].id).toBe(uc.id);

        // rule → code
        const ev = reopened.evidenceFor("concept", rule.id).find((e) => e.role === "condition")!;
        expect([ev.repoId, ev.path, ev.startLine]).toEqual([ids.orders, "index.ts", 5]);
        // code → rule
        const notes = codeAnnotations(reopened, ids.orders, "index.ts").annotations.filter((a) => a.evidence.startLine <= 5 && a.evidence.endLine >= 5);
        expect(notes.some((a) => a.owner.id === rule.id && a.owner.label === "支払条件")).toBe(true);
        expect(reopened.getConcept(rule.id).definition).toBe("注文確定には支払済みであることが必要");
      } finally {
        reopened.close();
      }
    } finally {
      cleanup();
    }
  });
});

describe("AC-05 homonyms and type constraints", () => {
  it("does not merge Order across contexts and rejects Entity → UseCase guards with a reason", async () => {
    const { ws, paths, ids, cleanup } = await setupSpec();
    try {
      commitFiles(paths.warehouse, { "order.ts": "export class Order {\n  constructor(public id: string, public destination: string) {}\n}\n" }, "logistics order");
      await ws.analyze([ids.warehouse]);
      const orders = ws.concepts().filter((c) => c.name === "Order");
      expect(orders).toHaveLength(2);
      expect(new Set(orders.map((o) => o.id)).size).toBe(2);
      const logistics = orders.find((o) => o.kind === "Entity")!; // has an id
      expect(logistics).toBeDefined();

      const usecase = conceptByName(ws, "confirmOrder", "UseCase");
      expect(() => ws.createRelation({ fromId: logistics.id, type: "guards", toId: usecase.id })).toThrowError(/guards は BusinessRule → UseCase/);
      try {
        ws.createRelation({ fromId: logistics.id, type: "guards", toId: usecase.id });
      } catch (e) {
        expect((e as { code: string }).code).toBe("type-constraint");
      }
      expect(ws.relations({ type: "guards" }).filter((r) => r.fromId === logistics.id)).toHaveLength(0);
    } finally {
      cleanup();
    }
  });
});

describe("AC-06 ambiguity and fan-out", () => {
  it("holds an ambiguous HTTP provider, proposes each subscriber, and excludes another bus", async () => {
    const { ws, root, cleanup } = await setupSpec();
    try {
      const replica = join(root, "repos", "orders-replica");
      commitFiles(replica, { "index.ts": SPEC_FILES.orders }, "replica");
      await ws.addRepo({ path: replica, hosts: ["https://orders.example.test"] });
      const notifications = join(root, "repos", "notifications");
      commitFiles(notifications, { "index.ts": 'export function notifyCustomer(e: unknown) {}\nbus.subscribe("orders.confirmed.v1", notifyCustomer);\n' }, "notifications");
      const { repo: notif } = await ws.addRepo({ path: notifications, bus: "commerce" });
      await ws.analyze();

      expect(ws.connections().filter((c) => c.kind === "http")).toHaveLength(0);
      const req = ws.endpoints().find((e) => e.kind === "http-request")!;
      expect(req.status).toBe("ambiguous");

      const events = ws.connections().filter((c) => c.kind === "event" && c.fromSymbol === "confirmOrder");
      // orders and orders-replica both publish; warehouse + notifications subscribe on "commerce"
      const subscribers = new Set(events.map((e) => e.toSymbol));
      expect(subscribers).toEqual(new Set(["reserveStock", "notifyCustomer"]));
      expect(events.filter((e) => e.fromRepoId === ws.findRepo("orders").id)).toHaveLength(2);

      const svc = ws.listServices(notif.id)[0];
      ws.updateService(svc.id, { bus: "marketing" });
      const after = ws.connections().filter((c) => c.kind === "event");
      expect(after.some((c) => c.toSymbol === "notifyCustomer")).toBe(false);
      expect(after.some((c) => c.toSymbol === "reserveStock")).toBe(true);
    } finally {
      cleanup();
    }
  });
});

describe("AC-07 impact of 注文確定", () => {
  it("reaches 購入手続き upstream and 在庫引当 downstream with evidence, and terminates on cycles", async () => {
    const { ws, ids, cleanup } = await setupSpec();
    try {
      const { uc } = acceptSpecScenario(ws, ids);
      const r = analyzeImpact(ws, "注文確定");
      expect(r.start.id).toBe(uc.id);
      const byLabel = Object.fromEntries(r.hits.filter((h) => h.node.type === "symbol").map((h) => [h.node.label, h]));
      expect(byLabel.checkout.direction).toBe("caller");
      expect(byLabel.checkout.concepts.map((c) => c.name)).toContain("購入手続き");
      expect(byLabel.reserveStock.direction).toBe("downstream");
      expect(byLabel.reserveStock.concepts.map((c) => c.name)).toContain("在庫引当");
      const httpStep = byLabel.checkout.path.find((s) => s.via === "http")!;
      expect(httpStep.evidence.map((e) => `${e.path}:${e.line}`).sort()).toEqual(["index.ts:2", "index.ts:8"]);
      const eventStep = byLabel.reserveStock.path.find((s) => s.via === "event")!;
      expect(eventStep.evidence.map((e) => `${e.path}:${e.line}`).sort()).toEqual(["index.ts:4", "index.ts:6"]);

      // A manual dependency cycle must not loop forever.
      const svc = (n: RepoName) => ws.listServices(ids[n])[0].id;
      ws.createRelation({ fromId: svc("orders"), type: "dependsOn", toId: svc("warehouse"), reason: "在庫照会" });
      ws.createRelation({ fromId: svc("warehouse"), type: "dependsOn", toId: svc("orders"), reason: "注文照会" });
      const cyc = analyzeImpact(ws, uc.id, { maxDepth: 10 });
      expect(cyc.hits.some((h) => h.node.label === "reserveStock")).toBe(true);
      expect(cyc.hits.some((h) => h.node.type === "service")).toBe(true);
    } finally {
      cleanup();
    }
  });
});

describe("AC-08 one side moves to v2", () => {
  it("marks the old connection for review, leaves both ends unmatched and drops the warehouse from normal paths", async () => {
    const { ws, paths, ids, cleanup } = await setupSpec();
    try {
      const { uc, rule } = acceptSpecScenario(ws, ids);
      const evConn = ws.connections().find((c) => c.kind === "event")!;
      commitFiles(paths.orders, { "index.ts": SPEC_FILES.orders.replace("orders.confirmed.v1", "orders.confirmed.v2") }, "v2");
      const [res] = await ws.analyze([ids.orders]);
      expect(res.ok).toBe(true);

      const old = ws.getConnection(evConn.id);
      expect(old.status).toBe("accepted");
      expect(old.freshness).toBe("stale");
      const pub = ws.endpoints({ repoId: ids.orders }).find((e) => e.kind === "event-publish")!;
      const sub = ws.endpoints({ repoId: ids.warehouse }).find((e) => e.kind === "event-subscribe")!;
      expect([pub.key, pub.status]).toEqual(["orders.confirmed.v2", "no-match"]);
      expect([sub.key, sub.status]).toEqual(["orders.confirmed.v1", "no-match"]);

      const impact = analyzeImpact(ws, uc.id);
      expect(impact.hits.some((h) => h.node.label === "reserveStock")).toBe(false);
      expect(impact.hits.some((h) => h.node.label === "checkout")).toBe(true);
      expect(impact.stale.connections.map((c) => c.id)).toContain(evConn.id);
      expect(impact.complete).toBe(false);

      // definitions and decision history are kept
      expect(ws.getConcept(rule.id).definition).toBe("注文確定には支払済みであることが必要");
      expect(ws.history("connection", evConn.id).map((h) => h.op)).toContain("accept");
      void symbolId;
    } finally {
      cleanup();
    }
  });
});

describe("AC-09 rejections stick; moved lines only move evidence", () => {
  it("does not re-propose, only updates positions on blank lines, and re-proposes when the condition changes", async () => {
    const { ws, paths, ids, cleanup } = await setupSpec();
    try {
      const rule = ws.concepts().find((c) => c.kind === "BusinessRule")!;
      ws.rejectConcept(rule.id, "テスト用の却下");
      const countBefore = ws.concepts({ includeRejected: true }).length;
      await ws.analyze([ids.orders], { full: true });
      await ws.analyze([ids.orders], { full: true });
      expect(ws.concepts({ includeRejected: true })).toHaveLength(countBefore);
      expect(ws.concepts({ kind: ["BusinessRule"] })).toHaveLength(0);
      expect(ws.getConcept(rule.id).status).toBe("rejected");

      commitFiles(paths.orders, { "index.ts": "\n" + SPEC_FILES.orders }, "blank line");
      await ws.analyze([ids.orders]);
      expect(ws.concepts({ includeRejected: true })).toHaveLength(countBefore);
      expect(ws.getConcept(rule.id).status).toBe("rejected");
      const ev = ws.evidenceFor("concept", rule.id).find((e) => e.role === "condition")!;
      expect(ev.startLine).toBe(6);
      expect(ev.state).toBe("valid");
      const conn = ws.connections().find((c) => c.kind === "event")!;
      expect(ws.evidenceFor("connection", conn.id).find((e) => e.role === "from")!.startLine).toBe(7);

      commitFiles(paths.orders, { "index.ts": "\n" + SPEC_FILES.orders.replace("!order.paid", "!order.paid || order.cancelled") }, "condition changed");
      await ws.analyze([ids.orders]);
      const again = ws.getConcept(rule.id);
      expect(again.status).toBe("candidate");
      expect(ws.history("concept", rule.id).map((h) => h.op)).toEqual(expect.arrayContaining(["reject", "reproposed"]));
      expect(ws.concepts({ kind: ["BusinessRule"] })).toHaveLength(1);
    } finally {
      cleanup();
    }
  });
});

describe("AC-10 interruptions never corrupt the published result", () => {
  it("survives cancellation, syntax errors, a moved repository and unregistration", async () => {
    const { ws, root, paths, ids, cleanup } = await setupSpec();
    try {
      const baseline = JSON.stringify(dumpFacts(ws));
      const baseConns = connectionSignature(ws);

      // 1. cancellation
      const ac = new AbortController();
      ac.abort();
      commitFiles(paths.warehouse, { "extra.ts": "export function audit() {}\n" }, "extra");
      const [cancelled] = await ws.analyze([ids.warehouse], { signal: ac.signal, full: true }).then((r) => (r.length ? r : [{ status: "cancelled" }]));
      expect(cancelled.status).toBe("cancelled");
      const ac2 = new AbortController();
      const p = ws.analyze([ids.warehouse], { signal: ac2.signal, full: true, onProgress: (pr) => pr.phase === "list" && ac2.abort() });
      const [mid] = await p;
      expect(mid.status).toBe("cancelled");
      expect(JSON.stringify(dumpFacts(ws))).toBe(baseline);

      // 2. syntax error
      commitFiles(paths.warehouse, { "broken.ts": "export function (\n" }, "broken");
      const [failed] = await ws.analyze([ids.warehouse]);
      expect(failed.status).toBe("failed");
      expect(failed.errors[0]).toMatchObject({ path: "broken.ts", line: 1 });
      expect(ws.getRepo(ids.warehouse).status).toBe("failed");
      expect(JSON.stringify(dumpFacts(ws))).toBe(baseline);
      expect(connectionSignature(ws)).toEqual(baseConns);
      commitFiles(paths.warehouse, { "broken.ts": null, "extra.ts": null }, "fix");

      // 3. move the repository and reconnect with the same ID
      const moved = join(root, "repos", "warehouse-moved");
      renameSync(paths.warehouse, moved);
      await ws.checkUpdates();
      expect(ws.getRepo(ids.warehouse).status).toBe("unreachable");
      const [unreachable] = await ws.analyze([ids.warehouse]);
      expect(unreachable.ok).toBe(false);
      expect(connectionSignature(ws)).toEqual(baseConns);
      const relocated = await ws.relocateRepo(ids.warehouse, moved);
      expect(relocated.id).toBe(ids.warehouse);
      const [ok] = await ws.analyze([ids.warehouse]);
      expect(ok.ok).toBe(true);
      expect(connectionSignature(ws)).toEqual(baseConns);

      // 4. unregister
      const impact = ws.removalImpact(ids.warehouse);
      expect(impact.connections).toBe(1);
      ws.removeRepo(ids.warehouse);
      const map = repoMap(ws);
      expect(map.repos.map((r) => r.name).sort()).toEqual(["orders", "storefront"]);
      expect(map.edges.every((e) => e.from !== ids.warehouse && e.to !== ids.warehouse)).toBe(true);
      expect(ws.connections().some((c) => c.toRepoId === ids.warehouse)).toBe(false);
      expect(ws.history("repo", ids.warehouse).map((h) => h.op)).toContain("unregister");
    } finally {
      cleanup();
    }
  });
});

describe("AC-11 local-only operation, export and restore", () => {
  it("never writes to registered repositories; exports without source or absolute paths; restores from backup", async () => {
    const { ws, root, paths, ids, cleanup } = await setupSpec();
    try {
      const snapshot = (p: string) => ({
        head: execFileSync("git", ["-C", p, "rev-parse", "HEAD"], { encoding: "utf8" }),
        status: execFileSync("git", ["-C", p, "status", "--porcelain", "--ignored"], { encoding: "utf8" }),
        files: readdirSync(p).sort(),
      });
      const before = Object.fromEntries(Object.entries(paths).map(([k, p]) => [k, snapshot(p)]));
      const { uc, rule } = acceptSpecScenario(ws, ids);
      await ws.analyze(undefined, { full: true });

      const exported = exportOntology(ws);
      const text = JSON.stringify(exported);
      expect(exported.format).toBe("otoro.ontology/v1");
      expect(exported.concepts.some((c) => c.name === "支払条件")).toBe(true);
      expect(text).not.toContain(root);
      expect(text).not.toContain("inventory.reserve");
      expect(text).not.toContain("payment required");

      const backup = join(tempDir(), "backup.db");
      ws.backup(backup);
      expect(existsSync(backup)).toBe(true);
      const restored = Workspace.restore(backup, join(tempDir(), "restored"));
      try {
        expect(restored.getConcept(rule.id).definition).toBe("注文確定には支払済みであることが必要");
        expect(restored.findConcept("confirmOrder")?.id).toBe(uc.id);
        expect(restored.history("concept", rule.id).some((h) => h.op === "accept")).toBe(true);
        const ev = restored.evidenceFor("concept", rule.id)[0];
        const src = await restored.readSource(ids.orders, ev.commit, ev.path);
        expect(src.ok && src.content.split("\n")[ev.startLine - 1]).toContain("!order.paid");
      } finally {
        restored.close();
      }
      const after = Object.fromEntries(Object.entries(paths).map(([k, p]) => [k, snapshot(p)]));
      expect(after).toEqual(before);
      void readFileSync;
    } finally {
      cleanup();
    }
  });
});

describe("AC-12 incremental equals full", () => {
  it("produces identical facts and candidates from an incremental and a full analysis of the same SHA", async () => {
    const { ws, paths, cleanup } = await setupSpec();
    try {
      commitFiles(paths.orders, { "payments.ts": 'import { confirmOrder } from "./index";\nexport function settle(o: any) {\n  confirmOrder(o);\n}\n' }, "add");
      await ws.analyze();
      commitFiles(paths.orders, { "payments.ts": null, "refunds.ts": 'export function refund(o: { paid: boolean }) {\n  if (o.paid === false) throw new Error("not paid");\n}\n' }, "change + delete");
      commitFiles(paths.warehouse, { "index.ts": SPEC_FILES.warehouse.replace("reserveStock", "reserveInventory").replace("reserveStock", "reserveInventory") }, "rename");
      await ws.analyze();
      const incremental = dumpFacts(ws);
      await ws.analyze(undefined, { full: true });
      const full = dumpFacts(ws);
      expect(full).toEqual(incremental);

      // A brand-new workspace analyzing the same SHAs agrees too (modulo generated repo IDs).
      const fresh = await setupSpec(["storefront", "orders", "warehouse"], { analyze: false });
      try {
        for (const [name, id] of Object.entries(fresh.ids)) {
          fresh.ws.store.run("UPDATE repos SET path = ?, real_path = ? WHERE id = ?", (paths as Record<string, string>)[name], (paths as Record<string, string>)[name], id);
        }
        await fresh.ws.analyze(undefined, { full: true });
        expect(connectionSignature(fresh.ws)).toEqual(connectionSignature(ws));
        const norm = (w: Workspace) => dumpFacts(w).symbols.map((s) => `${w.getRepo(String(s.repo_id)).name}:${s.path}:${s.kind}:${s.qualified_name}:${s.start_line}-${s.end_line}:${s.syntax_hash}`).sort();
        expect(norm(fresh.ws)).toEqual(norm(ws));
      } finally {
        fresh.cleanup();
      }
    } finally {
      cleanup();
    }
  });
});
