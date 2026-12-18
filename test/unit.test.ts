import { describe, expect, it, afterAll } from "vitest";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { extractFile } from "../src/core/analyzer/extract.ts";
import { selectFiles } from "../src/core/filter.ts";
import type { TreeEntry } from "../src/core/git.ts";
import { foldForSearch, normalizeCode } from "../src/core/util.ts";
import { Workspace } from "../src/core/workspace.ts";
import { startServer } from "../src/server/http.ts";

const lit = (v: unknown) => (v as { kind: string; value?: string }).kind === "literal" ? (v as { value: string }).value : null;

describe("extractor", () => {
  it("reads Express routes, fetch calls and event publishing without running anything", () => {
    const f = extractFile(
      "routes.ts",
      `import { confirm } from "./confirm";
router.post("/orders/confirm", confirm);
export async function checkout() {
  await fetch("https://orders.example.test/orders/confirm", { method: "POST" });
  bus.publish("orders.confirmed.v1", {});
}`,
    );
    expect(f.parseErrors).toEqual([]);
    expect(f.routes).toHaveLength(1);
    expect(f.routes[0].method).toBe("POST");
    expect(lit(f.routes[0].path)).toBe("/orders/confirm");
    expect(f.httpRequests[0].method).toBe("POST");
    expect(lit(f.httpRequests[0].url)).toBe("https://orders.example.test/orders/confirm");
    expect(lit(f.publishes[0].topic)).toBe("orders.confirmed.v1");
  });

  it("joins NestJS controller and method decorators into one route", () => {
    const f = extractFile(
      "payments.controller.ts",
      `@Controller("payments")
export class PaymentsController {
  @Post("authorize")
  authorize() {}
}`,
    );
    expect(f.routes.map((r) => `${r.method} ${lit(r.path)}`)).toEqual(["POST /payments/authorize"]);
  });

  it("turns guard clauses and assertions into the condition that rejects the operation", () => {
    const f = extractFile(
      "order.ts",
      `export function confirmOrder(order: { paid: boolean; total: number }) {
  if (!order.paid) throw new Error("unpaid");
  assert(order.total > 0);
}`,
    );
    expect(f.guards.map((g) => g.rejectWhen)).toEqual(["!order.paid", "!(order.total > 0)"]);
    expect(f.guards[0].message).toBe("unpaid");
  });

  it("does not treat a guarded branch with an else as a business rule", () => {
    const f = extractFile("x.ts", `export function f(a: number) { if (a > 1) { throw new Error("x"); } else { return a; } }`);
    expect(f.guards).toHaveLength(0);
  });

  it("keeps an unknown part of a URL as a named hole for the linker instead of guessing", () => {
    const f = extractFile("x.ts", `export async function f(base: string) { await fetch(base + "/x"); }`);
    const url = f.httpRequests[0].url as { kind: string; holes?: (string | null)[] };
    expect(url.kind).not.toBe("literal");
    // The linker fills the hole only when `base` is a known constant; a parameter stays unresolved.
    if (url.kind === "template") expect(url.holes?.[0]).toBe("base");
  });

  it("reports syntax errors with a position", () => {
    const f = extractFile("broken.ts", "export function (");
    expect(f.parseErrors.length).toBeGreaterThan(0);
    expect(f.parseErrors[0].line).toBe(1);
  });

  it("hashes code by meaning, not by whitespace", () => {
    expect(normalizeCode("if ( a&&b )  throw x")).toBe(normalizeCode("if(a && b) throw x"));
  });
});

describe("file selection", () => {
  const entry = (path: string, extra: Partial<TreeEntry> = {}): TreeEntry => ({ mode: "100644", type: "blob", sha: path, size: 10, path, ...extra });

  it("excludes secrets, dependencies, generated output, symlinks and declarations by default", () => {
    const sel = selectFiles(
      [
        entry("src/order.ts"),
        entry(".env"),
        entry("config/.env.production"),
        entry("node_modules/x/index.ts"),
        entry("dist/out.ts"),
        entry("types/global.d.ts"),
        entry("src/link.ts", { mode: "120000" }),
        entry("src/big.ts", { size: 5_000_000 }),
      ],
      [],
      [],
    );
    expect(sel.files.map((f) => f.path)).toEqual(["src/order.ts"]);
    const reasons = Object.fromEntries(sel.excluded.map((e) => [e.path, e.reason]));
    expect(reasons[".env"]).toBe("secret");
    // Dependencies are only counted: listing every vendored file would bury the useful exclusions.
    expect(sel.summary.dependency).toBe(1);
    expect(reasons["dist/out.ts"]).toBe("generated");
    expect(reasons["src/link.ts"]).toBe("symlink");
    expect(reasons["src/big.ts"]).toBe("too-large");
  });

  it("applies include and exclude globs", () => {
    const sel = selectFiles([entry("src/a.ts"), entry("src/legacy/b.ts"), entry("scripts/c.ts")], ["src"], ["**/legacy/**"]);
    expect(sel.files.map((f) => f.path)).toEqual(["src/a.ts"]);
  });
});

describe("search folding", () => {
  it("matches katakana with hiragana and splits camelCase", () => {
    expect(foldForSearch("ヒキアテ")).toBe(foldForSearch("ひきあて"));
    expect(foldForSearch("reserveStock")).toContain("reserve stock");
  });
});

describe("local server", () => {
  const dir = mkdtempSync(join(tmpdir(), "otoro-server-"));
  const ws = Workspace.open(join(dir, "ws"), { create: true });
  const started = startServer(ws, { port: 0, webRoot: null, quiet: true });
  afterAll(async () => {
    await (await started).close();
    ws.close();
    rmSync(dir, { recursive: true, force: true });
  });

  it("answers on localhost", async () => {
    const { url } = await started;
    const res = await fetch(`${url}/api/info`);
    expect(res.status).toBe(200);
    expect((await res.json()).schemaVersion).toBe(1);
  });

  it("refuses requests whose Host is not local (DNS rebinding)", async () => {
    const { url } = await started;
    const port = new URL(url).port;
    const res = await new Promise<number>((resolve, reject) => {
      import("node:http").then(({ request }) => {
        const req = request({ host: "127.0.0.1", port, path: "/api/info", headers: { Host: "evil.example:80" } }, (r) => resolve(r.statusCode ?? 0));
        req.on("error", reject);
        req.end();
      });
    });
    expect(res).toBe(403);
  });

  it("refuses writes without the X-Otoro header (CSRF)", async () => {
    const { url } = await started;
    const res = await fetch(`${url}/api/concepts`, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ name: "x", kind: "Context" }) });
    expect(res.status).toBe(403);
    const ok = await fetch(`${url}/api/concepts`, { method: "POST", headers: { "Content-Type": "application/json", "X-Otoro": "1" }, body: JSON.stringify({ name: "受注", kind: "Context" }) });
    expect(ok.status).toBe(200);
  });
});
