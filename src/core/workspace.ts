/**
 * Workspace: the public API of Otoro's core. The CLI, the HTTP server and the MCP server
 * are thin layers over this class.
 */
import { existsSync, mkdirSync, realpathSync, copyFileSync, rmSync } from "node:fs";
import { join, resolve, basename, extname } from "node:path";
import { Store, json, type Row } from "./db.ts";
import {
  CONCEPT_KINDS,
  RELATION_RULES,
  checkRelationKinds,
  type CandidateKind,
  type Concept,
  type ConceptKind,
  type Connection,
  type Endpoint,
  type Evidence,
  type NodeKind,
  type Relation,
  type RelationType,
  type Repo,
  type RevisionRecord,
  type Service,
} from "./model.ts";
import { hasCommit, listTree, probeRepository, readBlobs, readFileAt, remoteUrl, resolveCommit } from "./git.ts";
import { selectFiles, type FileSelection } from "./filter.ts";
import { EXTRACTOR_VERSION, extractFile, type FileFacts } from "./analyzer/extract.ts";
import { LINKER_VERSION, link, type LinkedRepo, type LinkedSymbol } from "./analyzer/link.ts";
import { MATCH_RULES_VERSION, configFingerprint, matchContracts } from "./matcher.ts";
import { generateProposals, type FactSet, type Locale } from "./proposals.ts";
import { reconcile, recomputeFreshness, deleteConcept, type ReconcileStats } from "./reconcile.ts";
import {
  REPO_SELECT,
  recordRevision,
  rowToConcept,
  rowToConnection,
  rowToEndpoint,
  rowToEvidence,
  rowToGuard,
  rowToRelation,
  rowToRepo,
  rowToRevision,
  rowToService,
  rowToSymbol,
  rowToUnresolved,
} from "./records.ts";
import { OtoroError, hash, nowIso, stableJson, uuid, yieldToEventLoop } from "./util.ts";

export const ANALYZER_VERSION = `${EXTRACTOR_VERSION}+${LINKER_VERSION}+${MATCH_RULES_VERSION}`;
export const DB_FILE = "otoro.db";

export interface AnalysisProgress {
  repoId: string;
  repoName: string;
  phase: "resolve" | "list" | "extract" | "link" | "commit" | "done" | "failed" | "cancelled";
  done: number;
  total: number;
  message?: string;
}

export interface AnalysisResult {
  repoId: string;
  repoName: string;
  ok: boolean;
  status: "success" | "failed" | "cancelled" | "unchanged";
  commit: string | null;
  snapshotId: string | null;
  stats: {
    files: number;
    added: number;
    changed: number;
    deleted: number;
    reused: number;
    excluded: number;
    symbols: number;
    endpoints: number;
    guards: number;
    unresolved: number;
  } | null;
  reconcile: ReconcileStats | null;
  errors: { path: string; line?: number; column?: number; message: string }[];
  durationMs: number;
}

export interface AddRepoOptions {
  path: string;
  name?: string;
  ref?: string;
  include?: string[];
  exclude?: string[];
  hosts?: string[];
  bus?: string | null;
}

export class Workspace {
  readonly dir: string;
  readonly store: Store;
  private queue: Promise<unknown> = Promise.resolve();
  private controllers = new Set<AbortController>();
  private listeners = new Set<(e: WorkspaceEvent) => void>();
  private version = 0;

  private constructor(dir: string, store: Store) {
    this.dir = dir;
    this.store = store;
    this.version = Number(store.meta("data_version") ?? 0);
  }

  static open(dir: string, opts: { create?: boolean } = {}): Workspace {
    const abs = resolve(dir);
    const file = join(abs, DB_FILE);
    if (!existsSync(file)) {
      if (!opts.create) throw new OtoroError("workspace-not-found", `No Otoro workspace at ${abs}. Run "otoro init" first.`);
      mkdirSync(abs, { recursive: true });
    }
    const ws = new Workspace(abs, new Store(file));
    // An analysis interrupted by a crash leaves "analyzing": the published result is intact.
    ws.store.run("UPDATE repos SET status = CASE WHEN published_snapshot_id IS NULL THEN 'unanalyzed' ELSE 'ready' END WHERE status = 'analyzing'");
    return ws;
  }

  close() {
    for (const c of this.controllers) c.abort();
    this.store.close();
  }

  // ─── Events ──────────────────────────────────────────────────────────────

  on(listener: (e: WorkspaceEvent) => void): () => void {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  }

  private emit(e: WorkspaceEvent) {
    for (const l of this.listeners) {
      try {
        l(e);
      } catch {
        /* listeners must not break the workspace */
      }
    }
  }

  private changed(what: string) {
    this.version++;
    this.store.setMeta("data_version", String(this.version));
    this.emit({ type: "changed", what, version: this.version });
  }

  get dataVersion() {
    return this.version;
  }

  get locale(): Locale {
    const v = this.store.meta("locale");
    if (v === "ja" || v === "en") return v;
    return (process.env.LANG ?? "").startsWith("ja") ? "ja" : "en";
  }

  setLocale(locale: Locale) {
    this.store.setMeta("locale", locale);
  }

  info() {
    return {
      dir: this.dir,
      id: this.store.meta("workspace_id"),
      name: this.store.meta("name") ?? basename(this.dir === resolve(".otoro") ? process.cwd() : this.dir.replace(/\/\.otoro$/, "")),
      schemaVersion: Number(this.store.meta("schema_version")),
      analyzerVersion: ANALYZER_VERSION,
      locale: this.locale,
      dataVersion: this.version,
    };
  }

  setName(name: string) {
    this.store.setMeta("name", name);
    this.changed("workspace");
  }

  // ─── Repositories (SPEC §2.2) ───────────────────────────────────────────

  listRepos(opts: { includeRemoved?: boolean } = {}): Repo[] {
    const rows = this.store.all<Row>(`${REPO_SELECT} ${opts.includeRemoved ? "" : "WHERE r.removed_at IS NULL"} ORDER BY r.name, r.id`);
    return rows.map(rowToRepo);
  }

  getRepo(id: string): Repo {
    const row = this.store.get<Row>(`${REPO_SELECT} WHERE r.id = ?`, id);
    if (!row) throw new OtoroError("repo-not-found", `Unknown repository: ${id}`);
    return rowToRepo(row);
  }

  findRepo(idOrName: string): Repo {
    const row =
      this.store.get<Row>(`${REPO_SELECT} WHERE r.id = ? AND r.removed_at IS NULL`, idOrName) ??
      this.store.get<Row>(`${REPO_SELECT} WHERE r.name = ? AND r.removed_at IS NULL`, idOrName) ??
      this.store.get<Row>(`${REPO_SELECT} WHERE r.id LIKE ? AND r.removed_at IS NULL`, `${idOrName}%`);
    if (!row) throw new OtoroError("repo-not-found", `Unknown repository: ${idOrName}`);
    return rowToRepo(row);
  }

  async addRepo(opts: AddRepoOptions): Promise<{ repo: Repo; existing: boolean; reconnectCandidate?: Repo }> {
    const probe = await probeRepository(resolve(opts.path));
    const dup = this.store.get<Row>(`${REPO_SELECT} WHERE r.real_path = ? AND r.removed_at IS NULL`, probe.realRoot);
    if (dup) return { repo: rowToRepo(dup), existing: true };
    let ref = opts.ref ?? probe.branch;
    let refKind: "branch" | "commit" = "branch";
    if (!ref) {
      if (!probe.head) throw new OtoroError("no-commits", "The repository has no commits yet.");
      ref = probe.head;
      refKind = "commit";
    } else if (/^[0-9a-f]{40}$/i.test(ref)) {
      refKind = "commit";
    } else {
      await resolveCommit(probe.root, ref);
    }
    const baseName = opts.name ?? basename(probe.root);
    const id = uuid();
    const now = nowIso();
    // A registered repository whose path vanished may simply have moved: offer to reconnect.
    let reconnectCandidate: Repo | undefined;
    for (const r of this.listRepos()) {
      if (existsSync(r.path) || !r.publishedCommit) continue;
      if (await hasCommit(probe.root, r.publishedCommit)) {
        reconnectCandidate = r;
        break;
      }
    }
    this.store.tx(() => {
      this.store.run(
        "INSERT INTO repos(id, name, path, real_path, ref, ref_kind, include_json, exclude_json, status, remote_url, created_at) VALUES (?,?,?,?,?,?,?,?, 'unanalyzed', ?, ?)",
        id, baseName, probe.root, probe.realRoot, ref, refKind, JSON.stringify(opts.include ?? []), JSON.stringify(opts.exclude ?? []), null, now,
      );
      this.store.run(
        "INSERT INTO services(id, repo_id, name, root_dir, hosts_json, bus, is_default) VALUES (?,?,?,?,?,?,1)",
        uuid(), id, baseName, "", JSON.stringify(opts.hosts ?? []), opts.bus ?? null,
      );
      recordRevision(this.store, { targetType: "repo", targetId: id, op: "register", after: { name: baseName, ref, refKind } });
    });
    const remote = await remoteUrl(probe.root);
    if (remote) this.store.run("UPDATE repos SET remote_url = ? WHERE id = ?", remote, id);
    this.changed("repos");
    return { repo: this.getRepo(id), existing: false, reconnectCandidate };
  }

  updateRepo(id: string, patch: { name?: string; ref?: string; include?: string[]; exclude?: string[] }): Repo {
    const before = this.getRepo(id);
    this.store.tx(() => {
      if (patch.name !== undefined) this.store.run("UPDATE repos SET name = ? WHERE id = ?", patch.name, id);
      if (patch.ref !== undefined) this.store.run("UPDATE repos SET ref = ?, ref_kind = ? WHERE id = ?", patch.ref, /^[0-9a-f]{40}$/i.test(patch.ref) ? "commit" : "branch", id);
      if (patch.include) this.store.run("UPDATE repos SET include_json = ? WHERE id = ?", JSON.stringify(patch.include), id);
      if (patch.exclude) this.store.run("UPDATE repos SET exclude_json = ? WHERE id = ?", JSON.stringify(patch.exclude), id);
      recordRevision(this.store, { targetType: "repo", targetId: id, op: "update", before, after: patch });
      if (patch.ref !== undefined || patch.include || patch.exclude) this.store.run("UPDATE repos SET status = 'outdated' WHERE id = ? AND status = 'ready'", id);
    });
    this.changed("repos");
    return this.getRepo(id);
  }

  /** Reconnect a moved repository: the ID stays, the new path must contain the last analyzed commit. */
  async relocateRepo(id: string, newPath: string): Promise<Repo> {
    const repo = this.getRepo(id);
    const probe = await probeRepository(resolve(newPath));
    if (repo.publishedCommit && !(await hasCommit(probe.root, repo.publishedCommit))) {
      throw new OtoroError("relocate-mismatch", `The repository at ${probe.root} does not contain commit ${repo.publishedCommit.slice(0, 12)}.`);
    }
    const dup = this.store.get<Row>("SELECT id FROM repos WHERE real_path = ? AND removed_at IS NULL AND id <> ?", probe.realRoot, id);
    if (dup) throw new OtoroError("duplicate-repo", "Another registered repository already uses that path.");
    this.store.tx(() => {
      this.store.run("UPDATE repos SET path = ?, real_path = ?, status = CASE WHEN status = 'unreachable' THEN 'ready' ELSE status END WHERE id = ?", probe.root, probe.realRoot, id);
      recordRevision(this.store, { targetType: "repo", targetId: id, op: "relocate", before: { path: repo.path }, after: { path: probe.root } });
    });
    this.changed("repos");
    return this.getRepo(id);
  }

  removalImpact(id: string) {
    const repo = this.getRepo(id);
    const connections = Number(this.store.get<Row>("SELECT COUNT(*) AS n FROM connections WHERE (from_repo = ? OR to_repo = ?) AND detached = 0", id, id)?.n ?? 0);
    const evidence = Number(this.store.get<Row>("SELECT COUNT(*) AS n FROM evidence WHERE repo_id = ?", id)?.n ?? 0);
    const accepted = Number(
      this.store.get<Row>("SELECT COUNT(*) AS n FROM connections WHERE (from_repo = ? OR to_repo = ?) AND status = 'accepted' AND detached = 0", id, id)?.n ?? 0,
    );
    const realizations = Number(
      this.store.get<Row>("SELECT COUNT(*) AS n FROM relations r JOIN symbols s ON s.id = r.from_id WHERE r.type = 'realizes' AND s.repo_id = ? AND r.status = 'accepted'", id)?.n ?? 0,
    );
    return { repo, connections, acceptedConnections: accepted, evidence, acceptedRealizations: realizations };
  }

  /** Unregister: facts leave current search and matching; decisions and evidence stay as history. */
  removeRepo(id: string): void {
    const repo = this.getRepo(id);
    this.store.tx(() => {
      this.store.run("UPDATE repos SET removed_at = ?, status = 'removed' WHERE id = ?", nowIso(), id);
      for (const t of ["symbols", "calls", "endpoints", "guards", "unresolved"]) this.store.run(`DELETE FROM ${t} WHERE repo_id = ?`, id);
      recordRevision(this.store, { targetType: "repo", targetId: id, op: "unregister", before: { name: repo.name, path: repo.path } });
      this.reconcileAll();
    });
    this.changed("repos");
  }

  /** Detect repositories whose target ref moved ("更新あり") or whose path is gone ("接続不可"). */
  async checkUpdates(): Promise<Repo[]> {
    for (const r of this.listRepos()) {
      if (r.status === "analyzing") continue;
      if (!existsSync(r.path)) {
        this.store.run("UPDATE repos SET status = 'unreachable' WHERE id = ?", r.id);
        continue;
      }
      try {
        const sha = await resolveCommit(r.path, r.ref ?? "HEAD");
        const next = !r.publishedCommit ? (r.status === "failed" ? "failed" : "unanalyzed") : sha !== r.publishedCommit ? "outdated" : r.status === "failed" ? "failed" : "ready";
        this.store.run("UPDATE repos SET status = ?, target_sha = ? WHERE id = ?", next, sha, r.id);
      } catch {
        this.store.run("UPDATE repos SET status = 'unreachable' WHERE id = ?", r.id);
      }
    }
    this.changed("repos");
    return this.listRepos();
  }

  // ─── Services ───────────────────────────────────────────────────────────

  listServices(repoId?: string): Service[] {
    const rows = repoId
      ? this.store.all<Row>("SELECT * FROM services WHERE repo_id = ? ORDER BY is_default DESC, name", repoId)
      : this.store.all<Row>("SELECT s.* FROM services s JOIN repos r ON r.id = s.repo_id WHERE r.removed_at IS NULL ORDER BY r.name, s.is_default DESC, s.name");
    return rows.map(rowToService);
  }

  getService(id: string): Service {
    const row = this.store.get<Row>("SELECT * FROM services WHERE id = ?", id);
    if (!row) throw new OtoroError("service-not-found", `Unknown service: ${id}`);
    return rowToService(row);
  }

  addService(repoId: string, s: { name: string; rootDir?: string; hosts?: string[]; bus?: string | null }): Service {
    this.getRepo(repoId);
    const id = uuid();
    this.store.tx(() => {
      this.store.run("INSERT INTO services(id, repo_id, name, root_dir, hosts_json, bus, is_default) VALUES (?,?,?,?,?,?,0)", id, repoId, s.name, s.rootDir ?? "", JSON.stringify(s.hosts ?? []), s.bus ?? null);
      recordRevision(this.store, { targetType: "service", targetId: id, op: "create", after: s });
    });
    this.markConfigChanged(repoId);
    return this.getService(id);
  }

  /** Changing hosts or bus re-runs matching immediately; root changes need a re-analysis. */
  updateService(id: string, patch: { name?: string; rootDir?: string; hosts?: string[]; bus?: string | null }): Service {
    const before = this.getService(id);
    this.store.tx(() => {
      if (patch.name !== undefined) this.store.run("UPDATE services SET name = ? WHERE id = ?", patch.name, id);
      if (patch.rootDir !== undefined) this.store.run("UPDATE services SET root_dir = ? WHERE id = ?", patch.rootDir, id);
      if (patch.hosts !== undefined) this.store.run("UPDATE services SET hosts_json = ? WHERE id = ?", JSON.stringify(patch.hosts), id);
      if (patch.bus !== undefined) {
        this.store.run("UPDATE services SET bus = ? WHERE id = ?", patch.bus || null, id);
        this.store.run("UPDATE endpoints SET bus = ? WHERE service_id = ? AND kind IN ('event-publish','event-subscribe')", patch.bus || null, id);
      }
      recordRevision(this.store, { targetType: "service", targetId: id, op: "update", before, after: patch });
      this.reconcileAll();
    });
    if (patch.rootDir !== undefined) this.markConfigChanged(before.repoId);
    this.changed("services");
    return this.getService(id);
  }

  removeService(id: string) {
    const svc = this.getService(id);
    if (svc.isDefault) throw new OtoroError("default-service", "The default service of a repository cannot be removed.");
    this.store.tx(() => {
      this.store.run("DELETE FROM services WHERE id = ?", id);
      recordRevision(this.store, { targetType: "service", targetId: id, op: "delete", before: svc });
    });
    this.markConfigChanged(svc.repoId);
  }

  private markConfigChanged(repoId: string) {
    this.store.run("UPDATE repos SET status = 'outdated' WHERE id = ? AND status = 'ready'", repoId);
    this.changed("services");
  }

  // ─── Analysis (SPEC §4, §5.3) ───────────────────────────────────────────

  analyze(repoIds?: string[], opts: { full?: boolean; signal?: AbortSignal; onProgress?: (p: AnalysisProgress) => void } = {}): Promise<AnalysisResult[]> {
    const run = async () => {
      const ids = repoIds?.length ? repoIds.map((r) => this.findRepo(r).id) : this.listRepos().map((r) => r.id);
      const results: AnalysisResult[] = [];
      for (const id of ids) {
        if (opts.signal?.aborted) break;
        results.push(await this.analyzeOne(id, opts));
      }
      return results;
    };
    const p = this.queue.then(run, run);
    this.queue = p.catch(() => undefined);
    return p;
  }

  cancelAnalysis() {
    for (const c of this.controllers) c.abort();
  }

  get analyzing(): boolean {
    return this.controllers.size > 0;
  }

  private async analyzeOne(repoId: string, opts: { full?: boolean; signal?: AbortSignal; onProgress?: (p: AnalysisProgress) => void }): Promise<AnalysisResult> {
    const started = Date.now();
    const repo = this.getRepo(repoId);
    const controller = new AbortController();
    const onOuterAbort = () => controller.abort();
    opts.signal?.addEventListener("abort", onOuterAbort, { once: true });
    this.controllers.add(controller);
    const signal = controller.signal;
    const progress = (phase: AnalysisProgress["phase"], done = 0, total = 0, message?: string) => {
      const p: AnalysisProgress = { repoId, repoName: repo.name, phase, done, total, message };
      opts.onProgress?.(p);
      this.emit({ type: "progress", progress: p });
    };
    const snapshotId = uuid();
    const prevStatus = repo.status;
    this.store.run("UPDATE repos SET status = 'analyzing' WHERE id = ?", repoId);
    this.changed("repos");

    const result: AnalysisResult = { repoId, repoName: repo.name, ok: false, status: "failed", commit: null, snapshotId: null, stats: null, reconcile: null, errors: [], durationMs: 0 };
    try {
      progress("resolve");
      if (!existsSync(repo.path)) throw new OtoroError("unreachable", `Repository path not found: ${repo.path}`);
      const commit = await resolveCommit(repo.path, repo.ref ?? "HEAD");
      result.commit = commit;
      const services = this.listServices(repoId);
      const configHash = hash(stableJson({ include: repo.include, exclude: repo.exclude, services: configFingerprint(services) }), ANALYZER_VERSION);
      this.store.run("UPDATE repos SET target_sha = ? WHERE id = ?", commit, repoId);

      progress("list");
      const tree = await listTree(repo.path, commit);
      const sel: FileSelection = selectFiles(tree, repo.include, repo.exclude);
      const prevFiles = new Map(
        repo.publishedSnapshotId
          ? this.store.all<Row>("SELECT path, blob_sha FROM snapshot_files WHERE snapshot_id = ? AND status = 'analyzed'", repo.publishedSnapshotId).map((r) => [String(r.path), String(r.blob_sha)])
          : [],
      );

      const facts = new Map<string, FileFacts>();
      const fresh: { sha: string; ext: string; facts: FileFacts }[] = [];
      const toRead: string[] = [];
      const extOf = (p: string) => extname(p) || ".ts";
      for (const f of sel.files) {
        const cached = opts.full ? undefined : this.store.get<Row>("SELECT facts_json FROM fact_cache WHERE blob_sha = ? AND ext = ? AND version = ?", f.sha, extOf(f.path), EXTRACTOR_VERSION);
        if (cached) facts.set(f.path, JSON.parse(String(cached.facts_json)));
        else toRead.push(f.sha);
      }
      const pathsBySha = new Map<string, string[]>();
      for (const f of sel.files) pathsBySha.set(f.sha, [...(pathsBySha.get(f.sha) ?? []), f.path]);

      const errors: AnalysisResult["errors"] = [];
      let done = sel.files.length - toRead.length;
      progress("extract", done, sel.files.length);
      const decoder = new TextDecoder("utf-8", { fatal: true });
      const pending: { sha: string; content: Buffer }[] = [];
      await readBlobs(repo.path, [...new Set(toRead)], (sha, content) => pending.push({ sha, content }), signal);
      for (const { sha, content } of pending) {
        if (signal.aborted) throw new OtoroError("aborted", "Analysis was cancelled");
        for (const path of pathsBySha.get(sha) ?? []) {
          let text: string;
          try {
            text = decoder.decode(content);
          } catch {
            errors.push({ path, message: "UTF-8 として読み取れません / not valid UTF-8" });
            continue;
          }
          const f = extractFile(path, text);
          facts.set(path, f);
          fresh.push({ sha, ext: extOf(path), facts: f });
          for (const e of f.parseErrors) errors.push({ path, line: e.line, column: e.column, message: e.message });
          done++;
          if (done % 25 === 0) {
            progress("extract", done, sel.files.length);
            await yieldToEventLoop();
          }
        }
      }
      if (signal.aborted) throw new OtoroError("aborted", "Analysis was cancelled");
      if (errors.length) {
        throw new OtoroError("parse-failed", `${errors.length} file(s) failed to parse; the previously published result is kept.`, errors);
      }

      progress("link", 0, 1);
      const linked = link({ repoId, commit, services, files: sel.files.map((f) => ({ path: f.path, facts: facts.get(f.path)! })) });
      await yieldToEventLoop();
      if (signal.aborted) throw new OtoroError("aborted", "Analysis was cancelled");

      const currentPaths = new Map(sel.files.map((f) => [f.path, f.sha]));
      let added = 0;
      let changedCount = 0;
      for (const [p, sha] of currentPaths) {
        if (!prevFiles.has(p)) added++;
        else if (prevFiles.get(p) !== sha) changedCount++;
      }
      const deleted = [...prevFiles.keys()].filter((p) => !currentPaths.has(p)).length;
      const stats = {
        files: sel.files.length,
        added,
        changed: changedCount,
        deleted,
        reused: sel.files.length - new Set(toRead).size,
        excluded: Object.values(sel.summary).reduce((a, b) => a + (b ?? 0), 0),
        symbols: linked.symbols.length,
        endpoints: linked.endpoints.length,
        guards: linked.guards.length,
        unresolved: linked.unresolved.length,
      };

      progress("commit");
      const rec = this.store.tx(() => {
        this.store.run(
          "INSERT INTO snapshots(id, repo_id, commit_sha, analyzer_version, config_hash, status, mode, started_at, finished_at, stats_json, errors_json) VALUES (?,?,?,?,?, 'success', ?, ?, ?, ?, '[]')",
          snapshotId, repoId, commit, ANALYZER_VERSION, configHash, opts.full ? "full" : "incremental", new Date(started).toISOString(), nowIso(), JSON.stringify({ ...stats, excludedByReason: sel.summary }),
        );
        const insFile = this.store.db.prepare("INSERT INTO snapshot_files(snapshot_id, path, blob_sha, status, reason) VALUES (?,?,?,?,?)");
        for (const f of sel.files) insFile.run(snapshotId, f.path, f.sha, "analyzed", null);
        for (const x of sel.excluded) insFile.run(snapshotId, x.path, null, "excluded", x.detail ? `${x.reason}: ${x.detail}` : x.reason);
        const insCache = this.store.db.prepare("INSERT OR IGNORE INTO fact_cache(blob_sha, ext, version, facts_json) VALUES (?,?,?,?)");
        for (const f of fresh) insCache.run(f.sha, f.ext, EXTRACTOR_VERSION, JSON.stringify(f.facts));
        this.replaceFacts(repoId, linked);
        this.store.run("UPDATE repos SET published_snapshot_id = ?, status = 'ready', last_error = NULL WHERE id = ?", snapshotId, repoId);
        return this.reconcileAll();
      });

      Object.assign(result, { ok: true, status: "success", snapshotId, stats, reconcile: rec });
      progress("done", sel.files.length, sel.files.length);
    } catch (e) {
      const err = e as OtoroError;
      const cancelled = err.code === "aborted" || signal.aborted;
      result.status = cancelled ? "cancelled" : "failed";
      result.errors = Array.isArray(err.details) ? (err.details as AnalysisResult["errors"]) : [{ path: "", message: err.message }];
      const nextStatus = err.code === "unreachable" ? "unreachable" : cancelled ? (prevStatus === "analyzing" ? "unanalyzed" : prevStatus) : "failed";
      this.store.tx(() => {
        this.store.run(
          "INSERT INTO snapshots(id, repo_id, commit_sha, analyzer_version, config_hash, status, mode, started_at, finished_at, stats_json, errors_json) VALUES (?,?,?,?,?,?,?,?,?, '{}', ?)",
          snapshotId, repoId, result.commit ?? "", ANALYZER_VERSION, "", result.status, opts.full ? "full" : "incremental", new Date(started).toISOString(), nowIso(), JSON.stringify(result.errors.slice(0, 500)),
        );
        this.store.run("UPDATE repos SET status = ?, last_error = ? WHERE id = ?", nextStatus, cancelled ? null : err.message, repoId);
      });
      progress(cancelled ? "cancelled" : "failed", 0, 0, err.message);
    } finally {
      this.controllers.delete(controller);
      opts.signal?.removeEventListener("abort", onOuterAbort);
      result.durationMs = Date.now() - started;
      this.changed("analysis");
    }
    return result;
  }

  private replaceFacts(repoId: string, linked: LinkedRepo) {
    for (const t of ["symbols", "calls", "endpoints", "guards", "unresolved"]) this.store.run(`DELETE FROM ${t} WHERE repo_id = ?`, repoId);
    const insSym = this.store.db.prepare(
      "INSERT INTO symbols(id, repo_id, service_id, path, kind, name, qualified_name, signature, start_line, end_line, exported, doc, commit_sha, syntax_hash, extra_json) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
    );
    for (const s of linked.symbols) {
      insSym.run(s.id, s.repoId, s.serviceId, s.path, s.kind, s.name, s.qualifiedName, s.signature, s.startLine, s.endLine, s.exported ? 1 : 0, s.doc, s.commit, s.syntaxHash,
        JSON.stringify({ docLines: s.docLines, members: s.members, readonlyMembers: s.readonlyMembers, paramTypes: s.paramTypes, roles: s.roles }));
    }
    const insCall = this.store.db.prepare("INSERT INTO calls(repo_id, from_symbol, to_symbol, path, line) VALUES (?,?,?,?,?)");
    for (const c of linked.calls) insCall.run(repoId, c.fromSymbolId, c.toSymbolId, c.path, c.line);
    const insEp = this.store.db.prepare(
      "INSERT INTO endpoints(id, repo_id, service_id, symbol_id, kind, method, url, origin, http_path, bus, topic, contract_key, status, reason, adapter, occurrences_json) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
    );
    for (const e of linked.endpoints) insEp.run(e.id, e.repoId, e.serviceId, e.symbolId, e.kind, e.method, e.url, e.origin, e.httpPath, e.bus, e.topic, e.key, e.status, e.reason, e.adapter, JSON.stringify(e.occurrences));
    const insG = this.store.db.prepare(
      "INSERT INTO guards(id, repo_id, symbol_id, symbol, path, start_line, end_line, reject_when, throws, message, method, syntax_hash, commit_sha) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?)",
    );
    for (const g of linked.guards) insG.run(g.id, g.repoId, g.symbolId, g.symbol, g.path, g.startLine, g.endLine, g.rejectWhen, g.throws, g.message, g.method, g.syntaxHash, g.commit);
    const insU = this.store.db.prepare("INSERT INTO unresolved(repo_id, path, line, kind, detail, reason) VALUES (?,?,?,?,?,?)");
    for (const u of linked.unresolved) insU.run(u.repoId, u.path, u.line, u.kind, u.detail, u.reason);
  }

  /** Re-match every contract and re-derive every proposal from the published facts of all active repositories. */
  private reconcileAll(): ReconcileStats {
    const facts = this.loadFacts();
    const active = new Set(this.listRepos().map((r) => r.id));
    const match = matchContracts(facts.endpoints, facts.services);
    const generated = generateProposals(facts, this.locale);
    return reconcile(this.store, generated, match, active);
  }

  loadFacts(): FactSet {
    const services = this.listServices();
    const symbols = this.store.all<Row>("SELECT s.* FROM symbols s JOIN repos r ON r.id = s.repo_id WHERE r.removed_at IS NULL ORDER BY s.id").map(rowToSymbol);
    const endpoints = this.store.all<Row>("SELECT e.* FROM endpoints e JOIN repos r ON r.id = e.repo_id WHERE r.removed_at IS NULL ORDER BY e.id").map(rowToEndpoint);
    // Bus settings are read live so a changed setting is matched without re-analysis.
    const busBySvc = new Map(services.map((s) => [s.id, s.bus]));
    for (const e of endpoints) if (e.kind.startsWith("event") && e.serviceId) e.bus = busBySvc.get(e.serviceId) ?? null;
    const guards = this.store.all<Row>("SELECT g.* FROM guards g JOIN repos r ON r.id = g.repo_id WHERE r.removed_at IS NULL ORDER BY g.id").map(rowToGuard);
    return { services, symbols, endpoints, guards };
  }

  snapshots(repoId: string, limit = 20) {
    return this.store
      .all<Row>("SELECT * FROM snapshots WHERE repo_id = ? ORDER BY started_at DESC LIMIT ?", repoId, limit)
      .map((r) => ({
        id: String(r.id),
        repoId: String(r.repo_id),
        commit: String(r.commit_sha),
        status: String(r.status),
        mode: String(r.mode),
        startedAt: String(r.started_at),
        finishedAt: r.finished_at ? String(r.finished_at) : null,
        stats: json<Record<string, unknown>>(r.stats_json, {}),
        errors: json<AnalysisResult["errors"]>(r.errors_json, []),
      }));
  }

  excludedFiles(repoId: string) {
    const repo = this.getRepo(repoId);
    if (!repo.publishedSnapshotId) return [];
    return this.store.all<Row>("SELECT path, reason FROM snapshot_files WHERE snapshot_id = ? AND status = 'excluded' ORDER BY path", repo.publishedSnapshotId).map((r) => ({ path: String(r.path), reason: String(r.reason) }));
  }

  files(repoId: string) {
    const repo = this.getRepo(repoId);
    if (!repo.publishedSnapshotId) return [];
    return this.store.all<Row>("SELECT path, blob_sha FROM snapshot_files WHERE snapshot_id = ? AND status = 'analyzed' ORDER BY path", repo.publishedSnapshotId).map((r) => ({ path: String(r.path), blob: String(r.blob_sha) }));
  }

  // ─── Code facts ─────────────────────────────────────────────────────────

  symbols(filter: { repoId?: string; path?: string; ids?: string[] } = {}): LinkedSymbol[] {
    if (filter.ids) {
      return filter.ids.map((id) => this.store.get<Row>("SELECT * FROM symbols WHERE id = ?", id)).filter(Boolean).map((r) => rowToSymbol(r!));
    }
    if (filter.repoId && filter.path) return this.store.all<Row>("SELECT * FROM symbols WHERE repo_id = ? AND path = ? ORDER BY start_line", filter.repoId, filter.path).map(rowToSymbol);
    if (filter.repoId) return this.store.all<Row>("SELECT * FROM symbols WHERE repo_id = ? ORDER BY path, start_line", filter.repoId).map(rowToSymbol);
    return this.loadFacts().symbols;
  }

  getSymbol(id: string): LinkedSymbol | null {
    const r = this.store.get<Row>("SELECT * FROM symbols WHERE id = ?", id);
    return r ? rowToSymbol(r) : null;
  }

  endpoints(filter: { repoId?: string; status?: string } = {}): Endpoint[] {
    let rows = this.loadFacts().endpoints;
    if (filter.repoId) rows = rows.filter((e) => e.repoId === filter.repoId);
    if (filter.status) rows = rows.filter((e) => e.status === filter.status);
    return rows;
  }

  unresolved(repoId?: string) {
    const eps = this.endpoints({ repoId }).filter((e) => e.status !== "matched");
    const refs = (repoId ? this.store.all<Row>("SELECT * FROM unresolved WHERE repo_id = ? ORDER BY path, line", repoId) : this.store.all<Row>("SELECT u.* FROM unresolved u JOIN repos r ON r.id = u.repo_id WHERE r.removed_at IS NULL ORDER BY u.repo_id, u.path, u.line")).map(rowToUnresolved);
    return { endpoints: eps, references: refs.filter((r) => !r.kind.startsWith("http") && !r.kind.startsWith("event")) };
  }

  /** Source at the recorded commit (SPEC §5.3-5): never substitute the current file. */
  async readSource(repoId: string, commit: string, path: string): Promise<{ ok: true; content: string } | { ok: false; reason: string }> {
    const repo = this.getRepo(repoId);
    if (!existsSync(repo.path)) return { ok: false, reason: "repository-unreachable" };
    if (!(await hasCommit(repo.path, commit))) return { ok: false, reason: "commit-missing" };
    try {
      return { ok: true, content: await readFileAt(repo.path, commit, path) };
    } catch {
      return { ok: false, reason: "file-missing" };
    }
  }

  // ─── Ontology: reading ──────────────────────────────────────────────────

  concepts(filter: { status?: string[]; kind?: string[]; contextId?: string; includeRejected?: boolean } = {}): Concept[] {
    let rows = this.store.all<Row>("SELECT * FROM concepts ORDER BY kind, name, id").map(rowToConcept);
    if (!filter.includeRejected && !filter.status) rows = rows.filter((c) => c.status !== "rejected");
    if (filter.status) rows = rows.filter((c) => filter.status!.includes(c.status));
    if (filter.kind) rows = rows.filter((c) => filter.kind!.includes(c.kind));
    if (filter.contextId) rows = rows.filter((c) => c.contextId === filter.contextId || c.id === filter.contextId);
    return rows;
  }

  getConcept(id: string): Concept {
    const r = this.store.get<Row>("SELECT * FROM concepts WHERE id = ?", id);
    if (!r) throw new OtoroError("concept-not-found", `Unknown concept: ${id}`);
    return rowToConcept(r);
  }

  findConcept(term: string): Concept | null {
    const all = this.concepts();
    const t = term.normalize("NFKC").toLowerCase();
    return (
      all.find((c) => c.id === term) ??
      all.find((c) => c.status === "accepted" && c.name.normalize("NFKC").toLowerCase() === t) ??
      all.find((c) => c.status === "accepted" && c.aliases.some((a) => a.normalize("NFKC").toLowerCase() === t)) ??
      all.find((c) => c.name.normalize("NFKC").toLowerCase() === t) ??
      all.find((c) => c.aliases.some((a) => a.normalize("NFKC").toLowerCase() === t)) ??
      null
    );
  }

  relations(filter: { nodeId?: string; type?: RelationType; status?: string[]; includeRejected?: boolean } = {}): Relation[] {
    let rows = filter.nodeId
      ? this.store.all<Row>("SELECT * FROM relations WHERE from_id = ? OR to_id = ? ORDER BY type, id", filter.nodeId, filter.nodeId)
      : this.store.all<Row>("SELECT * FROM relations ORDER BY type, id");
    let rels = rows.map(rowToRelation);
    if (filter.type) rels = rels.filter((r) => r.type === filter.type);
    if (filter.status) rels = rels.filter((r) => filter.status!.includes(r.status));
    else if (!filter.includeRejected) rels = rels.filter((r) => r.status !== "rejected");
    rows = [];
    return rels;
  }

  getRelation(id: string): Relation {
    const r = this.store.get<Row>("SELECT * FROM relations WHERE id = ?", id);
    if (!r) throw new OtoroError("relation-not-found", `Unknown relation: ${id}`);
    return rowToRelation(r);
  }

  evidenceFor(ownerType: Evidence["ownerType"], ownerId: string): Evidence[] {
    return this.store.all<Row>("SELECT * FROM evidence WHERE owner_type = ? AND owner_id = ? ORDER BY role, path, start_line", ownerType, ownerId).map(rowToEvidence);
  }

  history(targetType: RevisionRecord["targetType"], targetId: string): RevisionRecord[] {
    return this.store.all<Row>("SELECT * FROM revisions WHERE target_type = ? AND target_id = ? ORDER BY seq", targetType, targetId).map(rowToRevision);
  }

  recentHistory(limit = 50): RevisionRecord[] {
    return this.store.all<Row>("SELECT * FROM revisions ORDER BY seq DESC LIMIT ?", limit).map(rowToRevision);
  }

  connections(filter: { repoId?: string; includeDetached?: boolean; includeRejected?: boolean; status?: string[] } = {}): Connection[] {
    let rows = this.store.all<Row>("SELECT * FROM connections ORDER BY kind, contract, id").map(rowToConnection);
    if (!filter.includeDetached) rows = rows.filter((c) => !c.detached);
    if (filter.status) rows = rows.filter((c) => filter.status!.includes(c.status));
    else if (!filter.includeRejected) rows = rows.filter((c) => c.status !== "rejected");
    if (filter.repoId) rows = rows.filter((c) => c.fromRepoId === filter.repoId || c.toRepoId === filter.repoId);
    return rows;
  }

  getConnection(id: string): Connection {
    const r = this.store.get<Row>("SELECT * FROM connections WHERE id = ?", id);
    if (!r) throw new OtoroError("connection-not-found", `Unknown connection: ${id}`);
    return rowToConnection(r);
  }

  /** Node kind lookup for relation validation. */
  nodeKind(id: string): NodeKind | null {
    const c = this.store.get<Row>("SELECT kind FROM concepts WHERE id = ?", id);
    if (c) return c.kind as NodeKind;
    if (this.store.get("SELECT id FROM symbols WHERE id = ?", id)) return "Symbol";
    if (this.store.get("SELECT id FROM relations WHERE from_id = ? AND from_kind = 'Symbol'", id)) return "Symbol";
    if (id.startsWith("channel:")) return "EventChannel";
    if (id.startsWith("http:")) return "HttpOperation";
    if (this.store.get("SELECT id FROM services WHERE id = ?", id)) return "Service";
    if (this.store.get("SELECT id FROM repos WHERE id = ?", id)) return "Repository";
    return null;
  }

  // ─── Ontology: editing & review (SPEC §2.1 review screen, §5.2) ─────────

  createConcept(input: { kind: CandidateKind; name: string; definition?: string; aliases?: string[]; contextId?: string | null; status?: "candidate" | "accepted"; reason?: string }): Concept {
    const id = uuid();
    const now = nowIso();
    const status = input.status ?? "accepted";
    const draft: Concept = {
      id,
      kind: input.kind,
      name: input.name.trim(),
      definition: input.definition ?? "",
      aliases: dedupe(input.aliases ?? []),
      contextId: input.kind === "Context" ? null : input.contextId ?? null,
      status,
      origin: "manual",
      freshness: "valid",
      revision: 1,
      proposalReason: null,
      draftDefinition: null,
      createdAt: now,
      updatedAt: now,
    };
    const warnings = status === "accepted" ? this.validateConcept(draft) : [];
    this.store.tx(() => {
      this.store.run(
        "INSERT INTO concepts(id, kind, name, definition, aliases_json, context_id, status, origin, freshness, revision, created_at, updated_at) VALUES (?,?,?,?,?,?,?, 'manual', 'valid', 1, ?, ?)",
        id, draft.kind, draft.name, draft.definition, JSON.stringify(draft.aliases), draft.contextId, status, now, now,
      );
      recordRevision(this.store, { targetType: "concept", targetId: id, op: "create", after: draft, reason: input.reason ?? null });
    });
    this.changed("ontology");
    return Object.assign(this.getConcept(id), { warnings });
  }

  /** Validate a concept for acceptance. Throws on errors; returns warnings. */
  validateConcept(c: Pick<Concept, "id" | "kind" | "name" | "contextId">): string[] {
    if (!c.name.trim()) throw new OtoroError("name-required", "代表名は必須です / a name is required");
    if (!(CONCEPT_KINDS as readonly string[]).includes(c.kind)) {
      throw new OtoroError("kind-required", "承認するには種類を決めてください / choose a kind before accepting");
    }
    if (c.kind !== "Context") {
      if (!c.contextId) throw new OtoroError("context-required", "承認するには所属領域 (Context) を 1 つ指定してください / accepted concepts need a Context");
      const ctx = this.store.get<Row>("SELECT kind, status FROM concepts WHERE id = ?", c.contextId);
      if (!ctx || ctx.kind !== "Context") throw new OtoroError("context-invalid", "所属領域には Context を指定してください / contextId must point to a Context");
      if (ctx.status !== "accepted") throw new OtoroError("context-not-accepted", "所属領域を先に承認してください / accept the Context first");
    }
    const warnings: string[] = [];
    const dup = this.store.get<Row>(
      "SELECT id FROM concepts WHERE id <> ? AND kind = ? AND COALESCE(context_id, '') = COALESCE(?, '') AND lower(name) = lower(?) AND status = 'accepted'",
      c.id, c.kind, c.contextId, c.name,
    );
    if (dup) warnings.push(`同じ領域・種類に同名の概念があります / another ${c.kind} named "${c.name}" exists in this context`);
    return warnings;
  }

  private checkRevision(current: { revision: number }, expected?: number) {
    if (expected !== undefined && expected !== current.revision) {
      throw new OtoroError("revision-conflict", `別の変更が先に保存されました (rev ${current.revision}) / the item changed (rev ${current.revision}); reload and retry`, { current: current.revision });
    }
  }

  updateConcept(id: string, patch: { kind?: CandidateKind; name?: string; definition?: string; aliases?: string[]; contextId?: string | null; reason?: string }, expectedRevision?: number): Concept & { warnings: string[] } {
    const before = this.getConcept(id);
    this.checkRevision(before, expectedRevision);
    const after: Concept = {
      ...before,
      kind: patch.kind ?? before.kind,
      name: patch.name !== undefined ? patch.name.trim() : before.name,
      definition: patch.definition ?? before.definition,
      aliases: patch.aliases ? dedupe(patch.aliases) : before.aliases,
      contextId: patch.contextId !== undefined ? patch.contextId : before.contextId,
    };
    if (after.kind === "Context") after.contextId = null;
    const warnings = after.status === "accepted" ? this.validateConcept(after) : [];
    if (after.kind !== before.kind) {
      // Changing kind must keep existing accepted relations valid.
      for (const r of this.relations({ nodeId: id })) {
        if (r.status === "rejected") continue;
        const fromKind = r.fromId === id ? after.kind : r.fromKind;
        const toKind = r.toId === id ? after.kind : r.toKind;
        const issue = checkRelationKinds(r.type, fromKind, toKind);
        if (issue && r.status === "accepted") throw new OtoroError("type-constraint", issue.message);
      }
    }
    this.store.tx(() => {
      this.store.run(
        "UPDATE concepts SET kind=?, name=?, definition=?, aliases_json=?, context_id=?, revision=revision+1, updated_at=? WHERE id=?",
        after.kind, after.name, after.definition, JSON.stringify(after.aliases), after.contextId, nowIso(), id,
      );
      this.store.run("UPDATE relations SET from_kind = ? WHERE from_id = ?", after.kind, id);
      this.store.run("UPDATE relations SET to_kind = ? WHERE to_id = ?", after.kind, id);
      recordRevision(this.store, { targetType: "concept", targetId: id, op: "update", before, after, reason: patch.reason ?? null, evidence: this.evidenceFor("concept", id) });
    });
    this.changed("ontology");
    return Object.assign(this.getConcept(id), { warnings });
  }

  acceptConcept(id: string, patch: { kind?: ConceptKind; name?: string; definition?: string; aliases?: string[]; contextId?: string | null; reason?: string } = {}, expectedRevision?: number): Concept & { warnings: string[] } {
    const before = this.getConcept(id);
    this.checkRevision(before, expectedRevision);
    let warnings: string[] = [];
    this.store.tx(() => {
      const after: Concept = {
        ...before,
        kind: patch.kind ?? before.kind,
        name: patch.name !== undefined ? patch.name.trim() : before.name,
        definition: patch.definition ?? before.definition,
        aliases: patch.aliases ? dedupe(patch.aliases) : before.aliases,
        contextId: patch.contextId !== undefined ? patch.contextId : before.contextId,
        status: "accepted",
      };
      if (after.kind === "Context") after.contextId = null;
      warnings = this.validateConcept(after);
      this.store.run(
        "UPDATE concepts SET kind=?, name=?, definition=?, aliases_json=?, context_id=?, status='accepted', revision=revision+1, updated_at=? WHERE id=?",
        after.kind, after.name, after.definition, JSON.stringify(after.aliases), after.contextId, nowIso(), id,
      );
      this.store.run("UPDATE relations SET from_kind = ? WHERE from_id = ?", after.kind, id);
      this.store.run("UPDATE relations SET to_kind = ? WHERE to_id = ?", after.kind, id);
      recordRevision(this.store, { targetType: "concept", targetId: id, op: "accept", before, after, reason: patch.reason ?? null, evidence: this.evidenceFor("concept", id) });
    });
    this.changed("ontology");
    return Object.assign(this.getConcept(id), { warnings });
  }

  rejectConcept(id: string, reason?: string, expectedRevision?: number): Concept {
    const before = this.getConcept(id);
    this.checkRevision(before, expectedRevision);
    this.store.tx(() => {
      this.store.run("UPDATE concepts SET status='rejected', revision=revision+1, updated_at=? WHERE id=?", nowIso(), id);
      // Candidate relations that hang off a rejected concept go with it.
      for (const r of this.relations({ nodeId: id, status: ["candidate"] })) {
        this.store.run("UPDATE relations SET status='rejected', revision=revision+1, updated_at=? WHERE id=?", nowIso(), r.id);
      }
      recordRevision(this.store, { targetType: "concept", targetId: id, op: "reject", before, after: { ...before, status: "rejected" }, reason: reason ?? null, evidence: this.evidenceFor("concept", id) });
    });
    this.changed("ontology");
    return this.getConcept(id);
  }

  /** Link a candidate to an existing concept ("既存概念への紐付け"): evidence, aliases and relations move over. */
  mergeConcept(candidateId: string, intoId: string, reason?: string): Concept {
    if (candidateId === intoId) throw new OtoroError("self-merge", "Cannot merge a concept into itself.");
    const cand = this.getConcept(candidateId);
    const into = this.getConcept(intoId);
    if (cand.status === "accepted") throw new OtoroError("merge-accepted", "Only candidates can be linked into another concept.");
    this.store.tx(() => {
      const aliases = dedupe([...into.aliases, ...cand.aliases, ...(cand.name !== into.name ? [cand.name] : [])]);
      this.store.run("UPDATE concepts SET aliases_json = ?, revision = revision + 1, updated_at = ? WHERE id = ?", JSON.stringify(aliases), nowIso(), intoId);
      for (const r of this.relations({ nodeId: candidateId, includeRejected: true })) {
        const fromId = r.fromId === candidateId ? intoId : r.fromId;
        const toId = r.toId === candidateId ? intoId : r.toId;
        const fromKind = r.fromId === candidateId ? into.kind : r.fromKind;
        const toKind = r.toId === candidateId ? into.kind : r.toKind;
        const dup = this.store.get<Row>("SELECT id FROM relations WHERE from_id = ? AND type = ? AND to_id = ? AND id <> ?", fromId, r.type, toId, r.id);
        if (dup || fromId === toId || checkRelationKinds(r.type, fromKind, toKind)) {
          this.store.run("DELETE FROM evidence WHERE owner_type='relation' AND owner_id = ?", r.id);
          this.store.run("DELETE FROM relations WHERE id = ?", r.id);
          if (dup) this.store.run("UPDATE proposals SET target_id = ? WHERE target_id = ?", String(dup.id), r.id);
          continue;
        }
        this.store.run("UPDATE relations SET from_id=?, from_kind=?, to_id=?, to_kind=?, updated_at=? WHERE id=?", fromId, fromKind, toId, toKind, nowIso(), r.id);
      }
      this.store.run("UPDATE evidence SET owner_id = ? WHERE owner_type = 'concept' AND owner_id = ?", intoId, candidateId);
      this.store.run("UPDATE proposals SET target_id = ?, decision = 'merged' WHERE kind = 'concept' AND target_id = ?", intoId, candidateId);
      this.store.run("UPDATE concepts SET context_id = ? WHERE context_id = ?", intoId, candidateId);
      this.store.run("DELETE FROM concepts WHERE id = ?", candidateId);
      recordRevision(this.store, { targetType: "concept", targetId: intoId, op: "merge", before: cand, after: { into: intoId }, reason: reason ?? null });
      recordRevision(this.store, { targetType: "concept", targetId: candidateId, op: "merged-into", before: cand, after: { into: intoId }, reason: reason ?? null });
    });
    this.changed("ontology");
    return this.getConcept(intoId);
  }

  deleteConcept(id: string, reason?: string) {
    const before = this.getConcept(id);
    if (before.status === "accepted") throw new OtoroError("delete-accepted", "Accepted concepts cannot be deleted; reject them instead so the decision is kept.");
    this.store.tx(() => {
      deleteConcept(this.store, id);
      this.store.run("UPDATE proposals SET target_id = NULL WHERE target_id = ?", id);
      recordRevision(this.store, { targetType: "concept", targetId: id, op: "delete", before, reason: reason ?? null });
    });
    this.changed("ontology");
  }

  createRelation(input: { fromId: string; type: RelationType; toId: string; reason?: string; status?: "candidate" | "accepted"; acceptEndpoints?: boolean }): Relation {
    const { fromId, toId, type } = input;
    const rule = RELATION_RULES[type];
    if (!rule) throw new OtoroError("unknown-relation", `Unknown relation type: ${type}`);
    if (rule.derived) throw new OtoroError("derived-relation", `${type} は解析から導出される関係のため手動では登録できません / ${type} is derived from code and cannot be stored manually`);
    if (fromId === toId) throw new OtoroError("self-relation", "自己への関係は登録できません / a node cannot relate to itself");
    const fromKind = this.nodeKind(fromId);
    const toKind = this.nodeKind(toId);
    if (!fromKind) throw new OtoroError("node-not-found", `Unknown node: ${fromId}`);
    if (!toKind) throw new OtoroError("node-not-found", `Unknown node: ${toId}`);
    const issue = checkRelationKinds(type, fromKind, toKind);
    if (issue) throw new OtoroError(issue.code, issue.message, { fromKind, toKind, type });
    if (rule.reasonRequired && !input.reason?.trim()) throw new OtoroError("reason-required", `${type} には理由が必要です / ${type} requires a reason`);
    const existing = this.store.get<Row>("SELECT * FROM relations WHERE from_id = ? AND type = ? AND to_id = ?", fromId, type, toId) ??
      (rule.symmetric ? this.store.get<Row>("SELECT * FROM relations WHERE from_id = ? AND type = ? AND to_id = ?", toId, type, fromId) : undefined);
    const status = input.status ?? "accepted";
    if (existing && existing.status !== "rejected") throw new OtoroError("duplicate-relation", "同じ関係が既に登録されています / this relation already exists", { id: existing.id });
    const id = existing ? String(existing.id) : uuid();
    const now = nowIso();
    this.store.tx(() => {
      if (status === "accepted") this.ensureEndpointsAccepted(fromId, toId, !!input.acceptEndpoints);
      if (existing) {
        this.store.run("UPDATE relations SET status=?, origin='manual', reason=?, revision=revision+1, updated_at=? WHERE id=?", status, input.reason ?? null, now, id);
      } else {
        this.store.run(
          "INSERT INTO relations(id, from_id, from_kind, type, to_id, to_kind, origin, status, freshness, reason, revision, created_at, updated_at) VALUES (?,?,?,?,?,?, 'manual', ?, 'valid', ?, 1, ?, ?)",
          id, fromId, fromKind, type, toId, toKind, status, input.reason ?? null, now, now,
        );
      }
      recordRevision(this.store, { targetType: "relation", targetId: id, op: existing ? "relink" : "create", after: { fromId, type, toId, status }, reason: input.reason ?? null });
    });
    this.changed("ontology");
    return this.getRelation(id);
  }

  private ensureEndpointsAccepted(fromId: string, toId: string, acceptEndpoints: boolean) {
    for (const nid of [fromId, toId]) {
      const c = this.store.get<Row>("SELECT * FROM concepts WHERE id = ?", nid);
      if (!c || c.status === "accepted") continue;
      if (!acceptEndpoints) {
        throw new OtoroError("endpoint-not-accepted", `「${c.name}」が未承認です。両端と同時に承認してください / "${c.name}" is not accepted yet; accept both ends together`, { conceptId: nid });
      }
      this.acceptConceptInTx(rowToConcept(c));
    }
  }

  private acceptConceptInTx(c: Concept) {
    this.validateConcept(c);
    this.store.run("UPDATE concepts SET status='accepted', revision=revision+1, updated_at=? WHERE id=?", nowIso(), c.id);
    recordRevision(this.store, { targetType: "concept", targetId: c.id, op: "accept", before: c, after: { ...c, status: "accepted" }, reason: "accepted together with a relation" });
  }

  acceptRelation(id: string, opts: { acceptEndpoints?: boolean; reason?: string } = {}, expectedRevision?: number): Relation {
    const before = this.getRelation(id);
    this.checkRevision(before, expectedRevision);
    const issue = checkRelationKinds(before.type, this.nodeKind(before.fromId) ?? before.fromKind, this.nodeKind(before.toId) ?? before.toKind);
    if (issue) throw new OtoroError(issue.code, issue.message);
    if (RELATION_RULES[before.type].reasonRequired && !(opts.reason ?? before.reason)) throw new OtoroError("reason-required", `${before.type} requires a reason`);
    this.store.tx(() => {
      this.ensureEndpointsAccepted(before.fromId, before.toId, !!opts.acceptEndpoints);
      this.store.run("UPDATE relations SET status='accepted', reason=COALESCE(?, reason), revision=revision+1, updated_at=? WHERE id=?", opts.reason ?? null, nowIso(), id);
      recordRevision(this.store, { targetType: "relation", targetId: id, op: "accept", before, after: { ...before, status: "accepted" }, reason: opts.reason ?? null, evidence: this.evidenceFor("relation", id) });
    });
    this.changed("ontology");
    return this.getRelation(id);
  }

  /** Reject a candidate, or unlink an accepted relation; both keep their history. */
  rejectRelation(id: string, reason?: string, expectedRevision?: number): Relation {
    const before = this.getRelation(id);
    this.checkRevision(before, expectedRevision);
    this.store.tx(() => {
      this.store.run("UPDATE relations SET status='rejected', revision=revision+1, updated_at=? WHERE id=?", nowIso(), id);
      recordRevision(this.store, { targetType: "relation", targetId: id, op: before.status === "accepted" ? "unlink" : "reject", before, after: { ...before, status: "rejected" }, reason: reason ?? null, evidence: this.evidenceFor("relation", id) });
    });
    this.changed("ontology");
    return this.getRelation(id);
  }

  acceptConnection(id: string, reason?: string, expectedRevision?: number): Connection {
    const before = this.getConnection(id);
    this.checkRevision(before, expectedRevision);
    this.store.tx(() => {
      this.store.run("UPDATE connections SET status='accepted', revision=revision+1, updated_at=? WHERE id=?", nowIso(), id);
      recordRevision(this.store, { targetType: "connection", targetId: id, op: "accept", before, reason: reason ?? null, evidence: this.evidenceFor("connection", id) });
    });
    this.changed("ontology");
    return this.getConnection(id);
  }

  rejectConnection(id: string, reason?: string, expectedRevision?: number): Connection {
    const before = this.getConnection(id);
    this.checkRevision(before, expectedRevision);
    this.store.tx(() => {
      this.store.run("UPDATE connections SET status='rejected', revision=revision+1, updated_at=? WHERE id=?", nowIso(), id);
      recordRevision(this.store, { targetType: "connection", targetId: id, op: before.status === "accepted" ? "unlink" : "reject", before, reason: reason ?? null, evidence: this.evidenceFor("connection", id) });
    });
    this.changed("ontology");
    return this.getConnection(id);
  }

  /**
   * Resolve "要再確認" on an owner (SPEC §5.2 conflict handling):
   *  - adopt: take the analyzer's new reading (evidence moves to the new code, draft definition updated)
   *  - keep:  keep the human definition, and confirm it against the new code
   *  - detach: drop the stale evidence from this owner
   */
  resolveStale(ownerType: Evidence["ownerType"], ownerId: string, mode: "adopt" | "keep" | "detach", reason?: string) {
    const stale = this.evidenceFor(ownerType, ownerId).filter((e) => e.state === "stale");
    this.store.tx(() => {
      for (const e of stale) {
        if (mode === "detach" || !e.current) {
          this.store.run("DELETE FROM evidence WHERE id = ?", e.id);
          continue;
        }
        const cur = e.current as Evidence["current"] & { syntaxHash?: string | null };
        this.store.run(
          "UPDATE evidence SET commit_sha=?, path=?, start_line=?, end_line=?, note=COALESCE(?, note), syntax_hash=?, state='valid', stale_reason=NULL, current_json=NULL, updated_at=? WHERE id=?",
          cur!.commit, cur!.path, cur!.startLine, cur!.endLine, cur!.text ?? null, cur!.syntaxHash ?? e.syntaxHash, nowIso(), e.id,
        );
      }
      if (ownerType === "concept" && mode === "adopt") {
        const row = this.store.get<Row>("SELECT payload_json FROM proposals WHERE target_id = ? AND active = 1 ORDER BY updated_at DESC LIMIT 1", ownerId);
        const p = json<{ definition?: string } | null>(row?.payload_json, null);
        if (p?.definition) this.store.run("UPDATE concepts SET draft_definition = ? WHERE id = ?", p.definition, ownerId);
      }
      if (ownerType === "connection") {
        this.store.run("UPDATE connections SET freshness='valid', stale_reason=NULL WHERE id = ? AND ? = 'keep'", ownerId, mode);
      }
      recomputeFreshness(this.store);
      recordRevision(this.store, { targetType: ownerType, targetId: ownerId, op: `resolve-${mode}`, before: stale, reason: reason ?? null });
    });
    this.changed("ontology");
  }

  /** Attach manual evidence (a code range) to a concept or relation. */
  addEvidence(ownerType: "concept" | "relation", ownerId: string, ev: { repoId: string; commit: string; path: string; startLine: number; endLine: number; note?: string }) {
    const id = "ev_" + uuid();
    const now = nowIso();
    this.store.tx(() => {
      this.store.run(
        `INSERT INTO evidence(id, owner_type, owner_id, role, repo_id, commit_sha, path, start_line, end_line, symbol, syntax_hash, method, note, state, origin, created_at, updated_at)
         VALUES (?,?,?, 'manual', ?,?,?,?,?, NULL, NULL, 'manual', ?, 'valid', 'manual', ?, ?)`,
        id, ownerType, ownerId, ev.repoId, ev.commit, ev.path, ev.startLine, ev.endLine, ev.note ?? null, now, now,
      );
      recordRevision(this.store, { targetType: ownerType, targetId: ownerId, op: "add-evidence", after: ev, reason: ev.note ?? null });
    });
    this.changed("ontology");
    return id;
  }

  // ─── Backup / restore (SPEC §5.4) ───────────────────────────────────────

  backup(file: string) {
    const abs = resolve(file);
    if (existsSync(abs)) rmSync(abs);
    this.store.backupTo(abs);
    return abs;
  }

  static restore(backupFile: string, dir: string): Workspace {
    const abs = resolve(dir);
    mkdirSync(abs, { recursive: true });
    const target = join(abs, DB_FILE);
    for (const suffix of ["", "-wal", "-shm"]) if (existsSync(target + suffix)) rmSync(target + suffix);
    copyFileSync(resolve(backupFile), target);
    return Workspace.open(abs);
  }

  realPath(p: string) {
    return realpathSync(p);
  }
}

export type WorkspaceEvent =
  | { type: "changed"; what: string; version: number }
  | { type: "progress"; progress: AnalysisProgress };

function dedupe(items: string[]): string[] {
  return [...new Set(items.map((a) => a.trim()).filter(Boolean))];
}
