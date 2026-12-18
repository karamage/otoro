//! Local SQLite store. One database per workspace; nodes and directed relations
//! live in tables indexed by endpoints, type and contract key. Everything derived from code
//! (symbols, calls, endpoints, guards) can be rebuilt; the ontology and decisions cannot.

use crate::model::SCHEMA_VERSION;
use crate::util::{OtoroError, Result};
use rusqlite::types::{Value as SqlValue, ValueRef};
use rusqlite::{Connection, ToSql};
use serde_json::Value;
use std::cell::Cell;
use indexmap::IndexMap;

const MIGRATION_V1: &str = r#"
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
  "#;

const MIGRATIONS: [&str; 1] = [MIGRATION_V1];

/// One result row, keyed by column name.
#[derive(Debug, Clone, Default)]
pub struct Row(IndexMap<String, SqlValue>);

impl Row {
    /// The row as a JSON object with its columns in select order, like a node:sqlite row.
    pub fn to_value(&self) -> Value {
        let mut m = serde_json::Map::new();
        for (k, v) in self.0.iter() {
            let j = match v {
                SqlValue::Null => Value::Null,
                SqlValue::Integer(i) => Value::from(*i),
                SqlValue::Real(f) => serde_json::Number::from_f64(*f).map(Value::Number).unwrap_or(Value::Null),
                SqlValue::Text(t) => Value::String(t.clone()),
                SqlValue::Blob(b) => Value::String(String::from_utf8_lossy(b).into_owned()),
            };
            m.insert(k.clone(), j);
        }
        Value::Object(m)
    }
    pub fn raw(&self, col: &str) -> Option<&SqlValue> {
        self.0.get(col)
    }
    pub fn is_null(&self, col: &str) -> bool {
        matches!(self.0.get(col), None | Some(SqlValue::Null))
    }
    /// `String(r.col)`
    pub fn s(&self, col: &str) -> String {
        self.opt_s(col).unwrap_or_else(|| "null".to_string())
    }
    /// `r.col === null ? null : String(r.col)`
    pub fn opt_s(&self, col: &str) -> Option<String> {
        match self.0.get(col)? {
            SqlValue::Null => None,
            SqlValue::Text(t) => Some(t.clone()),
            SqlValue::Integer(i) => Some(i.to_string()),
            SqlValue::Real(f) => Some(f.to_string()),
            SqlValue::Blob(b) => Some(String::from_utf8_lossy(b).into_owned()),
        }
    }
    /// Non-empty text, as in `r.col ? String(r.col) : null`.
    pub fn truthy_s(&self, col: &str) -> Option<String> {
        self.opt_s(col).filter(|s| !s.is_empty())
    }
    pub fn i(&self, col: &str) -> i64 {
        match self.0.get(col) {
            Some(SqlValue::Integer(i)) => *i,
            Some(SqlValue::Real(f)) => *f as i64,
            Some(SqlValue::Text(t)) => t.parse().unwrap_or(0),
            _ => 0,
        }
    }
    pub fn b(&self, col: &str) -> bool {
        self.i(col) != 0
    }
    /// Parse a JSON column, falling back when it is empty or invalid.
    pub fn json(&self, col: &str) -> Option<Value> {
        let s = self.opt_s(col)?;
        if s.is_empty() {
            return None;
        }
        serde_json::from_str(&s).ok()
    }
    pub fn json_or<T: serde::de::DeserializeOwned>(&self, col: &str, fallback: T) -> T {
        self.opt_s(col)
            .filter(|s| !s.is_empty())
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or(fallback)
    }
}

pub struct Store {
    pub conn: Connection,
    pub path: String,
    depth: Cell<usize>,
}

/// Parameter list helper: `params![a, b]` → `&[&dyn ToSql]`.
pub type Params<'a> = &'a [&'a dyn ToSql];

impl Store {
    pub fn open(path: &str) -> Result<Store> {
        let conn = Connection::open(path)?;
        conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON; PRAGMA busy_timeout = 5000; PRAGMA synchronous = NORMAL;")?;
        let store = Store { conn, path: path.to_string(), depth: Cell::new(0) };
        store.migrate()?;
        Ok(store)
    }

    fn migrate(&self) -> Result<()> {
        self.conn.execute_batch("CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL)")?;
        let current: i64 = self.meta("schema_version")?.and_then(|v| v.parse().ok()).unwrap_or(0);
        if current > SCHEMA_VERSION {
            return Err(OtoroError::new(
                "schema-too-new",
                format!("This workspace uses schema v{current}; this Otoro supports up to v{SCHEMA_VERSION}. Please upgrade Otoro."),
            ));
        }
        for v in current as usize..MIGRATIONS.len() {
            self.tx(|| {
                let sql = if v == 0 {
                    MIGRATIONS[0].replace("CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);", "")
                } else {
                    MIGRATIONS[v].to_string()
                };
                self.conn.execute_batch(&sql)?;
                self.run(
                    "INSERT INTO meta(key, value) VALUES ('schema_version', ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                    &[&(v + 1).to_string()],
                )?;
                Ok(())
            })?;
        }
        if self.meta("workspace_id")?.is_none() {
            self.run("INSERT INTO meta(key, value) VALUES ('workspace_id', ?)", &[&crate::util::uuid()])?;
        }
        Ok(())
    }

    pub fn run(&self, sql: &str, params: Params) -> Result<usize> {
        let mut st = self.conn.prepare_cached(sql)?;
        Ok(st.execute(params)?)
    }

    pub fn get(&self, sql: &str, params: Params) -> Result<Option<Row>> {
        Ok(self.all(sql, params)?.into_iter().next())
    }

    pub fn all(&self, sql: &str, params: Params) -> Result<Vec<Row>> {
        let mut st = self.conn.prepare_cached(sql)?;
        let names: Vec<String> = st.column_names().iter().map(|s| s.to_string()).collect();
        let mut rows = st.query(params)?;
        let mut out = Vec::new();
        while let Some(r) = rows.next()? {
            let mut m = IndexMap::with_capacity(names.len());
            for (i, n) in names.iter().enumerate() {
                let v = match r.get_ref(i)? {
                    ValueRef::Null => SqlValue::Null,
                    ValueRef::Integer(x) => SqlValue::Integer(x),
                    ValueRef::Real(x) => SqlValue::Real(x),
                    ValueRef::Text(t) => SqlValue::Text(String::from_utf8_lossy(t).into_owned()),
                    ValueRef::Blob(b) => SqlValue::Blob(b.to_vec()),
                };
                m.insert(n.clone(), v);
            }
            out.push(Row(m));
        }
        Ok(out)
    }

    /// `SELECT COUNT(*) AS n ...` style scalar.
    pub fn count(&self, sql: &str, params: Params) -> Result<i64> {
        Ok(self.get(sql, params)?.map(|r| r.i("n")).unwrap_or(0))
    }

    /// Run `f` in a transaction (nested calls use savepoints).
    pub fn tx<T>(&self, f: impl FnOnce() -> Result<T>) -> Result<T> {
        let depth = self.depth.get();
        let sp = format!("sp{depth}");
        self.conn.execute_batch(if depth == 0 { "BEGIN IMMEDIATE".to_string() } else { format!("SAVEPOINT {sp}") }.as_str())?;
        self.depth.set(depth + 1);
        let result = f();
        self.depth.set(depth);
        match result {
            Ok(v) => {
                self.conn.execute_batch(if depth == 0 { "COMMIT".to_string() } else { format!("RELEASE {sp}") }.as_str())?;
                Ok(v)
            }
            Err(e) => {
                let _ = self.conn.execute_batch(if depth == 0 { "ROLLBACK".to_string() } else { format!("ROLLBACK TO {sp}; RELEASE {sp}") }.as_str());
                Err(e)
            }
        }
    }

    pub fn meta(&self, key: &str) -> Result<Option<String>> {
        Ok(self.get("SELECT value FROM meta WHERE key = ?", &[&key])?.and_then(|r| r.opt_s("value")))
    }

    pub fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        self.run("INSERT INTO meta(key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value", &[&key, &value])?;
        Ok(())
    }

    /// Consistent online backup.
    pub fn backup_to(&self, file: &str) -> Result<()> {
        self.conn.execute_batch(&format!("VACUUM INTO '{}'", file.replace('\'', "''")))?;
        Ok(())
    }
}

/// Serialize a value to a JSON string for a `*_json` column.
pub fn to_json<T: serde::Serialize + ?Sized>(v: &T) -> String {
    serde_json::to_string(v).unwrap_or_else(|_| "null".into())
}
