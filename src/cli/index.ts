/**
 * otoro CLI. Every command works on a workspace directory (default: ./.otoro, or
 * $OTORO_WORKSPACE), and nothing ever leaves the machine.
 */
import { Command, Option } from "commander";
import { existsSync, readFileSync, writeFileSync, mkdirSync } from "node:fs";
import { homedir } from "node:os";
import { join, resolve } from "node:path";
import { spawn } from "node:child_process";
import { fileURLToPath } from "node:url";
import { Workspace, DB_FILE, type AnalysisProgress, type AnalysisResult } from "../core/workspace.ts";
import { SearchIndex } from "../core/search.ts";
import { analyzeImpact } from "../core/impact.ts";
import { conceptDetail, reviewQueue } from "../core/views.ts";
import { exportOntology } from "../core/exporter.ts";
import { OtoroError } from "../core/util.ts";
import { startServer } from "../server/http.ts";
import { c, table, statusBadge, kindBadge } from "./format.ts";

const pkg = JSON.parse(readFileSync(fileURLToPath(new URL("../../package.json", import.meta.url)), "utf8")) as { version: string };

function workspaceDir(opts: { workspace?: string }): string {
  return resolve(opts.workspace ?? process.env.OTORO_WORKSPACE ?? ".otoro");
}

function openWs(cmd: Command, create = false): Workspace {
  const opts = cmd.optsWithGlobals() as { workspace?: string };
  return Workspace.open(workspaceDir(opts), { create });
}

function printProgress(p: AnalysisProgress) {
  if (!process.stderr.isTTY) return;
  const bar = p.total ? ` ${p.done}/${p.total}` : "";
  process.stderr.write(`\r\x1b[2K${c.dim("⟳")} ${p.repoName} ${c.dim(p.phase + bar)}`);
  if (p.phase === "done" || p.phase === "failed" || p.phase === "cancelled") process.stderr.write("\r\x1b[2K");
}

function printResults(results: AnalysisResult[]) {
  for (const r of results) {
    if (r.ok && r.stats) {
      const s = r.stats;
      const rec = r.reconcile!;
      console.log(
        `${c.green("✓")} ${c.bold(r.repoName)} ${c.dim(r.commit!.slice(0, 10))}  ${s.files} files (${c.green("+" + s.added)} ${c.yellow("~" + s.changed)} ${c.red("-" + s.deleted)}, ${s.reused} cached, ${s.excluded} excluded)  ${s.symbols} symbols · ${s.endpoints} contracts · ${s.guards} rules  ${c.dim(r.durationMs + "ms")}`,
      );
      const notes = [
        rec.conceptsAdded && `${rec.conceptsAdded} new candidates`,
        rec.connectionsAdded && `${rec.connectionsAdded} new connections`,
        rec.connectionsStale && c.yellow(`${rec.connectionsStale} connections need review`),
        rec.evidenceStale && c.yellow(`${rec.evidenceStale} evidence stale`),
        rec.reproposed && c.yellow(`${rec.reproposed} re-proposed`),
      ].filter(Boolean);
      if (notes.length) console.log(`  ${c.dim("→")} ${notes.join(", ")}`);
    } else {
      console.log(`${r.status === "cancelled" ? c.yellow("■") : c.red("✗")} ${c.bold(r.repoName)} ${r.status}`);
      for (const e of r.errors.slice(0, 10)) console.log(`  ${c.red(e.path ? `${e.path}${e.line ? ":" + e.line : ""}` : "")} ${e.message}`);
      if (r.status === "failed") console.log(c.dim("  The previously published result is kept."));
    }
  }
}

async function openBrowser(url: string) {
  const cmd = process.platform === "darwin" ? "open" : process.platform === "win32" ? "cmd" : "xdg-open";
  const args = process.platform === "win32" ? ["/c", "start", "", url] : [url];
  try {
    spawn(cmd, args, { stdio: "ignore", detached: true }).unref();
  } catch {
    /* ignore: the URL is printed anyway */
  }
}

async function serve(ws: Workspace, opts: { port: string; host: string; open: boolean }) {
  const { url, close } = await startServer(ws, { port: Number(opts.port), host: opts.host });
  let stopping = false;
  const shutdown = () => {
    if (stopping) return;
    stopping = true;
    close().finally(() => {
      try {
        ws.close();
      } catch {
        /* ignore */
      }
      process.exit(0);
    });
  };
  process.once("SIGTERM", shutdown);
  process.once("SIGINT", shutdown);
  if (process.env.OTORO_DESKTOP === "1") {
    console.log(`OTORO_READY=${JSON.stringify({ url, workspace: ws.dir, name: ws.info().name })}`);
  }
  console.log(`\n  ${c.otoro("大トロ")} ${c.dim("Otoro " + pkg.version)}\n`);
  console.log(`  ${c.bold("IDE")}        ${c.cyan(url)}`);
  console.log(`  ${c.bold("Workspace")}  ${ws.dir}`);
  console.log(c.dim(`\n  Local only: bound to ${opts.host}. Press Ctrl+C to stop.\n`));
  if (opts.open) await openBrowser(url);
}

export function buildProgram(): Command {
  const program = new Command();
  program
    .name("otoro")
    .description("大トロ — an IDE for the domain knowledge hidden in your repositories")
    .version(pkg.version)
    .option("-w, --workspace <dir>", "workspace directory (default: ./.otoro or $OTORO_WORKSPACE)")
    .showHelpAfterError();

  program
    .command("init")
    .description("create a workspace")
    .option("--name <name>", "workspace display name")
    .action((opts, cmd) => {
      const dir = workspaceDir(cmd.optsWithGlobals());
      const existed = existsSync(join(dir, DB_FILE));
      const ws = Workspace.open(dir, { create: true });
      if (opts.name) ws.setName(opts.name);
      console.log(existed ? `Workspace already exists: ${dir}` : `${c.green("✓")} Created workspace ${dir}`);
      console.log(c.dim(`Next: otoro add <path-to-git-repo> && otoro analyze && otoro`));
      ws.close();
    });

  program
    .command("add")
    .description("register local Git repositories (read-only: Otoro never writes to them)")
    .argument("<paths...>", "paths to Git working trees")
    .option("--name <name>", "display name (single repository only)")
    .option("--ref <ref>", "branch or commit to analyze (default: current branch)")
    .option("--host <url...>", "HTTP hosts served by this repository, e.g. https://orders.example.test")
    .option("--bus <id>", "event bus ID shared with other repositories, e.g. commerce")
    .option("--include <dir...>", "only analyze these directories")
    .option("--exclude <glob...>", "exclude paths matching these globs")
    .action(async (paths: string[], opts, cmd) => {
      const ws = openWs(cmd, true);
      try {
        for (const p of paths) {
          const { repo, existing, reconnectCandidate } = await ws.addRepo({ path: p, name: paths.length === 1 ? opts.name : undefined, ref: opts.ref, hosts: opts.host, bus: opts.bus, include: opts.include, exclude: opts.exclude });
          if (existing) console.log(`${c.yellow("•")} ${repo.name} is already registered (${repo.id.slice(0, 8)})`);
          else console.log(`${c.green("✓")} Registered ${c.bold(repo.name)} ${c.dim(`${repo.ref} · ${repo.id.slice(0, 8)}`)}`);
          if (reconnectCandidate) console.log(c.yellow(`  This looks like "${reconnectCandidate.name}", whose path is gone. To keep its history: otoro relocate ${reconnectCandidate.id.slice(0, 8)} ${p}`));
        }
      } finally {
        ws.close();
      }
    });

  program
    .command("repos")
    .alias("ls")
    .description("list registered repositories")
    .option("--check", "check for new commits first")
    .action(async (opts, cmd) => {
      const ws = openWs(cmd);
      if (opts.check) await ws.checkUpdates();
      const rows = ws.listRepos().map((r) => {
        const svcs = ws.listServices(r.id);
        return [c.bold(r.name), statusBadge(r.status), r.ref ?? "", r.publishedCommit?.slice(0, 10) ?? c.dim("—"), svcs.map((s) => [s.hosts.join(" "), s.bus ? `bus:${s.bus}` : ""].filter(Boolean).join(" ")).join("; "), c.dim(r.id.slice(0, 8))];
      });
      console.log(rows.length ? table(["name", "status", "ref", "commit", "hosts / bus", "id"], rows) : c.dim("No repositories. Use: otoro add <path>"));
      ws.close();
    });

  program
    .command("set")
    .description("configure a repository's default service (hosts, bus, name, ref)")
    .argument("<repo>", "repository name or id")
    .option("--name <name>")
    .option("--ref <ref>")
    .option("--host <url...>", "replace HTTP hosts")
    .option("--bus <id>", "event bus ID ('' to clear)")
    .option("--include <dir...>")
    .option("--exclude <glob...>")
    .action((repo: string, opts, cmd) => {
      const ws = openWs(cmd);
      const r = ws.findRepo(repo);
      if (opts.name || opts.ref || opts.include || opts.exclude) ws.updateRepo(r.id, { name: opts.name, ref: opts.ref, include: opts.include, exclude: opts.exclude });
      const svc = ws.listServices(r.id).find((s) => s.isDefault)!;
      if (opts.host || opts.bus !== undefined || opts.name) ws.updateService(svc.id, { hosts: opts.host, bus: opts.bus, name: opts.name });
      console.log(`${c.green("✓")} Updated ${r.name}`);
      ws.close();
    });

  const service = program.command("service").description("manage services inside a repository (monorepos)");
  service
    .command("add")
    .argument("<repo>")
    .requiredOption("--name <name>")
    .option("--root <dir>", "directory of this service inside the repository", "")
    .option("--host <url...>")
    .option("--bus <id>")
    .action((repo: string, opts, cmd) => {
      const ws = openWs(cmd);
      const s = ws.addService(ws.findRepo(repo).id, { name: opts.name, rootDir: opts.root, hosts: opts.host, bus: opts.bus });
      console.log(`${c.green("✓")} Added service ${s.name} (${s.id.slice(0, 8)}). Re-run: otoro analyze ${repo}`);
      ws.close();
    });

  program
    .command("remove")
    .description("unregister a repository (decisions and evidence stay as history)")
    .argument("<repo>")
    .option("-y, --yes", "do not ask")
    .action((repo: string, opts, cmd) => {
      const ws = openWs(cmd);
      const impact = ws.removalImpact(ws.findRepo(repo).id);
      console.log(`${impact.repo.name}: ${impact.connections} connections (${impact.acceptedConnections} accepted), ${impact.acceptedRealizations} accepted implementations, ${impact.evidence} evidence records`);
      if (!opts.yes) {
        console.log(c.yellow("Re-run with --yes to unregister."));
      } else {
        ws.removeRepo(impact.repo.id);
        console.log(`${c.green("✓")} Unregistered ${impact.repo.name}. Local Git data was not touched.`);
      }
      ws.close();
    });

  program
    .command("relocate")
    .description("reconnect a moved repository, keeping its ID and history")
    .argument("<repo>")
    .argument("<path>")
    .action(async (repo: string, path: string, _opts, cmd) => {
      const ws = openWs(cmd);
      const r = await ws.relocateRepo(ws.findRepo(repo).id, path);
      console.log(`${c.green("✓")} ${r.name} now points to ${r.path}`);
      ws.close();
    });

  program
    .command("analyze")
    .alias("scan")
    .description("analyze repositories at their pinned commit (incremental by default)")
    .argument("[repos...]", "repository names or ids (default: all)")
    .option("--full", "ignore the per-file cache")
    .action(async (repos: string[], opts, cmd) => {
      const ws = openWs(cmd);
      const ac = new AbortController();
      process.once("SIGINT", () => {
        console.error(c.yellow("\nCancelling… the previous result stays published."));
        ac.abort();
      });
      const results = await ws.analyze(repos, { full: opts.full, signal: ac.signal, onProgress: printProgress });
      printResults(results);
      const q = reviewQueue(ws);
      console.log(c.dim(`\nReview queue: ${q.counts.candidates} concept candidates · ${q.counts.connections} connections · ${q.counts.stale} need re-review`));
      ws.close();
      if (results.some((r) => !r.ok)) process.exitCode = 1;
    });

  program
    .command("search")
    .description("search terms, aliases, symbols, paths, HTTP paths and topics")
    .argument("<query...>")
    .option("--json")
    .action((query: string[], opts, cmd) => {
      const ws = openWs(cmd);
      const hits = new SearchIndex(ws).search(query.join(" "), { limit: 20 });
      if (opts.json) console.log(JSON.stringify(hits, null, 2));
      else if (!hits.length) console.log(c.dim("No results."));
      else
        console.log(
          table(
            ["", "name", "kind", "where"],
            hits.map((h) => [h.type === "concept" ? statusBadge(h.status ?? "") : c.dim(h.type), c.bold(h.title), kindBadge(h.kind), h.type === "concept" ? h.context ?? "" : `${h.repoName ?? ""} ${c.dim(h.path ? `${h.path}:${h.line}` : "")}`]),
          ),
        );
      ws.close();
    });

  program
    .command("show")
    .description("show a concept: definition, aliases, rules, implementations and evidence")
    .argument("<term>")
    .option("--json")
    .action((term: string, opts, cmd) => {
      const ws = openWs(cmd);
      const concept = ws.findConcept(term);
      if (!concept) throw new OtoroError("not-found", `No concept named "${term}"`);
      const d = conceptDetail(ws, concept.id);
      if (opts.json) {
        console.log(JSON.stringify(d, null, 2));
        ws.close();
        return;
      }
      console.log(`\n${kindBadge(d.concept.kind)} ${c.bold(d.concept.name)} ${statusBadge(d.concept.status)}${d.concept.freshness === "stale" ? " " + statusBadge("stale") : ""}${d.context ? c.dim("  in " + d.context.name) : ""}`);
      if (d.concept.aliases.length) console.log(c.dim("aka ") + d.concept.aliases.join(", "));
      if (d.concept.definition) console.log(`\n${d.concept.definition}`);
      if (d.concept.proposalReason) console.log(c.dim(`\n${d.concept.proposalReason}`));
      const rels = d.relations.filter((r) => r.status !== "rejected");
      if (rels.length) {
        console.log(`\n${c.bold("Relations")}`);
        for (const r of rels) console.log(`  ${r.outgoing ? "→" : "←"} ${c.cyan(r.type)} ${r.other.label} ${c.dim(r.other.sublabel ?? "")} ${statusBadge(r.status)}`);
      }
      if (d.evidence.length) {
        console.log(`\n${c.bold("Evidence")}`);
        for (const e of d.evidence) console.log(`  ${ws.getRepo(e.repoId).name}/${e.path}:${e.startLine}${e.endLine !== e.startLine ? "-" + e.endLine : ""} ${c.dim(`${e.method} @${e.commit.slice(0, 7)}`)}${e.state === "stale" ? " " + statusBadge("stale") : ""}`);
      }
      console.log();
      ws.close();
    });

  program
    .command("impact")
    .description("trace what a business concept reaches: callers, subscribers and dependents")
    .argument("<term>", "concept name, alias or id")
    .option("-d, --depth <n>", "max hops through calls / HTTP / events / dependencies", "3")
    .option("--candidates", "also follow unreviewed candidates (marked as inferred)")
    .option("--json")
    .action((term: string, opts, cmd) => {
      const ws = openWs(cmd);
      const r = analyzeImpact(ws, term, { maxDepth: Number(opts.depth), includeCandidates: !!opts.candidates });
      if (opts.json) {
        console.log(JSON.stringify(r, null, 2));
        ws.close();
        return;
      }
      console.log(`\n${c.bold("Impact of")} ${c.otoro(r.start.name)} ${c.dim(`(depth ≤ ${r.options.maxDepth}${r.options.includeCandidates ? ", including candidates" : ""})`)}\n`);
      if (r.origins.length) console.log(`${c.dim("implemented by")} ${r.origins.map((o) => `${o.repoName}:${o.label}`).join(", ")}\n`);
      const groups: Record<string, string> = { caller: "↑ callers (upstream)", downstream: "↓ subscribers (downstream)", dependent: "⇠ dependents" };
      for (const dir of ["caller", "downstream", "dependent"] as const) {
        const hits = r.hits.filter((h) => h.direction === dir);
        if (!hits.length) continue;
        console.log(c.bold(groups[dir]));
        for (const h of hits) {
          const names = h.concepts.map((x) => x.name).join(", ");
          console.log(`  ${c.bold(h.node.repoName ?? "")}:${h.node.label}${names ? c.otoro(`  ${names}`) : ""} ${c.dim(`depth ${h.depth}`)}${h.inferred ? " " + c.yellow("inferred") : ""}`);
          for (const s of h.path.filter((p) => p.counted)) {
            console.log(c.dim(`      via ${s.via} ${s.label}  ${s.evidence.map((e) => `${e.path}:${e.line}@${e.commit.slice(0, 7)}`).join(" ⇄ ")}`));
          }
        }
        console.log();
      }
      if (!r.hits.length) console.log(c.dim("No reachable implementation found.\n"));
      for (const w of r.warnings) console.log(`${c.yellow("!")} ${w.message}`);
      if (!r.complete) console.log(c.yellow("The picture is incomplete — this is not a proof of no impact."));
      console.log();
      ws.close();
    });

  program
    .command("review")
    .description("list what needs a human decision")
    .action((_opts, cmd) => {
      const ws = openWs(cmd);
      const q = reviewQueue(ws);
      console.log(`\n${c.bold("Needs re-review")} (${q.counts.stale})`);
      for (const x of q.stale.connections) console.log(`  ${statusBadge("stale")} ${x.kind} ${x.contract}  ${x.fromRepo}:${x.fromSymbol} → ${x.toRepo}:${x.toSymbol}  ${c.dim(x.staleReason ?? "")}`);
      for (const x of q.stale.concepts) console.log(`  ${statusBadge("stale")} ${kindBadge(x.kind)} ${x.name}`);
      for (const x of q.stale.relations) console.log(`  ${statusBadge("stale")} ${x.from.label} ${x.type} ${x.to.label}`);
      console.log(`\n${c.bold("Connection candidates")} (${q.counts.connections})`);
      for (const x of q.connectionCandidates) console.log(`  ${x.kind === "http" ? "HTTP " : "Event"} ${c.bold(x.contract)}  ${x.fromRepo}:${x.fromSymbol} → ${x.toRepo}:${x.toSymbol}`);
      console.log(`\n${c.bold("Concept candidates")} (${q.counts.candidates})`);
      for (const x of q.candidates.slice(0, 30)) console.log(`  ${kindBadge(x.kind)} ${x.name} ${c.dim(`score ${x.score.toFixed(2)}`)}${x.reproposed ? " " + c.yellow("re-proposed") : ""}`);
      if (q.candidates.length > 30) console.log(c.dim(`  … ${q.candidates.length - 30} more — open the IDE to review`));
      console.log();
      ws.close();
    });

  program
    .command("export")
    .description("export the ontology as schema-versioned JSON (no source text, no absolute paths)")
    .option("-o, --output <file>", "write to a file instead of stdout")
    .option("--candidates", "include unreviewed candidates")
    .action((opts, cmd) => {
      const ws = openWs(cmd);
      const data = JSON.stringify(exportOntology(ws, { includeCandidates: !!opts.candidates }), null, 2);
      if (opts.output) {
        writeFileSync(opts.output, data);
        console.error(`${c.green("✓")} Wrote ${opts.output}`);
      } else console.log(data);
      ws.close();
    });

  program
    .command("backup")
    .description("write a consistent copy of the workspace database")
    .argument("<file>")
    .action((file: string, _opts, cmd) => {
      const ws = openWs(cmd);
      console.log(`${c.green("✓")} Backup written to ${ws.backup(file)}`);
      ws.close();
    });

  program
    .command("restore")
    .description("restore a workspace from a backup file")
    .argument("<file>")
    .option("-f, --force", "overwrite an existing workspace")
    .action((file: string, opts, cmd) => {
      const dir = workspaceDir(cmd.optsWithGlobals());
      if (existsSync(join(dir, DB_FILE)) && !opts.force) throw new OtoroError("exists", `A workspace exists at ${dir}. Use --force to overwrite it.`);
      const ws = Workspace.restore(file, dir);
      console.log(`${c.green("✓")} Restored ${ws.listRepos().length} repositories and ${ws.concepts().length} concepts into ${dir}`);
      ws.close();
    });

  program
    .command("serve", { isDefault: true })
    .description("open the IDE in your browser (default command)")
    .option("-p, --port <port>", "port", "4649")
    .addOption(new Option("--host <host>", "interface to bind").default("127.0.0.1"))
    .option("--no-open", "do not open a browser")
    .option("--create", "create the workspace if it does not exist yet")
    .action(async (opts, cmd) => {
      const dir = workspaceDir(cmd.optsWithGlobals());
      if (!opts.create && !existsSync(join(dir, DB_FILE))) {
        console.log(c.yellow(`No workspace at ${dir}.`));
        console.log(`Try the demo: ${c.bold("npx otoro demo")}  ·  or create one: ${c.bold("otoro init")}`);
        process.exitCode = 1;
        return;
      }
      await serve(Workspace.open(dir, { create: !!opts.create }), opts);
    });

  program
    .command("demo")
    .description("create a five-service commerce sample and open the IDE")
    .option("--dir <dir>", "where to create the demo", join(homedir(), ".otoro", "demo"))
    .option("--reset", "recreate the demo from scratch")
    .option("-p, --port <port>", "port", "4649")
    .option("--no-open", "do not open a browser")
    .option("--no-serve", "only create the demo workspace")
    .option("--lang <lang>", "language of generated drafts: ja or en", "ja")
    .action(async (opts) => {
      const { createDemo } = await import("../demo/demo.ts");
      const dir = resolve(opts.dir);
      const ws = await createDemo(dir, { reset: !!opts.reset, locale: opts.lang === "en" ? "en" : "ja", log: (m) => console.log(m) });
      if (opts.serve === false) {
        console.log(`Workspace: ${ws.dir}`);
        ws.close();
        return;
      }
      await serve(ws, { port: opts.port, host: "127.0.0.1", open: opts.open });
    });

  program
    .command("mcp")
    .description("run an MCP server on stdio so coding agents can query the ontology")
    .action(async (_opts, cmd) => {
      const { runMcp } = await import("../mcp/server.ts");
      await runMcp(workspaceDir(cmd.optsWithGlobals()));
    });

  return program;
}

export async function main(argv = process.argv) {
  try {
    await buildProgram().parseAsync(argv);
  } catch (e) {
    const err = e as OtoroError;
    console.error(`${c.red("error")} ${err.message}`);
    if (!err.code) console.error(e);
    process.exitCode = 1;
  }
}

void mkdirSync;
