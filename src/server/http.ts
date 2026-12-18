/**
 * Local HTTP server for the IDE. Binds to 127.0.0.1 by default, rejects foreign Host
 * headers (DNS rebinding) and requires a custom header on every mutating request (CSRF),
 * so a web page you visit cannot drive your workspace.
 */
import { createServer, type IncomingMessage, type ServerResponse } from "node:http";
import { createReadStream, existsSync, readFileSync, rmSync, statSync } from "node:fs";
import { tmpdir } from "node:os";
import { extname, join, normalize, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { Workspace, type AnalysisProgress, type AnalysisResult } from "../core/workspace.ts";
import { SearchIndex, type SearchType } from "../core/search.ts";
import { analyzeImpact } from "../core/impact.ts";
import { codeAnnotations, conceptDetail, connectionDetail, domainModel, relationDetail, repoMap, reviewQueue, symbolDetail } from "../core/views.ts";
import { exportOntology } from "../core/exporter.ts";
import { CONCEPT_KINDS, ONTOLOGY_RELATION_TYPES, RELATION_RULES } from "../core/model.ts";
import { OtoroError } from "../core/util.ts";

export interface ServeOptions {
  port?: number;
  host?: string;
  webRoot?: string | null;
  quiet?: boolean;
}

type Handler = (ctx: Ctx) => unknown | Promise<unknown>;
interface Ctx {
  req: IncomingMessage;
  res: ServerResponse;
  params: Record<string, string>;
  query: URLSearchParams;
  body: any;
}

const MIME: Record<string, string> = {
  ".html": "text/html; charset=utf-8",
  ".js": "text/javascript; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".svg": "image/svg+xml",
  ".png": "image/png",
  ".ico": "image/x-icon",
  ".json": "application/json",
  ".woff2": "font/woff2",
};

export function defaultWebRoot(): string | null {
  const here = fileURLToPath(new URL(".", import.meta.url));
  for (const candidate of [join(here, "../web"), join(here, "../../dist/web")]) {
    if (existsSync(join(candidate, "index.html"))) return candidate;
  }
  return null;
}

export function startServer(ws: Workspace, opts: ServeOptions = {}) {
  const port = opts.port ?? 4649;
  const host = opts.host ?? "127.0.0.1";
  const webRoot = opts.webRoot === undefined ? defaultWebRoot() : opts.webRoot;
  const search = new SearchIndex(ws);
  const routes: { method: string; pattern: RegExp; keys: string[]; handler: Handler }[] = [];
  const route = (method: string, path: string, handler: Handler) => {
    const keys: string[] = [];
    const pattern = new RegExp("^" + path.replace(/:(\w+)/g, (_m, k) => (keys.push(k), "([^/]+)")) + "$");
    routes.push({ method, pattern, keys, handler });
  };

  // ── Analysis state streamed to every client ──
  const analysis = { running: false, progress: {} as Record<string, AnalysisProgress>, results: [] as AnalysisResult[], startedAt: null as string | null };
  const clients = new Set<ServerResponse>();
  const broadcast = (event: string, data: unknown) => {
    const msg = `event: ${event}\ndata: ${JSON.stringify(data)}\n\n`;
    for (const c of clients) c.write(msg);
  };
  ws.on((e) => {
    if (e.type === "progress") {
      analysis.progress[e.progress.repoId] = e.progress;
      broadcast("progress", e.progress);
    } else broadcast("changed", { what: e.what, version: e.version });
  });

  const startAnalysis = (repoIds?: string[], full?: boolean) => {
    if (analysis.running) throw new OtoroError("busy", "解析中です / an analysis is already running");
    analysis.running = true;
    analysis.progress = {};
    analysis.startedAt = new Date().toISOString();
    broadcast("analysis", { running: true });
    ws.analyze(repoIds, { full })
      .then((results) => {
        analysis.results = results;
      })
      .catch((e) => {
        analysis.results = [{ repoId: "", repoName: "", ok: false, status: "failed", commit: null, snapshotId: null, stats: null, reconcile: null, errors: [{ path: "", message: String(e?.message ?? e) }], durationMs: 0 }];
      })
      .finally(() => {
        analysis.running = false;
        broadcast("analysis", { running: false, results: analysis.results });
      });
  };

  // ── Workspace ──
  route("GET", "/api/info", () => ({ ...ws.info(), schema: { conceptKinds: CONCEPT_KINDS, relationTypes: ONTOLOGY_RELATION_TYPES, relationRules: RELATION_RULES } }));
  route("PATCH", "/api/workspace", ({ body }) => {
    if (body.name) ws.setName(String(body.name));
    if (body.locale === "ja" || body.locale === "en") ws.setLocale(body.locale);
    return ws.info();
  });
  route("GET", "/api/history/recent", ({ query }) => ws.recentHistory(Number(query.get("limit") ?? 50)));
  route("GET", "/api/history", ({ query }) => ws.history(query.get("type") as never, String(query.get("id"))));

  // ── Repositories & services ──
  route("GET", "/api/repos", () => ws.listRepos().map((r) => ({ ...r, services: ws.listServices(r.id) })));
  route("POST", "/api/repos", async ({ body }) => ws.addRepo({ path: String(body.path), name: body.name || undefined, ref: body.ref || undefined, include: body.include, exclude: body.exclude, hosts: body.hosts, bus: body.bus || null }));
  route("POST", "/api/repos/check-updates", () => ws.checkUpdates());
  route("PATCH", "/api/repos/:id", ({ params, body }) => ws.updateRepo(params.id, body));
  route("GET", "/api/repos/:id/removal-impact", ({ params }) => ws.removalImpact(params.id));
  route("DELETE", "/api/repos/:id", ({ params }) => (ws.removeRepo(params.id), { ok: true }));
  route("POST", "/api/repos/:id/relocate", ({ params, body }) => ws.relocateRepo(params.id, String(body.path)));
  route("GET", "/api/repos/:id/snapshots", ({ params }) => ws.snapshots(params.id));
  route("GET", "/api/repos/:id/files", ({ params }) => ws.files(params.id));
  route("GET", "/api/repos/:id/excluded", ({ params }) => ws.excludedFiles(params.id));
  route("POST", "/api/repos/:id/services", ({ params, body }) => ws.addService(params.id, body));
  route("PATCH", "/api/services/:id", ({ params, body }) => ws.updateService(params.id, body));
  route("DELETE", "/api/services/:id", ({ params }) => (ws.removeService(params.id), { ok: true }));

  // ── Analysis ──
  route("POST", "/api/analyze", ({ body }) => (startAnalysis(body.repoIds, !!body.full), { started: true }));
  route("POST", "/api/analyze/cancel", () => (ws.cancelAnalysis(), { ok: true }));
  route("GET", "/api/analysis", () => analysis);

  // ── Views ──
  route("GET", "/api/search", ({ query }) =>
    search.search(String(query.get("q") ?? ""), {
      limit: Number(query.get("limit") ?? 40),
      types: query.get("types") ? (query.get("types")!.split(",") as SearchType[]) : undefined,
      repoIds: query.get("repos") ? query.get("repos")!.split(",") : undefined,
    }),
  );
  route("GET", "/api/map", ({ query }) => repoMap(ws, { repoIds: query.get("repos")?.split(",").filter(Boolean) }));
  route("GET", "/api/model", ({ query }) => domainModel(ws, { includeCandidates: query.get("candidates") !== "0" }));
  route("GET", "/api/review", () => reviewQueue(ws));
  route("GET", "/api/unresolved", ({ query }) => ws.unresolved(query.get("repo") ?? undefined));
  route("GET", "/api/impact", ({ query }) =>
    analyzeImpact(ws, String(query.get("start")), { maxDepth: Number(query.get("depth") ?? 3), includeCandidates: query.get("candidates") === "1" }),
  );
  route("GET", "/api/symbols/:id", ({ params }) => symbolDetail(ws, decodeURIComponent(params.id)));
  route("GET", "/api/code", async ({ query }) => {
    const repoId = String(query.get("repo"));
    const path = String(query.get("path"));
    const repo = ws.getRepo(repoId);
    const commit = String(query.get("commit") || repo.publishedCommit || "");
    const src = commit ? await ws.readSource(repoId, commit, path) : { ok: false as const, reason: "not-analyzed" };
    const isPublished = commit === repo.publishedCommit;
    return { repoId, repoName: repo.name, path, commit, isPublished, ...src, ...(isPublished ? codeAnnotations(ws, repoId, path) : { annotations: codeAnnotations(ws, repoId, path).annotations.filter((a) => a.evidence.commit === commit), symbols: [], endpoints: [], guards: [] }) };
  });

  // ── Ontology ──
  route("GET", "/api/concepts", ({ query }) => ws.concepts({ status: query.get("status")?.split(","), kind: query.get("kind")?.split(","), includeRejected: query.get("rejected") === "1" }));
  route("POST", "/api/concepts", ({ body }) => ws.createConcept(body));
  route("GET", "/api/concepts/:id", ({ params }) => conceptDetail(ws, params.id));
  route("PATCH", "/api/concepts/:id", ({ params, body }) => ws.updateConcept(params.id, body.patch ?? {}, body.revision));
  route("POST", "/api/concepts/:id/accept", ({ params, body }) => ws.acceptConcept(params.id, body.patch ?? {}, body.revision));
  route("POST", "/api/concepts/:id/reject", ({ params, body }) => ws.rejectConcept(params.id, body.reason, body.revision));
  route("POST", "/api/concepts/:id/merge", ({ params, body }) => ws.mergeConcept(params.id, String(body.into), body.reason));
  route("DELETE", "/api/concepts/:id", ({ params }) => (ws.deleteConcept(params.id), { ok: true }));
  route("GET", "/api/relations", ({ query }) => ws.relations({ nodeId: query.get("node") ?? undefined }));
  route("POST", "/api/relations", ({ body }) => ws.createRelation(body));
  route("GET", "/api/relations/:id", ({ params }) => relationDetail(ws, params.id));
  route("POST", "/api/relations/:id/accept", ({ params, body }) => ws.acceptRelation(params.id, { acceptEndpoints: !!body.acceptEndpoints, reason: body.reason }, body.revision));
  route("POST", "/api/relations/:id/reject", ({ params, body }) => ws.rejectRelation(params.id, body.reason, body.revision));
  route("GET", "/api/connections", ({ query }) => ws.connections({ repoId: query.get("repo") ?? undefined }));
  route("GET", "/api/connections/:id", ({ params }) => connectionDetail(ws, params.id));
  route("POST", "/api/connections/:id/accept", ({ params, body }) => ws.acceptConnection(params.id, body.reason, body.revision));
  route("POST", "/api/connections/:id/reject", ({ params, body }) => ws.rejectConnection(params.id, body.reason, body.revision));
  route("POST", "/api/stale/resolve", ({ body }) => (ws.resolveStale(body.ownerType, body.ownerId, body.mode, body.reason), { ok: true }));
  route("POST", "/api/evidence", ({ body }) => ({ id: ws.addEvidence(body.ownerType, body.ownerId, body) }));

  // ── Export & backup ──
  route("GET", "/api/export", ({ res, query }) => {
    const data = exportOntology(ws, { includeCandidates: query.get("candidates") === "1" });
    res.setHeader("Content-Disposition", `attachment; filename="otoro-ontology.json"`);
    return data;
  });
  route("GET", "/api/backup", ({ res }) => {
    const file = join(tmpdir(), `otoro-backup-${process.pid}-${Date.now()}.db`);
    ws.backup(file);
    res.writeHead(200, { "Content-Type": "application/vnd.sqlite3", "Content-Disposition": `attachment; filename="otoro-backup.db"`, "Content-Length": statSync(file).size });
    const stream = createReadStream(file);
    stream.pipe(res);
    stream.on("close", () => rmSync(file, { force: true }));
    return STREAMED;
  });

  const allowedHosts = new Set([`localhost:${port}`, `127.0.0.1:${port}`, `[::1]:${port}`, "localhost", "127.0.0.1"]);

  const server = createServer(async (req, res) => {
    const url = new URL(req.url ?? "/", "http://localhost");
    try {
      if (host === "127.0.0.1" || host === "localhost") {
        if (!req.headers.host || !allowedHosts.has(req.headers.host)) {
          res.writeHead(403).end("Forbidden host");
          return;
        }
      }
      if (url.pathname === "/api/events") {
        res.writeHead(200, { "Content-Type": "text/event-stream", "Cache-Control": "no-cache", Connection: "keep-alive" });
        res.write(`event: hello\ndata: ${JSON.stringify({ version: ws.dataVersion, analysis: { running: analysis.running } })}\n\n`);
        clients.add(res);
        const ping = setInterval(() => res.write(": ping\n\n"), 20000);
        req.on("close", () => {
          clearInterval(ping);
          clients.delete(res);
        });
        return;
      }
      if (url.pathname.startsWith("/api/")) {
        const method = req.method ?? "GET";
        if (method !== "GET" && req.headers["x-otoro"] !== "1") {
          res.writeHead(403, { "Content-Type": "application/json" }).end(JSON.stringify({ error: { code: "csrf", message: "Missing X-Otoro header" } }));
          return;
        }
        for (const r of routes) {
          if (r.method !== method) continue;
          const m = r.pattern.exec(url.pathname);
          if (!m) continue;
          const params = Object.fromEntries(r.keys.map((k, i) => [k, decodeURIComponent(m[i + 1])]));
          const body = method === "GET" ? {} : await readJson(req);
          const result = await r.handler({ req, res, params, query: url.searchParams, body });
          if (result === STREAMED) return;
          res.writeHead(200, { "Content-Type": "application/json; charset=utf-8", "Cache-Control": "no-store" }).end(JSON.stringify(result ?? null));
          return;
        }
        res.writeHead(404, { "Content-Type": "application/json" }).end(JSON.stringify({ error: { code: "not-found", message: `No route for ${method} ${url.pathname}` } }));
        return;
      }
      serveStatic(webRoot, url.pathname, res);
    } catch (e) {
      const err = e as OtoroError;
      const status = err.code === "revision-conflict" || err.code === "busy" ? 409 : err.code?.endsWith("not-found") ? 404 : err.code ? 400 : 500;
      if (!res.headersSent) res.writeHead(status, { "Content-Type": "application/json" });
      res.end(JSON.stringify({ error: { code: err.code ?? "internal", message: err.message, details: err.details } }));
      if (!err.code && !opts.quiet) console.error(e);
    }
  });

  return new Promise<{ url: string; close: () => Promise<void> }>((resolveStart, reject) => {
    server.once("error", reject);
    server.listen(port, host, () => {
      const addr = server.address();
      const actualPort = typeof addr === "object" && addr ? addr.port : port;
      if (actualPort !== port) {
        allowedHosts.add(`localhost:${actualPort}`);
        allowedHosts.add(`127.0.0.1:${actualPort}`);
      }
      resolveStart({
        url: `http://${host === "0.0.0.0" ? "localhost" : host}:${actualPort}`,
        close: () =>
          new Promise<void>((r) => {
            for (const c of clients) c.end();
            server.closeAllConnections?.();
            server.close(() => r());
          }),
      });
    });
  });
}

const STREAMED = Symbol("streamed");

async function readJson(req: IncomingMessage): Promise<any> {
  const chunks: Buffer[] = [];
  let size = 0;
  for await (const c of req) {
    size += (c as Buffer).length;
    if (size > 5 * 1024 * 1024) throw new OtoroError("too-large", "Request body too large");
    chunks.push(c as Buffer);
  }
  if (!chunks.length) return {};
  try {
    return JSON.parse(Buffer.concat(chunks).toString("utf8"));
  } catch {
    throw new OtoroError("bad-json", "Invalid JSON body");
  }
}

function serveStatic(webRoot: string | null, pathname: string, res: ServerResponse) {
  if (!webRoot) {
    res.writeHead(200, { "Content-Type": "text/html; charset=utf-8" }).end(
      `<!doctype html><meta charset="utf-8"><title>Otoro</title><body style="font-family:system-ui;padding:2rem"><h1>大トロ API is running</h1><p>The web UI is not built. Run <code>npm run build:web</code> or use <code>npm run dev:web</code>.</p></body>`,
    );
    return;
  }
  const root = resolve(webRoot);
  let file = normalize(join(root, decodeURIComponent(pathname)));
  if (!file.startsWith(root)) {
    res.writeHead(403).end();
    return;
  }
  if (!existsSync(file) || statSync(file).isDirectory()) file = join(root, "index.html");
  const type = MIME[extname(file)] ?? "application/octet-stream";
  const immutable = file.includes(`${join(root, "assets")}`);
  res.writeHead(200, {
    "Content-Type": type,
    "Cache-Control": immutable ? "public, max-age=31536000, immutable" : "no-cache",
    "Content-Security-Policy": "default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self'; font-src 'self' data:",
    "X-Content-Type-Options": "nosniff",
    "Referrer-Policy": "no-referrer",
  });
  res.end(readFileSync(file));
}
