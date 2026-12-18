/**
 * Local SQLite store (SPEC §5.1). One database per workspace; nodes and directed relations
 * live in tables indexed by endpoints, type and contract key. Everything derived from code
 * (symbols, calls, endpoints, guards) can be rebuilt; the ontology and decisions cannot.
 */
import { DatabaseSync, type SQLInputValue } from "node:sqlite";
import { SCHEMA_VERSION } from "./model.ts";
import { OtoroError } from "./util.ts";

const MIGRATIONS: string[] = [
  /* v1 */ `
  CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);

  CREATE TABLE repos (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    path TEXT NOT NULL,
    real_path TEXT NOT NULL,
    ref TEXT,
    ref_kind TEXT NOT NULL DEFAULT 'branch',
    include_json TEXT NOT NULL DEFAULT '[]',
    exclude_json TEXT NOT NULL DEFAULT '[]',
    status TEXT NOT NULL DEFAULT 'unanalyzed',
    published_snapshot_id TEXT,
    target_sha TEXT,
    last_error TEXT,
    remote_url TEXT,
    created_at TEXT NOT NULL,
    removed_at TEXT
  );
  CREATE INDEX repos_real_path ON repos(real_path);

  CREATE TABLE services (
    id TEXT PRIMARY KEY,
    repo_id TEXT NOT NULL REFERENCES repos(id),
    name TEXT NOT NULL,
    root_dir TEXT NOT NULL DEFAULT '',
    hosts_json TEXT NOT NULL DEFAULT '[]',
    bus TEXT,
    is_default INTEGER NOT NULL DEFAULT 0
  );
  CREATE INDEX services_repo ON services(repo_id);

  CREATE TABLE snapshots (
    id TEXT PRIMARY KEY,
    repo_id TEXT NOT NULL,
    commit_sha TEXT NOT NULL,
    analyzer_version TEXT NOT NULL,
    config_hash TEXT NOT NULL,
    status TEXT NOT NULL,
    mode TEXT NOT NULL,
    started_at TEXT NOT NULL,
    finished_at TEXT,
    stats_json TEXT NOT NULL DEFAULT '{}',
    errors_json TEXT NOT NULL DEFAULT '[]'
  );
  CREATE INDEX snapshots_repo ON snapshots(repo_id, started_at);

  CREATE TABLE snapshot_files (
    snapshot_id TEXT NOT NULL,
    path TEXT NOT NULL,
    blob_sha TEXT,
    status TEXT NOT NULL,
    reason TEXT,
    PRIMARY KEY (snapshot_id, path)
  );

  CREATE TABLE fact_cache (
    blob_sha TEXT NOT NULL,
    ext TEXT NOT NULL,
    version TEXT NOT NULL,
    facts_json TEXT NOT NULL,
    PRIMARY KEY (blob_sha, ext, version)
  );

  CREATE TABLE symbols (
    id TEXT PRIMARY KEY,
    repo_id TEXT NOT NULL,
    service_id TEXT,
    path TEXT NOT NULL,
    kind TEXT NOT NULL,
    name TEXT NOT NULL,
    qualified_name TEXT NOT NULL,
    signature TEXT,
    start_line INTEGER NOT NULL,
    end_line INTEGER NOT NULL,
    exported INTEGER NOT NULL,
    doc TEXT,
    commit_sha TEXT NOT NULL,
    syntax_hash TEXT NOT NULL,
    extra_json TEXT NOT NULL DEFAULT '{}'
  );
  CREATE INDEX symbols_repo_path ON symbols(repo_id, path);
  CREATE INDEX symbols_name ON symbols(name);

  CREATE TABLE calls (
    repo_id TEXT NOT NULL,
    from_symbol TEXT NOT NULL,
    to_symbol TEXT NOT NULL,
    path TEXT NOT NULL,
    line INTEGER NOT NULL
  );
  CREATE INDEX calls_to ON calls(to_symbol);
  CREATE INDEX calls_from ON calls(from_symbol);

  CREATE TABLE endpoints (
    id TEXT PRIMARY KEY,
    repo_id TEXT NOT NULL,
    service_id TEXT,
    symbol_id TEXT NOT NULL,
    kind TEXT NOT NULL,
    method TEXT,
    url TEXT,
    origin TEXT,
    http_path TEXT,
    bus TEXT,
    topic TEXT,
    contract_key TEXT,
    status TEXT NOT NULL,
    reason TEXT,
    adapter TEXT NOT NULL,
    occurrences_json TEXT NOT NULL
  );
  CREATE INDEX endpoints_key ON endpoints(kind, contract_key);
  CREATE INDEX endpoints_repo ON endpoints(repo_id);

  CREATE TABLE guards (
    id TEXT PRIMARY KEY,
    repo_id TEXT NOT NULL,
    symbol_id TEXT NOT NULL,
    symbol TEXT NOT NULL,
    path TEXT NOT NULL,
    start_line INTEGER NOT NULL,
    end_line INTEGER NOT NULL,
    reject_when TEXT NOT NULL,
    throws TEXT NOT NULL,
    message TEXT,
    method TEXT NOT NULL,
    syntax_hash TEXT NOT NULL,
    commit_sha TEXT NOT NULL
  );
  CREATE INDEX guards_symbol ON guards(symbol_id);

  CREATE TABLE unresolved (
    repo_id TEXT NOT NULL,
    path TEXT NOT NULL,
    line INTEGER NOT NULL,
    kind TEXT NOT NULL,
    detail TEXT NOT NULL,
    reason TEXT NOT NULL
  );
  CREATE INDEX unresolved_repo ON unresolved(repo_id);

  CREATE TABLE concepts (
    id TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    name TEXT NOT NULL,
    definition TEXT NOT NULL DEFAULT '',
    aliases_json TEXT NOT NULL DEFAULT '[]',
    context_id TEXT,
    status TEXT NOT NULL,
    origin TEXT NOT NULL,
    freshness TEXT NOT NULL DEFAULT 'valid',
    revision INTEGER NOT NULL DEFAULT 1,
    proposal_reason TEXT,
    draft_definition TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
  );
  CREATE INDEX concepts_context ON concepts(context_id);

  CREATE TABLE relations (
    id TEXT PRIMARY KEY,
    from_id TEXT NOT NULL,
    from_kind TEXT NOT NULL,
    type TEXT NOT NULL,
    to_id TEXT NOT NULL,
    to_kind TEXT NOT NULL,
    origin TEXT NOT NULL,
    status TEXT NOT NULL,
    freshness TEXT NOT NULL DEFAULT 'valid',
    reason TEXT,
    revision INTEGER NOT NULL DEFAULT 1,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
  );
  CREATE INDEX relations_from ON relations(from_id, type);
  CREATE INDEX relations_to ON relations(to_id, type);

  CREATE TABLE connections (
    id TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    contract TEXT NOT NULL,
    from_endpoint TEXT NOT NULL,
    to_endpoint TEXT NOT NULL,
    from_repo TEXT NOT NULL,
    to_repo TEXT NOT NULL,
    from_symbol_id TEXT NOT NULL,
    to_symbol_id TEXT NOT NULL,
    from_symbol TEXT NOT NULL,
    to_symbol TEXT NOT NULL,
    status TEXT NOT NULL,
    freshness TEXT NOT NULL DEFAULT 'valid',
    stale_reason TEXT,
    rule_version TEXT NOT NULL,
    config_json TEXT NOT NULL DEFAULT '{}',
    detached INTEGER NOT NULL DEFAULT 0,
    revision INTEGER NOT NULL DEFAULT 1,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
  );
  CREATE INDEX connections_repos ON connections(from_repo, to_repo);

  CREATE TABLE evidence (
    id TEXT PRIMARY KEY,
    owner_type TEXT NOT NULL,
    owner_id TEXT NOT NULL,
    role TEXT NOT NULL,
    repo_id TEXT NOT NULL,
    commit_sha TEXT NOT NULL,
    path TEXT NOT NULL,
    start_line INTEGER NOT NULL,
    end_line INTEGER NOT NULL,
    symbol TEXT,
    syntax_hash TEXT,
    method TEXT NOT NULL,
    note TEXT,
    state TEXT NOT NULL DEFAULT 'valid',
    stale_reason TEXT,
    current_json TEXT,
    origin TEXT NOT NULL DEFAULT 'extracted',
    anchor TEXT,
    proposal_key TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
  );
  CREATE INDEX evidence_owner ON evidence(owner_type, owner_id);
  CREATE INDEX evidence_location ON evidence(repo_id, path);

  CREATE TABLE proposals (
    key TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    target_id TEXT,
    input_hash TEXT NOT NULL,
    decision TEXT NOT NULL DEFAULT 'pending',
    payload_json TEXT NOT NULL,
    previous_json TEXT,
    active INTEGER NOT NULL DEFAULT 1,
    family TEXT,
    updated_at TEXT NOT NULL
  );
  CREATE INDEX proposals_family ON proposals(family);
  CREATE INDEX proposals_target ON proposals(target_id);

  CREATE TABLE revisions (
    id TEXT PRIMARY KEY,
    seq INTEGER NOT NULL,
    target_type TEXT NOT NULL,
    target_id TEXT NOT NULL,
    op TEXT NOT NULL,
    before_json TEXT,
    after_json TEXT,
    actor TEXT NOT NULL,
    at TEXT NOT NULL,
    reason TEXT,
    evidence_json TEXT
  );
  CREATE INDEX revisions_target ON revisions(target_type, target_id, seq);
  `,
];

export type Row = Record<string, unknown>;

export class Store {
  readonly db: DatabaseSync;
  private depth = 0;
  readonly path: string;

  constructor(path: string) {
    this.path = path;
    this.db = new DatabaseSync(path);
    this.db.exec("PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON; PRAGMA busy_timeout = 5000; PRAGMA synchronous = NORMAL;");
    this.migrate();
  }

  private migrate() {
    this.db.exec("CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL)");
    const current = Number(this.get<{ value: string }>("SELECT value FROM meta WHERE key = 'schema_version'")?.value ?? 0);
    if (current > SCHEMA_VERSION) {
      throw new OtoroError("schema-too-new", `This workspace uses schema v${current}; this Otoro supports up to v${SCHEMA_VERSION}. Please upgrade Otoro.`);
    }
    for (let v = current; v < MIGRATIONS.length; v++) {
      this.tx(() => {
        const sql = v === 0 ? MIGRATIONS[0].replace("CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);", "") : MIGRATIONS[v];
        this.db.exec(sql);
        this.run("INSERT INTO meta(key, value) VALUES ('schema_version', ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value", String(v + 1));
      });
    }
    if (!this.get("SELECT value FROM meta WHERE key = 'workspace_id'")) {
      this.run("INSERT INTO meta(key, value) VALUES ('workspace_id', ?)", crypto.randomUUID());
    }
  }

  run(sql: string, ...params: SQLInputValue[]) {
    return this.db.prepare(sql).run(...params);
  }

  get<T = Row>(sql: string, ...params: SQLInputValue[]): T | undefined {
    return this.db.prepare(sql).get(...params) as T | undefined;
  }

  all<T = Row>(sql: string, ...params: SQLInputValue[]): T[] {
    return this.db.prepare(sql).all(...params) as T[];
  }

  /** Run `fn` in a transaction (nested calls use savepoints). */
  tx<T>(fn: () => T): T {
    const sp = `sp${this.depth}`;
    this.db.exec(this.depth === 0 ? "BEGIN IMMEDIATE" : `SAVEPOINT ${sp}`);
    this.depth++;
    try {
      const result = fn();
      this.depth--;
      this.db.exec(this.depth === 0 ? "COMMIT" : `RELEASE ${sp}`);
      return result;
    } catch (e) {
      this.depth--;
      this.db.exec(this.depth === 0 ? "ROLLBACK" : `ROLLBACK TO ${sp}; RELEASE ${sp}`);
      throw e;
    }
  }

  meta(key: string): string | undefined {
    return this.get<{ value: string }>("SELECT value FROM meta WHERE key = ?", key)?.value;
  }

  setMeta(key: string, value: string) {
    this.run("INSERT INTO meta(key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value", key, value);
  }

  /** Consistent online backup (SPEC §5.4). */
  backupTo(file: string) {
    this.db.exec(`VACUUM INTO '${file.replace(/'/g, "''")}'`);
  }

  close() {
    if (this.closed) return;
    this.closed = true;
    this.db.close();
  }

  private closed = false;
}

export function json<T>(value: unknown, fallback: T): T {
  if (typeof value !== "string" || value === "") return fallback;
  try {
    return JSON.parse(value) as T;
  } catch {
    return fallback;
  }
}
