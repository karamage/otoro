/**
 * MCP server (stdio): lets coding agents ask the workspace what a business term means,
 * which rules guard a function, and what a change reaches — with file:line evidence.
 * Agents may only *propose* knowledge; proposals land as candidates for human review.
 */
import { McpServer } from "@modelcontextprotocol/server";
import { serveStdio } from "@modelcontextprotocol/server/stdio";
import * as z from "zod/v4";
import { Workspace } from "../core/workspace.ts";
import { SearchIndex } from "../core/search.ts";
import { analyzeImpact } from "../core/impact.ts";
import { codeAnnotations, conceptDetail, repoMap, reviewQueue } from "../core/views.ts";
import { CONCEPT_KINDS, ONTOLOGY_RELATION_TYPES } from "../core/model.ts";

const text = (value: unknown) => ({ content: [{ type: "text" as const, text: typeof value === "string" ? value : JSON.stringify(value, null, 2) }] });
const fail = (message: string) => ({ content: [{ type: "text" as const, text: message }], isError: true });

export function createMcpServer(wsDir: string): McpServer {
  const server = new McpServer({ name: "otoro", version: "0.1.0" });
  const withWs = <T>(fn: (ws: Workspace) => T): T => {
    const ws = Workspace.open(wsDir);
    try {
      return fn(ws);
    } finally {
      ws.close();
    }
  };
  const loc = (ws: Workspace, e: { repoId: string; path: string; startLine: number; endLine: number; commit: string }) => {
    let repo = e.repoId;
    try {
      repo = ws.getRepo(e.repoId).name;
    } catch {
      /* removed */
    }
    return `${repo}/${e.path}:${e.startLine}${e.endLine !== e.startLine ? "-" + e.endLine : ""}@${e.commit.slice(0, 10)}`;
  };

  server.registerTool(
    "search_domain",
    {
      description: "Search business terms (Japanese or English), aliases, code symbols, HTTP paths and event topics across all registered repositories.",
      inputSchema: z.object({ query: z.string().describe("e.g. 注文確定, confirmOrder, /orders/confirm, orders.confirmed.v1"), limit: z.number().int().min(1).max(50).optional() }),
    },
    async ({ query, limit }) =>
      withWs((ws) =>
        text(
          new SearchIndex(ws).search(query, { limit: limit ?? 15 }).map((h) => ({
            type: h.type,
            id: h.id,
            name: h.title,
            kind: h.kind,
            status: h.status,
            context: h.context,
            where: h.path ? `${h.repoName}/${h.path}:${h.line}` : h.repoName,
          })),
        ),
      ),
  );

  server.registerTool(
    "get_concept",
    {
      description: "Explain a business concept: definition, aliases, context, the rules that guard it, related events/entities, implementing code and evidence (file:line@commit). Accepts a name, alias or id.",
      inputSchema: z.object({ term: z.string() }),
    },
    async ({ term }) =>
      withWs((ws) => {
        const c = ws.findConcept(term);
        if (!c) return fail(`No concept named "${term}". Try search_domain first.`);
        const d = conceptDetail(ws, c.id);
        return text({
          id: d.concept.id,
          kind: d.concept.kind,
          name: d.concept.name,
          status: d.concept.status,
          needsReview: d.concept.freshness === "stale",
          context: d.context?.name ?? null,
          definition: d.concept.definition,
          aliases: d.concept.aliases,
          relations: d.relations.filter((r) => r.status !== "rejected").map((r) => ({ direction: r.outgoing ? "out" : "in", type: r.type, other: r.other.label, otherKind: r.other.kind, where: r.other.sublabel, status: r.status, needsReview: r.freshness === "stale" })),
          evidence: d.evidence.map((e) => ({ at: loc(ws, e), method: e.method, note: e.note, stale: e.state === "stale" })),
        });
      }),
  );

  server.registerTool(
    "code_context",
    {
      description: "Before editing code: list the business concepts, rules and cross-repository contracts attached to a file (optionally a line) of a registered repository.",
      inputSchema: z.object({ repo: z.string().describe("repository name or id"), path: z.string().describe("path relative to the repository root"), line: z.number().int().optional() }),
    },
    async ({ repo, path, line }) =>
      withWs((ws) => {
        const r = ws.findRepo(repo);
        const a = codeAnnotations(ws, r.id, path);
        const hits = a.annotations.filter((x) => line === undefined || (x.evidence.startLine <= line && x.evidence.endLine >= line));
        return text({
          repository: r.name,
          path,
          attached: hits.map((x) => ({ lines: `${x.evidence.startLine}-${x.evidence.endLine}`, type: x.owner.type, name: x.owner.label, kind: x.owner.kind, status: x.owner.status })),
          guards: a.guards.filter((g) => line === undefined || (g.line <= line && g.endLine >= line)),
          contracts: a.endpoints.map((e) => ({ kind: e.kind, key: e.key, status: e.status, reason: e.reason })),
        });
      }),
  );

  server.registerTool(
    "impact",
    {
      description: "Trace what changing a business concept reaches: callers (code calls and HTTP), event subscribers and dependent services, each with the shortest path and evidence. Warns instead of claiming 'no impact' when the picture is incomplete.",
      inputSchema: z.object({ term: z.string(), depth: z.number().int().min(1).max(8).optional(), includeCandidates: z.boolean().optional() }),
    },
    async ({ term, depth, includeCandidates }) =>
      withWs((ws) => {
        const r = analyzeImpact(ws, term, { maxDepth: depth ?? 3, includeCandidates });
        return text({
          start: r.start,
          implementedBy: r.origins.map((o) => `${o.repoName}/${o.path}:${o.line} ${o.label}`),
          reaches: r.hits.map((h) => ({
            target: `${h.node.repoName ?? ""}:${h.node.label}`,
            concepts: h.concepts.map((c) => c.name),
            direction: h.direction,
            depth: h.depth,
            inferred: h.inferred,
            via: h.path.filter((s) => s.counted).map((s) => `${s.via} ${s.label} [${s.evidence.map((e) => `${e.path}:${e.line}`).join(" ⇄ ")}]`),
          })),
          excludedNeedsReview: [...r.stale.connections.map((c) => `${c.kind} ${c.contract} (${c.fromSymbol} → ${c.toSymbol})`), ...r.stale.relations.map((x) => `${x.type} ${x.fromId} → ${x.toId}`)],
          warnings: r.warnings.map((w) => w.message),
          complete: r.complete,
        });
      }),
  );

  server.registerTool(
    "list_rules",
    {
      description: "List business rules (accepted by default) with the condition they come from and where it lives.",
      inputSchema: z.object({ context: z.string().optional().describe("context name to filter by"), includeCandidates: z.boolean().optional() }),
    },
    async ({ context, includeCandidates }) =>
      withWs((ws) => {
        const ctx = context ? ws.findConcept(context) : null;
        const rules = ws.concepts({ kind: ["BusinessRule"], status: includeCandidates ? ["accepted", "candidate"] : ["accepted"] }).filter((r) => !ctx || r.contextId === ctx.id);
        return text(
          rules.map((r) => ({
            name: r.name,
            definition: r.definition,
            status: r.status,
            needsReview: r.freshness === "stale",
            guards: ws.relations({ nodeId: r.id, type: "guards" }).map((g) => ws.getConcept(g.toId).name),
            evidence: ws.evidenceFor("concept", r.id).map((e) => ({ at: loc(ws, e), condition: e.note })),
          })),
        );
      }),
  );

  server.registerTool(
    "repository_map",
    {
      description: "Which registered repositories talk to which, over HTTP and events, with contract names and review status.",
      inputSchema: z.object({}),
    },
    async () =>
      withWs((ws) => {
        const m = repoMap(ws);
        const name = (id: string) => m.repos.find((r) => r.id === id)?.name ?? id;
        return text({
          repositories: m.repos.map((r) => ({ name: r.name, status: r.status, commit: r.publishedCommit, hosts: r.services.flatMap((s) => s.hosts), bus: r.services.map((s) => s.bus).filter(Boolean) })),
          links: m.edges.map((e) => ({ from: name(e.from), to: name(e.to), http: e.http, events: e.event, manual: e.manual, contracts: e.connections.map((c) => `${c.kind} ${c.contract} ${c.fromSymbol} → ${c.toSymbol} [${c.freshness === "stale" ? "needs review" : c.status}]`) })),
          sharedConcepts: m.shared.map((s) => ({ between: [name(s.a), name(s.b)], concepts: s.concepts.map((c) => c.name) })),
        });
      }),
  );

  server.registerTool(
    "review_queue",
    {
      description: "What is waiting for a human decision: concept candidates, connection candidates and items that need re-review after code changed.",
      inputSchema: z.object({ limit: z.number().int().min(1).max(200).optional() }),
    },
    async ({ limit }) =>
      withWs((ws) => {
        const q = reviewQueue(ws);
        return text({
          counts: q.counts,
          needsReview: [...q.stale.connections.map((c) => `connection ${c.contract}: ${c.staleReason}`), ...q.stale.concepts.map((c) => `${c.kind} ${c.name}`), ...q.stale.relations.map((r) => `${r.from.label} ${r.type} ${r.to.label}`)],
          candidates: q.candidates.slice(0, limit ?? 30).map((c) => ({ id: c.id, kind: c.kind, name: c.name, score: c.score, reason: c.proposalReason })),
          connections: q.connectionCandidates.map((c) => `${c.kind} ${c.contract}: ${c.fromRepo}:${c.fromSymbol} → ${c.toRepo}:${c.toSymbol}`),
        });
      }),
  );

  server.registerTool(
    "propose_concept",
    {
      description: "Propose a business concept (term, definition, aliases). It is stored as an unreviewed CANDIDATE that a person must accept in the Otoro IDE; it never becomes accepted knowledge by itself.",
      inputSchema: z.object({
        kind: z.enum(CONCEPT_KINDS),
        name: z.string().min(1),
        definition: z.string().optional(),
        aliases: z.array(z.string()).optional(),
        context: z.string().optional().describe("name of an existing Context"),
        rationale: z.string().describe("why you propose this; shown to the reviewer"),
      }),
      annotations: { destructiveHint: false, idempotentHint: false },
    },
    async ({ kind, name, definition, aliases, context, rationale }) =>
      withWs((ws) => {
        const ctx = context ? ws.findConcept(context) : null;
        const c = ws.createConcept({ kind, name, definition, aliases, contextId: ctx?.kind === "Context" ? ctx.id : null, status: "candidate", reason: `proposed by an agent via MCP: ${rationale}` });
        return text({ id: c.id, status: c.status, note: "Stored as a candidate. A person reviews it in the Otoro IDE." });
      }),
  );

  server.registerTool(
    "propose_relation",
    {
      description: "Propose a relation between two concepts (e.g. a BusinessRule guards a UseCase). Stored as a CANDIDATE for human review. Type constraints are enforced.",
      inputSchema: z.object({ from: z.string(), type: z.enum(ONTOLOGY_RELATION_TYPES as [string, ...string[]]), to: z.string(), reason: z.string() }),
    },
    async ({ from, type, to, reason }) =>
      withWs((ws) => {
        const a = ws.findConcept(from);
        const b = ws.findConcept(to);
        if (!a || !b) return fail(`Unknown concept: ${!a ? from : to}`);
        try {
          const r = ws.createRelation({ fromId: a.id, type: type as never, toId: b.id, reason: `proposed by an agent via MCP: ${reason}`, status: "candidate" });
          return text({ id: r.id, status: r.status });
        } catch (e) {
          return fail((e as Error).message);
        }
      }),
  );

  return server;
}

export async function runMcp(wsDir: string) {
  // Fail early (on stderr) if the workspace is missing; stdout belongs to the protocol.
  Workspace.open(wsDir).close();
  await serveStdio(() => createMcpServer(wsDir));
  console.error(`otoro MCP server running on stdio (workspace: ${wsDir})`);
}
