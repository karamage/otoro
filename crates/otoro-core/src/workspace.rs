//! Workspace: the public API of Otoro's core. The CLI, the HTTP server and the MCP server
//! are thin layers over this type.
//!
//! A `Workspace` owns one SQLite connection. `Workspace::connect_again` opens a second
//! connection to the same workspace that shares events, the data version and analysis
//! state, so an analysis can run on its own thread while other requests keep being served.

use crate::analyzer::extract::{extract_file, FileFacts, EXTRACTOR_VERSION};
use crate::analyzer::link::{link, LinkInput, LinkedRepo, LinkedSymbol, UnresolvedRef, LINKER_VERSION};
use crate::db::{to_json, Store};
use crate::filter::select_files;
use crate::git::{has_commit, list_tree, probe_repository, read_blobs, read_file_at, remote_url, resolve_commit};
use crate::hash;
use crate::matcher::{config_fingerprint, match_contracts, MATCH_RULES_VERSION};
use crate::model::*;
use crate::proposals::{generate_proposals, FactSet, Locale};
use crate::reconcile::{delete_concept, recompute_freshness, reconcile, ReconcileStats};
use crate::records::*;
use crate::util::{js_trim, nfkc_lower, now_iso, stable_json, uuid, OtoroError, Result};
use regex::Regex;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Instant;

pub fn analyzer_version() -> String {
    format!("{EXTRACTOR_VERSION}+{LINKER_VERSION}+{MATCH_RULES_VERSION}")
}

pub const DB_FILE: &str = "otoro.db";

static SHA40: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^[0-9a-f]{40}$").unwrap());

/// Reports (phase, done, total, current file) while one repository is analyzed.
type PhaseProgress<'a> = dyn FnMut(&str, i64, i64, Option<String>) + 'a;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AnalysisProgress {
    pub repo_id: String,
    pub repo_name: String,
    /// "resolve" | "list" | "extract" | "link" | "commit" | "done" | "failed" | "cancelled"
    pub phase: String,
    pub done: i64,
    pub total: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AnalysisStats {
    pub files: i64,
    pub added: i64,
    pub changed: i64,
    pub deleted: i64,
    pub reused: i64,
    pub excluded: i64,
    pub symbols: i64,
    pub endpoints: i64,
    pub guards: i64,
    pub unresolved: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AnalysisError {
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub column: Option<i64>,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AnalysisResult {
    pub repo_id: String,
    pub repo_name: String,
    pub ok: bool,
    /// "success" | "failed" | "cancelled" | "unchanged"
    pub status: String,
    pub commit: Option<String>,
    pub snapshot_id: Option<String>,
    pub stats: Option<AnalysisStats>,
    pub reconcile: Option<ReconcileStats>,
    pub errors: Vec<AnalysisError>,
    pub duration_ms: i64,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct AddRepoOptions {
    pub path: String,
    pub name: Option<String>,
    #[serde(rename = "ref")]
    pub ref_: Option<String>,
    pub include: Option<Vec<String>>,
    pub exclude: Option<Vec<String>>,
    pub hosts: Option<Vec<String>>,
    pub bus: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AddRepoResult {
    pub repo: Repo,
    pub existing: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reconnect_candidate: Option<Repo>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RepoPatch {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(rename = "ref", skip_serializing_if = "Option::is_none")]
    pub ref_: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub include: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exclude: Option<Vec<String>>,
}

/// Distinguishes an absent field (`None`) from an explicit `null` (`Some(None)`).
pub fn double_option<'de, D, T>(d: D) -> std::result::Result<Option<Option<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(d).map(Some)
}

fn is_none_outer<T>(v: &Option<Option<T>>) -> bool {
    v.is_none()
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceInput {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub root_dir: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hosts: Option<Vec<String>>,
    #[serde(default, deserialize_with = "double_option", skip_serializing_if = "is_none_outer")]
    pub bus: Option<Option<String>>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServicePatch {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub root_dir: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hosts: Option<Vec<String>>,
    #[serde(default, deserialize_with = "double_option", skip_serializing_if = "is_none_outer")]
    pub bus: Option<Option<String>>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConceptInput {
    pub kind: String,
    pub name: String,
    pub definition: Option<String>,
    pub aliases: Option<Vec<String>>,
    pub context_id: Option<String>,
    pub status: Option<String>,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConceptPatch {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub definition: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub aliases: Option<Vec<String>>,
    #[serde(default, deserialize_with = "double_option", skip_serializing_if = "is_none_outer")]
    pub context_id: Option<Option<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelationInput {
    pub from_id: String,
    #[serde(rename = "type")]
    pub type_: String,
    pub to_id: String,
    pub reason: Option<String>,
    pub status: Option<String>,
    #[serde(default)]
    pub accept_endpoints: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EvidenceInput {
    pub repo_id: String,
    pub commit: String,
    pub path: String,
    pub start_line: i64,
    pub end_line: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ConceptWithWarnings {
    #[serde(flatten)]
    pub concept: Concept,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceInfo {
    pub dir: String,
    pub id: Option<String>,
    pub name: String,
    pub schema_version: i64,
    pub analyzer_version: String,
    pub locale: String,
    pub data_version: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum WorkspaceEvent {
    Changed { what: String, version: i64 },
    Progress { progress: AnalysisProgress },
}

pub type Listener = Box<dyn Fn(&WorkspaceEvent) + Send>;

/// State shared by every connection to one workspace.
#[derive(Default)]
pub struct Shared {
    listeners: Mutex<Vec<(usize, Listener)>>,
    next_listener: AtomicUsize,
    version: AtomicI64,
    cancel: AtomicBool,
    analyzing: AtomicUsize,
    analysis_lock: Mutex<()>,
}

pub struct Workspace {
    pub dir: String,
    pub store: Store,
    shared: Arc<Shared>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(untagged)]
pub enum SourceResult {
    Ok { ok: bool, content: String },
    Err { ok: bool, reason: String },
}

fn abs_path(p: &str) -> PathBuf {
    let path = Path::new(p);
    let joined = if path.is_absolute() { path.to_path_buf() } else { std::env::current_dir().unwrap_or_default().join(path) };
    // Lexically normalize like path.resolve (no symlink resolution).
    let mut out = PathBuf::new();
    for c in joined.components() {
        match c {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

fn basename(p: &str) -> String {
    Path::new(p).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

fn ext_of(p: &str) -> String {
    let base = basename(p);
    match base.rfind('.') {
        Some(i) if i > 0 => base[i..].to_string(),
        _ => ".ts".to_string(),
    }
}

fn dedupe(items: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for a in items {
        let t = js_trim(a).to_string();
        if !t.is_empty() && !out.contains(&t) {
            out.push(t);
        }
    }
    out
}

fn sha_kind(r: &str) -> &'static str {
    if SHA40.is_match(r) {
        "commit"
    } else {
        "branch"
    }
}

impl Workspace {
    pub fn open(dir: &str, create: bool) -> Result<Workspace> {
        let abs = abs_path(dir);
        let file = abs.join(DB_FILE);
        if !file.exists() {
            if !create {
                return Err(OtoroError::new("workspace-not-found", format!("No Otoro workspace at {}. Run \"otoro init\" first.", abs.display())));
            }
            std::fs::create_dir_all(&abs)?;
        }
        let store = Store::open(&file.to_string_lossy())?;
        let shared = Arc::new(Shared::default());
        shared.version.store(store.meta("data_version")?.and_then(|v| v.parse().ok()).unwrap_or(0), Ordering::SeqCst);
        let ws = Workspace { dir: abs.to_string_lossy().into_owned(), store, shared };
        // An analysis interrupted by a crash leaves "analyzing": the published result is intact.
        ws.store.run("UPDATE repos SET status = CASE WHEN published_snapshot_id IS NULL THEN 'unanalyzed' ELSE 'ready' END WHERE status = 'analyzing'", &[])?;
        Ok(ws)
    }

    /// A second connection to the same workspace, sharing events and analysis state.
    pub fn connect_again(&self) -> Result<Workspace> {
        let store = Store::open(&Path::new(&self.dir).join(DB_FILE).to_string_lossy())?;
        Ok(Workspace { dir: self.dir.clone(), store, shared: self.shared.clone() })
    }

    // ─── Events ──────────────────────────────────────────────────────────────

    /// Subscribe to workspace events; returns an id for `unsubscribe`.
    pub fn subscribe(&self, listener: Listener) -> usize {
        let id = self.shared.next_listener.fetch_add(1, Ordering::SeqCst);
        self.shared.listeners.lock().unwrap().push((id, listener));
        id
    }

    pub fn unsubscribe(&self, id: usize) {
        self.shared.listeners.lock().unwrap().retain(|(i, _)| *i != id);
    }

    fn emit(&self, e: &WorkspaceEvent) {
        if let Ok(ls) = self.shared.listeners.lock() {
            for (_, l) in ls.iter() {
                l(e);
            }
        }
    }

    fn changed(&self, what: &str) -> Result<()> {
        let v = self.shared.version.fetch_add(1, Ordering::SeqCst) + 1;
        self.store.set_meta("data_version", &v.to_string())?;
        self.emit(&WorkspaceEvent::Changed { what: what.into(), version: v });
        Ok(())
    }

    pub fn data_version(&self) -> i64 {
        self.shared.version.load(Ordering::SeqCst)
    }

    pub fn locale(&self) -> Locale {
        if let Ok(Some(v)) = self.store.meta("locale") {
            if let Some(l) = Locale::parse(&v) {
                return l;
            }
        }
        if std::env::var("LANG").unwrap_or_default().starts_with("ja") {
            Locale::Ja
        } else {
            Locale::En
        }
    }

    pub fn set_locale(&self, locale: Locale) -> Result<()> {
        self.store.set_meta("locale", locale.as_str())
    }

    pub fn info(&self) -> Result<WorkspaceInfo> {
        let name = match self.store.meta("name")? {
            Some(n) => n,
            None => {
                let cwd_otoro = abs_path(".otoro");
                if Path::new(&self.dir) == cwd_otoro {
                    basename(&std::env::current_dir().unwrap_or_default().to_string_lossy())
                } else {
                    basename(self.dir.strip_suffix("/.otoro").unwrap_or(&self.dir))
                }
            }
        };
        Ok(WorkspaceInfo {
            dir: self.dir.clone(),
            id: self.store.meta("workspace_id")?,
            name,
            schema_version: self.store.meta("schema_version")?.and_then(|v| v.parse().ok()).unwrap_or(0),
            analyzer_version: analyzer_version(),
            locale: self.locale().as_str().into(),
            data_version: self.data_version(),
        })
    }

    pub fn set_name(&self, name: &str) -> Result<()> {
        self.store.set_meta("name", name)?;
        self.changed("workspace")
    }

    // ─── Repositories ───────────────────────────────────────────

    pub fn list_repos(&self) -> Result<Vec<Repo>> {
        self.list_repos_with(false)
    }

    pub fn list_repos_with(&self, include_removed: bool) -> Result<Vec<Repo>> {
        let sql = format!("{REPO_SELECT} {} ORDER BY r.name, r.id", if include_removed { "" } else { "WHERE r.removed_at IS NULL" });
        Ok(self.store.all(&sql, &[])?.iter().map(row_to_repo).collect())
    }

    pub fn get_repo(&self, id: &str) -> Result<Repo> {
        self.store
            .get(&format!("{REPO_SELECT} WHERE r.id = ?"), &[&id])?
            .map(|r| row_to_repo(&r))
            .ok_or_else(|| OtoroError::new("repo-not-found", format!("Unknown repository: {id}")))
    }

    pub fn find_repo(&self, id_or_name: &str) -> Result<Repo> {
        let like = format!("{id_or_name}%");
        let row = match self.store.get(&format!("{REPO_SELECT} WHERE r.id = ? AND r.removed_at IS NULL"), &[&id_or_name])? {
            Some(r) => Some(r),
            None => match self.store.get(&format!("{REPO_SELECT} WHERE r.name = ? AND r.removed_at IS NULL"), &[&id_or_name])? {
                Some(r) => Some(r),
                None => self.store.get(&format!("{REPO_SELECT} WHERE r.id LIKE ? AND r.removed_at IS NULL"), &[&like])?,
            },
        };
        row.map(|r| row_to_repo(&r)).ok_or_else(|| OtoroError::new("repo-not-found", format!("Unknown repository: {id_or_name}")))
    }

    pub fn add_repo(&self, opts: &AddRepoOptions) -> Result<AddRepoResult> {
        let probe = probe_repository(&abs_path(&opts.path).to_string_lossy())?;
        if let Some(dup) = self.store.get(&format!("{REPO_SELECT} WHERE r.real_path = ? AND r.removed_at IS NULL"), &[&probe.real_root])? {
            return Ok(AddRepoResult { repo: row_to_repo(&dup), existing: true, reconnect_candidate: None });
        }
        let (r#ref, ref_kind) = match opts.ref_.clone().or_else(|| probe.branch.clone()).filter(|r| !r.is_empty()) {
            None => match &probe.head {
                None => return Err(OtoroError::new("no-commits", "The repository has no commits yet.")),
                Some(h) => (h.clone(), "commit"),
            },
            Some(r) if SHA40.is_match(&r) => (r, "commit"),
            Some(r) => {
                resolve_commit(&probe.root, &r)?;
                (r, "branch")
            }
        };
        let base_name = opts.name.clone().unwrap_or_else(|| basename(&probe.root));
        let id = uuid();
        let now = now_iso();
        // A registered repository whose path vanished may simply have moved: offer to reconnect.
        let mut reconnect_candidate = None;
        for r in self.list_repos()? {
            let Some(pc) = &r.published_commit else { continue };
            if Path::new(&r.path).exists() {
                continue;
            }
            if has_commit(&probe.root, pc) {
                reconnect_candidate = Some(r);
                break;
            }
        }
        self.store.tx(|| {
            self.store.run(
                "INSERT INTO repos(id, name, path, real_path, ref, ref_kind, include_json, exclude_json, status, remote_url, created_at) VALUES (?,?,?,?,?,?,?,?, 'unanalyzed', ?, ?)",
                &[&id, &base_name, &probe.root, &probe.real_root, &r#ref, &ref_kind, &to_json(&opts.include.clone().unwrap_or_default()), &to_json(&opts.exclude.clone().unwrap_or_default()), &None::<String>, &now],
            )?;
            self.store.run(
                "INSERT INTO services(id, repo_id, name, root_dir, hosts_json, bus, is_default) VALUES (?,?,?,?,?,?,1)",
                &[&uuid(), &id, &base_name, &"", &to_json(&opts.hosts.clone().unwrap_or_default()), &opts.bus],
            )?;
            record_revision(&self.store, Rev { target_type: "repo", target_id: &id, op: "register", after: Some(json!({ "name": base_name, "ref": r#ref, "refKind": ref_kind })), ..Default::default() })
        })?;
        if let Some(remote) = remote_url(&probe.root) {
            self.store.run("UPDATE repos SET remote_url = ? WHERE id = ?", &[&remote, &id])?;
        }
        self.changed("repos")?;
        Ok(AddRepoResult { repo: self.get_repo(&id)?, existing: false, reconnect_candidate })
    }

    pub fn update_repo(&self, id: &str, patch: &RepoPatch) -> Result<Repo> {
        let before = self.get_repo(id)?;
        self.store.tx(|| {
            if let Some(n) = &patch.name {
                self.store.run("UPDATE repos SET name = ? WHERE id = ?", &[n, &id])?;
            }
            if let Some(r) = &patch.ref_ {
                self.store.run("UPDATE repos SET ref = ?, ref_kind = ? WHERE id = ?", &[r, &sha_kind(r), &id])?;
            }
            if let Some(i) = &patch.include {
                self.store.run("UPDATE repos SET include_json = ? WHERE id = ?", &[&to_json(i), &id])?;
            }
            if let Some(e) = &patch.exclude {
                self.store.run("UPDATE repos SET exclude_json = ? WHERE id = ?", &[&to_json(e), &id])?;
            }
            record_revision(
                &self.store,
                Rev { target_type: "repo", target_id: id, op: "update", before: Some(val(&before)), after: Some(val(patch)), ..Default::default() },
            )?;
            if patch.ref_.is_some() || patch.include.is_some() || patch.exclude.is_some() {
                self.store.run("UPDATE repos SET status = 'outdated' WHERE id = ? AND status = 'ready'", &[&id])?;
            }
            Ok(())
        })?;
        self.changed("repos")?;
        self.get_repo(id)
    }

    /// Reconnect a moved repository: the ID stays, the new path must contain the last analyzed commit.
    pub fn relocate_repo(&self, id: &str, new_path: &str) -> Result<Repo> {
        let repo = self.get_repo(id)?;
        let probe = probe_repository(&abs_path(new_path).to_string_lossy())?;
        if let Some(pc) = &repo.published_commit {
            if !has_commit(&probe.root, pc) {
                return Err(OtoroError::new(
                    "relocate-mismatch",
                    format!("The repository at {} does not contain commit {}.", probe.root, &pc[..pc.len().min(12)]),
                ));
            }
        }
        if self.store.get("SELECT id FROM repos WHERE real_path = ? AND removed_at IS NULL AND id <> ?", &[&probe.real_root, &id])?.is_some() {
            return Err(OtoroError::new("duplicate-repo", "Another registered repository already uses that path."));
        }
        self.store.tx(|| {
            self.store.run(
                "UPDATE repos SET path = ?, real_path = ?, status = CASE WHEN status = 'unreachable' THEN 'ready' ELSE status END WHERE id = ?",
                &[&probe.root, &probe.real_root, &id],
            )?;
            record_revision(
                &self.store,
                Rev {
                    target_type: "repo",
                    target_id: id,
                    op: "relocate",
                    before: Some(json!({ "path": repo.path })),
                    after: Some(json!({ "path": probe.root })),
                    ..Default::default()
                },
            )
        })?;
        self.changed("repos")?;
        self.get_repo(id)
    }

    pub fn removal_impact(&self, id: &str) -> Result<Value> {
        let repo = self.get_repo(id)?;
        let connections = self.store.count("SELECT COUNT(*) AS n FROM connections WHERE (from_repo = ? OR to_repo = ?) AND detached = 0", &[&id, &id])?;
        let evidence = self.store.count("SELECT COUNT(*) AS n FROM evidence WHERE repo_id = ?", &[&id])?;
        let accepted = self
            .store
            .count("SELECT COUNT(*) AS n FROM connections WHERE (from_repo = ? OR to_repo = ?) AND status = 'accepted' AND detached = 0", &[&id, &id])?;
        let realizations = self.store.count(
            "SELECT COUNT(*) AS n FROM relations r JOIN symbols s ON s.id = r.from_id WHERE r.type = 'realizes' AND s.repo_id = ? AND r.status = 'accepted'",
            &[&id],
        )?;
        Ok(json!({ "repo": repo, "connections": connections, "acceptedConnections": accepted, "evidence": evidence, "acceptedRealizations": realizations }))
    }

    /// Unregister: facts leave current search and matching; decisions and evidence stay as history.
    pub fn remove_repo(&self, id: &str) -> Result<()> {
        let repo = self.get_repo(id)?;
        self.store.tx(|| {
            self.store.run("UPDATE repos SET removed_at = ?, status = 'removed' WHERE id = ?", &[&now_iso(), &id])?;
            for t in ["symbols", "calls", "endpoints", "guards", "unresolved"] {
                self.store.run(&format!("DELETE FROM {t} WHERE repo_id = ?"), &[&id])?;
            }
            record_revision(
                &self.store,
                Rev {
                    target_type: "repo",
                    target_id: id,
                    op: "unregister",
                    before: Some(json!({ "name": repo.name, "path": repo.path })),
                    ..Default::default()
                },
            )?;
            self.reconcile_all()?;
            Ok(())
        })?;
        self.changed("repos")
    }

    /// Detect repositories whose target ref moved ("更新あり") or whose path is gone ("接続不可").
    pub fn check_updates(&self) -> Result<Vec<Repo>> {
        for r in self.list_repos()? {
            if r.status == "analyzing" {
                continue;
            }
            if !Path::new(&r.path).exists() {
                self.store.run("UPDATE repos SET status = 'unreachable' WHERE id = ?", &[&r.id])?;
                continue;
            }
            match resolve_commit(&r.path, r.ref_.as_deref().unwrap_or("HEAD")) {
                Ok(sha) => {
                    let next = match &r.published_commit {
                        None => {
                            if r.status == "failed" {
                                "failed"
                            } else {
                                "unanalyzed"
                            }
                        }
                        Some(pc) if &sha != pc => "outdated",
                        Some(_) => {
                            if r.status == "failed" {
                                "failed"
                            } else {
                                "ready"
                            }
                        }
                    };
                    self.store.run("UPDATE repos SET status = ?, target_sha = ? WHERE id = ?", &[&next, &sha, &r.id])?;
                }
                Err(_) => {
                    self.store.run("UPDATE repos SET status = 'unreachable' WHERE id = ?", &[&r.id])?;
                }
            }
        }
        self.changed("repos")?;
        self.list_repos()
    }

    // ─── Services ───────────────────────────────────────────────────────────

    pub fn list_services(&self, repo_id: Option<&str>) -> Result<Vec<Service>> {
        let rows = match repo_id {
            Some(r) => self.store.all("SELECT * FROM services WHERE repo_id = ? ORDER BY is_default DESC, name", &[&r])?,
            None => self.store.all(
                "SELECT s.* FROM services s JOIN repos r ON r.id = s.repo_id WHERE r.removed_at IS NULL ORDER BY r.name, s.is_default DESC, s.name",
                &[],
            )?,
        };
        Ok(rows.iter().map(row_to_service).collect())
    }

    pub fn get_service(&self, id: &str) -> Result<Service> {
        self.store
            .get("SELECT * FROM services WHERE id = ?", &[&id])?
            .map(|r| row_to_service(&r))
            .ok_or_else(|| OtoroError::new("service-not-found", format!("Unknown service: {id}")))
    }

    pub fn add_service(&self, repo_id: &str, s: &ServiceInput) -> Result<Service> {
        self.get_repo(repo_id)?;
        let id = uuid();
        let bus = s.bus.clone().flatten();
        self.store.tx(|| {
            self.store.run(
                "INSERT INTO services(id, repo_id, name, root_dir, hosts_json, bus, is_default) VALUES (?,?,?,?,?,?,0)",
                &[&id, &repo_id, &s.name, &s.root_dir.clone().unwrap_or_default(), &to_json(&s.hosts.clone().unwrap_or_default()), &bus],
            )?;
            record_revision(&self.store, Rev { target_type: "service", target_id: &id, op: "create", after: Some(val(s)), ..Default::default() })
        })?;
        self.mark_config_changed(repo_id)?;
        self.get_service(&id)
    }

    /// Changing hosts or bus re-runs matching immediately; root changes need a re-analysis.
    pub fn update_service(&self, id: &str, patch: &ServicePatch) -> Result<Service> {
        let before = self.get_service(id)?;
        self.store.tx(|| {
            if let Some(n) = &patch.name {
                self.store.run("UPDATE services SET name = ? WHERE id = ?", &[n, &id])?;
            }
            if let Some(r) = &patch.root_dir {
                self.store.run("UPDATE services SET root_dir = ? WHERE id = ?", &[r, &id])?;
            }
            if let Some(h) = &patch.hosts {
                self.store.run("UPDATE services SET hosts_json = ? WHERE id = ?", &[&to_json(h), &id])?;
            }
            if let Some(b) = &patch.bus {
                let bus = b.clone().filter(|b| !b.is_empty());
                self.store.run("UPDATE services SET bus = ? WHERE id = ?", &[&bus, &id])?;
                self.store.run("UPDATE endpoints SET bus = ? WHERE service_id = ? AND kind IN ('event-publish','event-subscribe')", &[&bus, &id])?;
            }
            record_revision(
                &self.store,
                Rev { target_type: "service", target_id: id, op: "update", before: Some(val(&before)), after: Some(val(patch)), ..Default::default() },
            )?;
            self.reconcile_all()?;
            Ok(())
        })?;
        if patch.root_dir.is_some() {
            self.mark_config_changed(&before.repo_id)?;
        }
        self.changed("services")?;
        self.get_service(id)
    }

    pub fn remove_service(&self, id: &str) -> Result<()> {
        let svc = self.get_service(id)?;
        if svc.is_default {
            return Err(OtoroError::new("default-service", "The default service of a repository cannot be removed."));
        }
        self.store.tx(|| {
            self.store.run("DELETE FROM services WHERE id = ?", &[&id])?;
            record_revision(&self.store, Rev { target_type: "service", target_id: id, op: "delete", before: Some(val(&svc)), ..Default::default() })
        })?;
        self.mark_config_changed(&svc.repo_id)
    }

    fn mark_config_changed(&self, repo_id: &str) -> Result<()> {
        self.store.run("UPDATE repos SET status = 'outdated' WHERE id = ? AND status = 'ready'", &[&repo_id])?;
        self.changed("services")
    }

    // ─── Analysis ───────────────────────────────────────────

    /// Analyze the given repositories (all when empty), one after another.
    pub fn analyze(&self, repo_ids: &[String], full: bool, on_progress: &mut dyn FnMut(&AnalysisProgress)) -> Result<Vec<AnalysisResult>> {
        let _guard = self.shared.analysis_lock.lock().unwrap_or_else(|e| e.into_inner());
        self.shared.cancel.store(false, Ordering::SeqCst);
        let ids: Vec<String> = if repo_ids.is_empty() {
            self.list_repos()?.into_iter().map(|r| r.id).collect()
        } else {
            repo_ids.iter().map(|r| self.find_repo(r).map(|x| x.id)).collect::<Result<_>>()?
        };
        let mut results = Vec::new();
        for id in ids {
            if self.shared.cancel.load(Ordering::SeqCst) {
                break;
            }
            results.push(self.analyze_one(&id, full, on_progress)?);
        }
        Ok(results)
    }

    pub fn cancel_analysis(&self) {
        self.shared.cancel.store(true, Ordering::SeqCst);
    }

    pub fn analyzing(&self) -> bool {
        self.shared.analyzing.load(Ordering::SeqCst) > 0
    }

    fn analyze_one(&self, repo_id: &str, full: bool, on_progress: &mut dyn FnMut(&AnalysisProgress)) -> Result<AnalysisResult> {
        let started = Instant::now();
        let started_at = now_iso();
        let repo = self.get_repo(repo_id)?;
        struct Busy<'a>(&'a AtomicUsize);
        impl Drop for Busy<'_> {
            fn drop(&mut self) {
                self.0.fetch_sub(1, Ordering::SeqCst);
            }
        }
        self.shared.analyzing.fetch_add(1, Ordering::SeqCst);
        let _busy = Busy(&self.shared.analyzing);
        let mut progress = |phase: &str, done: i64, total: i64, message: Option<String>| {
            let p = AnalysisProgress { repo_id: repo_id.into(), repo_name: repo.name.clone(), phase: phase.into(), done, total, message };
            on_progress(&p);
            self.emit(&WorkspaceEvent::Progress { progress: p });
        };
        let snapshot_id = uuid();
        let prev_status = repo.status.clone();
        self.store.run("UPDATE repos SET status = 'analyzing' WHERE id = ?", &[&repo_id])?;
        self.changed("repos")?;

        let mut result = AnalysisResult {
            repo_id: repo_id.into(),
            repo_name: repo.name.clone(),
            ok: false,
            status: "failed".into(),
            commit: None,
            snapshot_id: None,
            stats: None,
            reconcile: None,
            errors: vec![],
            duration_ms: 0,
        };
        let mode = if full { "full" } else { "incremental" };
        let outcome = self.run_analysis(&repo, full, &snapshot_id, &started_at, mode, &mut result, &mut progress);
        match outcome {
            Ok((stats, rec, files)) => {
                result.ok = true;
                result.status = "success".into();
                result.snapshot_id = Some(snapshot_id.clone());
                result.stats = Some(stats);
                result.reconcile = Some(rec);
                progress("done", files, files, None);
            }
            Err(err) => {
                let cancelled = err.code == "aborted" || self.shared.cancel.load(Ordering::SeqCst);
                result.status = if cancelled { "cancelled".into() } else { "failed".into() };
                result.errors = match &err.details {
                    Some(Value::Array(_)) => serde_json::from_value(err.details.clone().unwrap()).unwrap_or_default(),
                    _ => vec![AnalysisError { path: String::new(), line: None, column: None, message: err.message.clone() }],
                };
                let next_status = if err.code == "unreachable" {
                    "unreachable".to_string()
                } else if cancelled {
                    if prev_status == "analyzing" {
                        "unanalyzed".into()
                    } else {
                        prev_status.clone()
                    }
                } else {
                    "failed".into()
                };
                let errors_json = to_json(&result.errors.iter().take(500).collect::<Vec<_>>());
                let commit = result.commit.clone().unwrap_or_default();
                let status = result.status.clone();
                let last_error = if cancelled { None } else { Some(err.message.clone()) };
                self.store.tx(|| {
                    self.store.run(
                        "INSERT INTO snapshots(id, repo_id, commit_sha, analyzer_version, config_hash, status, mode, started_at, finished_at, stats_json, errors_json) VALUES (?,?,?,?,?,?,?,?,?, '{}', ?)",
                        &[&snapshot_id, &repo_id, &commit, &analyzer_version(), &"", &status, &mode, &started_at, &now_iso(), &errors_json],
                    )?;
                    self.store.run("UPDATE repos SET status = ?, last_error = ? WHERE id = ?", &[&next_status, &last_error, &repo_id])?;
                    Ok(())
                })?;
                progress(if cancelled { "cancelled" } else { "failed" }, 0, 0, Some(err.message.clone()));
            }
        }
        result.duration_ms = started.elapsed().as_millis() as i64;
        self.changed("analysis")?;
        Ok(result)
    }

    #[allow(clippy::too_many_arguments)]
    fn run_analysis(
        &self,
        repo: &Repo,
        full: bool,
        snapshot_id: &str,
        started_at: &str,
        mode: &str,
        result: &mut AnalysisResult,
        progress: &mut PhaseProgress,
    ) -> Result<(AnalysisStats, ReconcileStats, i64)> {
        let cancel = &self.shared.cancel;
        let aborted = || OtoroError::new("aborted", "Analysis was cancelled");
        let repo_id = repo.id.as_str();
        progress("resolve", 0, 0, None);
        if !Path::new(&repo.path).exists() {
            return Err(OtoroError::new("unreachable", format!("Repository path not found: {}", repo.path)));
        }
        let commit = resolve_commit(&repo.path, repo.ref_.as_deref().unwrap_or("HEAD"))?;
        result.commit = Some(commit.clone());
        let services = self.list_services(Some(repo_id))?;
        let config_hash =
            hash!(stable_json(&json!({ "include": repo.include, "exclude": repo.exclude, "services": config_fingerprint(&services) })), analyzer_version());
        self.store.run("UPDATE repos SET target_sha = ? WHERE id = ?", &[&commit, &repo_id])?;

        progress("list", 0, 0, None);
        let tree = list_tree(&repo.path, &commit)?;
        let sel = select_files(&tree, &repo.include, &repo.exclude);
        let prev_files: HashMap<String, String> = match &repo.published_snapshot_id {
            Some(sid) => self
                .store
                .all("SELECT path, blob_sha FROM snapshot_files WHERE snapshot_id = ? AND status = 'analyzed'", &[sid])?
                .iter()
                .map(|r| (r.s("path"), r.s("blob_sha")))
                .collect(),
            None => HashMap::new(),
        };

        let mut facts: HashMap<String, FileFacts> = HashMap::new();
        let mut fresh: Vec<(String, String, String)> = Vec::new(); // (sha, ext, facts json)
        let mut to_read: Vec<String> = Vec::new();
        for f in sel.files.iter() {
            let cached = if full {
                None
            } else {
                self.store
                    .get("SELECT facts_json FROM fact_cache WHERE blob_sha = ? AND ext = ? AND version = ?", &[&f.sha, &ext_of(&f.path), &EXTRACTOR_VERSION])?
            };
            match cached.and_then(|c| serde_json::from_str::<FileFacts>(&c.s("facts_json")).ok()) {
                Some(ff) => {
                    facts.insert(f.path.clone(), ff);
                }
                None => to_read.push(f.sha.clone()),
            }
        }
        let mut paths_by_sha: HashMap<String, Vec<String>> = HashMap::new();
        for f in sel.files.iter() {
            paths_by_sha.entry(f.sha.clone()).or_default().push(f.path.clone());
        }

        let total = sel.files.len() as i64;
        let mut done = total - to_read.len() as i64;
        progress("extract", done, total, None);
        let mut unique: Vec<String> = Vec::new();
        let mut seen = HashSet::new();
        for s in to_read.iter() {
            if seen.insert(s.clone()) {
                unique.push(s.clone());
            }
        }
        let mut pending: Vec<(String, Vec<u8>)> = Vec::new();
        read_blobs(&repo.path, &unique, |sha, content| pending.push((sha.to_string(), content)), cancel)?;

        // Work items: one per (blob, path). Extraction runs on all cores.
        let mut errors: Vec<AnalysisError> = Vec::new();
        let mut items: Vec<(String, String, String)> = Vec::new(); // (sha, path, text)
        for (sha, content) in pending.into_iter() {
            for path in paths_by_sha.get(&sha).cloned().unwrap_or_default() {
                match String::from_utf8(content.clone()) {
                    Ok(mut text) => {
                        if text.starts_with('\u{feff}') {
                            text.remove(0);
                        }
                        items.push((sha.clone(), path, text));
                    }
                    Err(_) => {
                        errors.push(AnalysisError { path, line: None, column: None, message: "UTF-8 として読み取れません / not valid UTF-8".into() })
                    }
                }
            }
        }
        let extracted = extract_parallel(&items, cancel);
        if cancel.load(Ordering::SeqCst) {
            return Err(aborted());
        }
        for ((sha, path, _), f) in items.iter().zip(extracted) {
            for e in f.parse_errors.iter() {
                errors.push(AnalysisError { path: path.clone(), line: Some(e.line), column: Some(e.column), message: e.message.clone() });
            }
            fresh.push((sha.clone(), ext_of(path), to_json(&f)));
            facts.insert(path.clone(), f);
            done += 1;
            if done % 25 == 0 {
                progress("extract", done, total, None);
            }
        }
        if !errors.is_empty() {
            let n = errors.len();
            return Err(OtoroError::with(
                "parse-failed",
                format!("{n} file(s) failed to parse; the previously published result is kept."),
                serde_json::to_value(&errors).unwrap_or(Value::Null),
            ));
        }

        progress("link", 0, 1, None);
        let files: Vec<(String, &FileFacts)> = sel.files.iter().map(|f| (f.path.clone(), &facts[&f.path])).collect();
        let linked = link(LinkInput { repo_id, commit: &commit, services: &services, files });
        if cancel.load(Ordering::SeqCst) {
            return Err(aborted());
        }

        let mut added = 0;
        let mut changed_count = 0;
        let current: HashMap<&str, &str> = sel.files.iter().map(|f| (f.path.as_str(), f.sha.as_str())).collect();
        for f in sel.files.iter() {
            match prev_files.get(&f.path) {
                None => added += 1,
                Some(prev) if prev != &f.sha => changed_count += 1,
                _ => {}
            }
        }
        let deleted = prev_files.keys().filter(|p| !current.contains_key(p.as_str())).count() as i64;
        let stats = AnalysisStats {
            files: total,
            added,
            changed: changed_count,
            deleted,
            reused: total - unique.len() as i64,
            excluded: sel.summary.values().sum(),
            symbols: linked.symbols.len() as i64,
            endpoints: linked.endpoints.len() as i64,
            guards: linked.guards.len() as i64,
            unresolved: linked.unresolved.len() as i64,
        };

        progress("commit", 0, 0, None);
        let mut stats_json = serde_json::to_value(&stats).unwrap_or(Value::Null);
        if let Value::Object(o) = &mut stats_json {
            o.insert("excludedByReason".into(), serde_json::to_value(&sel.summary).unwrap_or(Value::Null));
        }
        let rec = self.store.tx(|| {
            self.store.run(
                "INSERT INTO snapshots(id, repo_id, commit_sha, analyzer_version, config_hash, status, mode, started_at, finished_at, stats_json, errors_json) VALUES (?,?,?,?,?, 'success', ?, ?, ?, ?, '[]')",
                &[&snapshot_id, &repo_id, &commit, &analyzer_version(), &config_hash, &mode, &started_at, &now_iso(), &to_json(&stats_json)],
            )?;
            for f in sel.files.iter() {
                self.store.run("INSERT INTO snapshot_files(snapshot_id, path, blob_sha, status, reason) VALUES (?,?,?,?,?)", &[&snapshot_id, &f.path, &f.sha, &"analyzed", &None::<String>])?;
            }
            for x in sel.excluded.iter() {
                let reason = match &x.detail {
                    Some(d) => format!("{}: {d}", x.reason),
                    None => x.reason.to_string(),
                };
                self.store.run("INSERT INTO snapshot_files(snapshot_id, path, blob_sha, status, reason) VALUES (?,?,?,?,?)", &[&snapshot_id, &x.path, &None::<String>, &"excluded", &reason])?;
            }
            for (sha, ext, json) in fresh.iter() {
                self.store.run("INSERT OR IGNORE INTO fact_cache(blob_sha, ext, version, facts_json) VALUES (?,?,?,?)", &[sha, ext, &EXTRACTOR_VERSION, json])?;
            }
            self.replace_facts(repo_id, &linked)?;
            self.store.run("UPDATE repos SET published_snapshot_id = ?, status = 'ready', last_error = NULL WHERE id = ?", &[&snapshot_id, &repo_id])?;
            self.reconcile_all()
        })?;
        Ok((stats, rec, total))
    }

    fn replace_facts(&self, repo_id: &str, linked: &LinkedRepo) -> Result<()> {
        for t in ["symbols", "calls", "endpoints", "guards", "unresolved"] {
            self.store.run(&format!("DELETE FROM {t} WHERE repo_id = ?"), &[&repo_id])?;
        }
        for s in linked.symbols.iter() {
            let extra = to_json(
                &json!({ "docLines": s.doc_lines, "members": s.members, "readonlyMembers": s.readonly_members, "paramTypes": s.param_types, "roles": s.roles }),
            );
            self.store.run(
                "INSERT INTO symbols(id, repo_id, service_id, path, kind, name, qualified_name, signature, start_line, end_line, exported, doc, commit_sha, syntax_hash, extra_json) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
                &[&s.id, &s.repo_id, &s.service_id, &s.path, &s.kind, &s.name, &s.qualified_name, &s.signature, &s.start_line, &s.end_line, &(s.exported as i64), &s.doc, &s.commit, &s.syntax_hash, &extra],
            )?;
        }
        for c in linked.calls.iter() {
            self.store.run(
                "INSERT INTO calls(repo_id, from_symbol, to_symbol, path, line) VALUES (?,?,?,?,?)",
                &[&repo_id, &c.from_symbol_id, &c.to_symbol_id, &c.path, &c.line],
            )?;
        }
        for e in linked.endpoints.iter() {
            self.store.run(
                "INSERT INTO endpoints(id, repo_id, service_id, symbol_id, kind, method, url, origin, http_path, bus, topic, contract_key, status, reason, adapter, occurrences_json) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
                &[&e.id, &e.repo_id, &e.service_id, &e.symbol_id, &e.kind, &e.method, &e.url, &e.origin, &e.http_path, &e.bus, &e.topic, &e.key, &e.status, &e.reason, &e.adapter, &to_json(&e.occurrences)],
            )?;
        }
        for g in linked.guards.iter() {
            self.store.run(
                "INSERT INTO guards(id, repo_id, symbol_id, symbol, path, start_line, end_line, reject_when, throws, message, method, syntax_hash, commit_sha) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?)",
                &[&g.id, &g.repo_id, &g.symbol_id, &g.symbol, &g.path, &g.start_line, &g.end_line, &g.reject_when, &g.throws, &g.message, &g.method, &g.syntax_hash, &g.commit],
            )?;
        }
        for u in linked.unresolved.iter() {
            self.store.run(
                "INSERT INTO unresolved(repo_id, path, line, kind, detail, reason) VALUES (?,?,?,?,?,?)",
                &[&u.repo_id, &u.path, &u.line, &u.kind, &u.detail, &u.reason],
            )?;
        }
        Ok(())
    }

    /// Re-match every contract and re-derive every proposal from the published facts of all active repositories.
    fn reconcile_all(&self) -> Result<ReconcileStats> {
        let facts = self.load_facts()?;
        let active: HashSet<String> = self.list_repos()?.into_iter().map(|r| r.id).collect();
        let m = match_contracts(&facts.endpoints, &facts.services);
        let generated = generate_proposals(&facts, self.locale());
        reconcile(&self.store, &generated, &m, &active)
    }

    pub fn load_facts(&self) -> Result<FactSet> {
        let services = self.list_services(None)?;
        let symbols = self
            .store
            .all("SELECT s.* FROM symbols s JOIN repos r ON r.id = s.repo_id WHERE r.removed_at IS NULL ORDER BY s.id", &[])?
            .iter()
            .map(row_to_symbol)
            .collect();
        let mut endpoints: Vec<Endpoint> = self
            .store
            .all("SELECT e.* FROM endpoints e JOIN repos r ON r.id = e.repo_id WHERE r.removed_at IS NULL ORDER BY e.id", &[])?
            .iter()
            .map(row_to_endpoint)
            .collect();
        // Bus settings are read live so a changed setting is matched without re-analysis.
        let bus_by_svc: HashMap<&str, Option<String>> = services.iter().map(|s| (s.id.as_str(), s.bus.clone())).collect();
        for e in endpoints.iter_mut() {
            if e.kind.starts_with("event") {
                if let Some(sid) = &e.service_id {
                    e.bus = bus_by_svc.get(sid.as_str()).cloned().flatten();
                }
            }
        }
        let guards = self
            .store
            .all("SELECT g.* FROM guards g JOIN repos r ON r.id = g.repo_id WHERE r.removed_at IS NULL ORDER BY g.id", &[])?
            .iter()
            .map(row_to_guard)
            .collect();
        Ok(FactSet { services, symbols, endpoints, guards })
    }

    pub fn snapshots(&self, repo_id: &str, limit: i64) -> Result<Vec<Value>> {
        Ok(self
            .store
            .all("SELECT * FROM snapshots WHERE repo_id = ? ORDER BY started_at DESC LIMIT ?", &[&repo_id, &limit])?
            .iter()
            .map(|r| {
                json!({
                    "id": r.s("id"),
                    "repoId": r.s("repo_id"),
                    "commit": r.s("commit_sha"),
                    "status": r.s("status"),
                    "mode": r.s("mode"),
                    "startedAt": r.s("started_at"),
                    "finishedAt": r.truthy_s("finished_at"),
                    "stats": r.json("stats_json").unwrap_or_else(|| json!({})),
                    "errors": r.json("errors_json").unwrap_or_else(|| json!([])),
                })
            })
            .collect())
    }

    pub fn excluded_files(&self, repo_id: &str) -> Result<Vec<Value>> {
        let repo = self.get_repo(repo_id)?;
        let Some(sid) = repo.published_snapshot_id else { return Ok(vec![]) };
        Ok(self
            .store
            .all("SELECT path, reason FROM snapshot_files WHERE snapshot_id = ? AND status = 'excluded' ORDER BY path", &[&sid])?
            .iter()
            .map(|r| json!({ "path": r.s("path"), "reason": r.s("reason") }))
            .collect())
    }

    /// Analyzed files of the published snapshot: (path, blob).
    pub fn files(&self, repo_id: &str) -> Result<Vec<(String, String)>> {
        let repo = self.get_repo(repo_id)?;
        let Some(sid) = repo.published_snapshot_id else { return Ok(vec![]) };
        Ok(self
            .store
            .all("SELECT path, blob_sha FROM snapshot_files WHERE snapshot_id = ? AND status = 'analyzed' ORDER BY path", &[&sid])?
            .iter()
            .map(|r| (r.s("path"), r.s("blob_sha")))
            .collect())
    }

    pub fn files_json(&self, repo_id: &str) -> Result<Vec<Value>> {
        Ok(self.files(repo_id)?.into_iter().map(|(p, b)| json!({ "path": p, "blob": b })).collect())
    }

    // ─── Code facts ─────────────────────────────────────────────────────────

    pub fn symbols_in(&self, repo_id: Option<&str>, path: Option<&str>) -> Result<Vec<LinkedSymbol>> {
        match (repo_id, path) {
            (Some(r), Some(p)) => {
                Ok(self.store.all("SELECT * FROM symbols WHERE repo_id = ? AND path = ? ORDER BY start_line", &[&r, &p])?.iter().map(row_to_symbol).collect())
            }
            (Some(r), None) => {
                Ok(self.store.all("SELECT * FROM symbols WHERE repo_id = ? ORDER BY path, start_line", &[&r])?.iter().map(row_to_symbol).collect())
            }
            _ => Ok(self.load_facts()?.symbols),
        }
    }

    pub fn get_symbol(&self, id: &str) -> Result<Option<LinkedSymbol>> {
        Ok(self.store.get("SELECT * FROM symbols WHERE id = ?", &[&id])?.map(|r| row_to_symbol(&r)))
    }

    pub fn endpoints(&self, repo_id: Option<&str>, status: Option<&str>) -> Result<Vec<Endpoint>> {
        let mut rows = self.load_facts()?.endpoints;
        if let Some(r) = repo_id {
            rows.retain(|e| e.repo_id == r);
        }
        if let Some(s) = status {
            rows.retain(|e| e.status == s);
        }
        Ok(rows)
    }

    pub fn unresolved(&self, repo_id: Option<&str>) -> Result<Value> {
        let eps: Vec<Endpoint> = self.endpoints(repo_id, None)?.into_iter().filter(|e| e.status != "matched").collect();
        let rows = match repo_id {
            Some(r) => self.store.all("SELECT * FROM unresolved WHERE repo_id = ? ORDER BY path, line", &[&r])?,
            None => self
                .store
                .all("SELECT u.* FROM unresolved u JOIN repos r ON r.id = u.repo_id WHERE r.removed_at IS NULL ORDER BY u.repo_id, u.path, u.line", &[])?,
        };
        let refs: Vec<UnresolvedRef> = rows.iter().map(row_to_unresolved).filter(|r| !r.kind.starts_with("http") && !r.kind.starts_with("event")).collect();
        Ok(json!({ "endpoints": eps, "references": refs }))
    }

    /// Source at the recorded commit: never substitute the current file.
    pub fn read_source(&self, repo_id: &str, commit: &str, path: &str) -> Result<SourceResult> {
        let repo = self.get_repo(repo_id)?;
        let err = |r: &str| SourceResult::Err { ok: false, reason: r.into() };
        if !Path::new(&repo.path).exists() {
            return Ok(err("repository-unreachable"));
        }
        if !has_commit(&repo.path, commit) {
            return Ok(err("commit-missing"));
        }
        Ok(match read_file_at(&repo.path, commit, path) {
            Ok(content) => SourceResult::Ok { ok: true, content },
            Err(_) => err("file-missing"),
        })
    }

    // ─── Ontology: reading ──────────────────────────────────────────────────

    pub fn concepts(&self, status: Option<&[String]>, kind: Option<&[String]>, context_id: Option<&str>, include_rejected: bool) -> Result<Vec<Concept>> {
        let mut rows: Vec<Concept> = self.store.all("SELECT * FROM concepts ORDER BY kind, name, id", &[])?.iter().map(row_to_concept).collect();
        if !include_rejected && status.is_none() {
            rows.retain(|c| c.status != "rejected");
        }
        if let Some(s) = status {
            rows.retain(|c| s.contains(&c.status));
        }
        if let Some(k) = kind {
            rows.retain(|c| k.contains(&c.kind));
        }
        if let Some(ctx) = context_id {
            rows.retain(|c| c.context_id.as_deref() == Some(ctx) || c.id == ctx);
        }
        Ok(rows)
    }

    pub fn all_concepts(&self) -> Result<Vec<Concept>> {
        self.concepts(None, None, None, false)
    }

    pub fn get_concept(&self, id: &str) -> Result<Concept> {
        self.store
            .get("SELECT * FROM concepts WHERE id = ?", &[&id])?
            .map(|r| row_to_concept(&r))
            .ok_or_else(|| OtoroError::new("concept-not-found", format!("Unknown concept: {id}")))
    }

    pub fn find_concept(&self, term: &str) -> Result<Option<Concept>> {
        let all = self.all_concepts()?;
        let t = nfkc_lower(term);
        let name_eq = |c: &Concept| nfkc_lower(&c.name) == t;
        let alias_eq = |c: &Concept| c.aliases.iter().any(|a| nfkc_lower(a) == t);
        Ok(all
            .iter()
            .find(|c| c.id == term)
            .or_else(|| all.iter().find(|c| c.status == "accepted" && name_eq(c)))
            .or_else(|| all.iter().find(|c| c.status == "accepted" && alias_eq(c)))
            .or_else(|| all.iter().find(|c| name_eq(c)))
            .or_else(|| all.iter().find(|c| alias_eq(c)))
            .cloned())
    }

    pub fn relations(&self, node_id: Option<&str>, type_: Option<&str>, status: Option<&[String]>, include_rejected: bool) -> Result<Vec<Relation>> {
        let rows = match node_id {
            Some(n) => self.store.all("SELECT * FROM relations WHERE from_id = ? OR to_id = ? ORDER BY type, id", &[&n, &n])?,
            None => self.store.all("SELECT * FROM relations ORDER BY type, id", &[])?,
        };
        let mut rels: Vec<Relation> = rows.iter().map(row_to_relation).collect();
        if let Some(t) = type_ {
            rels.retain(|r| r.type_ == t);
        }
        if let Some(s) = status {
            rels.retain(|r| s.contains(&r.status));
        } else if !include_rejected {
            rels.retain(|r| r.status != "rejected");
        }
        Ok(rels)
    }

    pub fn get_relation(&self, id: &str) -> Result<Relation> {
        self.store
            .get("SELECT * FROM relations WHERE id = ?", &[&id])?
            .map(|r| row_to_relation(&r))
            .ok_or_else(|| OtoroError::new("relation-not-found", format!("Unknown relation: {id}")))
    }

    pub fn evidence_for(&self, owner_type: &str, owner_id: &str) -> Result<Vec<Evidence>> {
        Ok(self
            .store
            .all("SELECT * FROM evidence WHERE owner_type = ? AND owner_id = ? ORDER BY role, path, start_line", &[&owner_type, &owner_id])?
            .iter()
            .map(row_to_evidence)
            .collect())
    }

    pub fn history(&self, target_type: &str, target_id: &str) -> Result<Vec<RevisionRecord>> {
        Ok(self
            .store
            .all("SELECT * FROM revisions WHERE target_type = ? AND target_id = ? ORDER BY seq", &[&target_type, &target_id])?
            .iter()
            .map(row_to_revision)
            .collect())
    }

    pub fn recent_history(&self, limit: i64) -> Result<Vec<RevisionRecord>> {
        Ok(self.store.all("SELECT * FROM revisions ORDER BY seq DESC LIMIT ?", &[&limit])?.iter().map(row_to_revision).collect())
    }

    pub fn connections(&self, repo_id: Option<&str>, include_detached: bool, include_rejected: bool, status: Option<&[String]>) -> Result<Vec<Connection>> {
        let mut rows: Vec<Connection> = self.store.all("SELECT * FROM connections ORDER BY kind, contract, id", &[])?.iter().map(row_to_connection).collect();
        if !include_detached {
            rows.retain(|c| !c.detached);
        }
        if let Some(s) = status {
            rows.retain(|c| s.contains(&c.status));
        } else if !include_rejected {
            rows.retain(|c| c.status != "rejected");
        }
        if let Some(r) = repo_id {
            rows.retain(|c| c.from_repo_id == r || c.to_repo_id == r);
        }
        Ok(rows)
    }

    pub fn get_connection(&self, id: &str) -> Result<Connection> {
        self.store
            .get("SELECT * FROM connections WHERE id = ?", &[&id])?
            .map(|r| row_to_connection(&r))
            .ok_or_else(|| OtoroError::new("connection-not-found", format!("Unknown connection: {id}")))
    }

    /// Node kind lookup for relation validation.
    pub fn node_kind(&self, id: &str) -> Result<Option<String>> {
        if let Some(c) = self.store.get("SELECT kind FROM concepts WHERE id = ?", &[&id])? {
            return Ok(Some(c.s("kind")));
        }
        if self.store.get("SELECT id FROM symbols WHERE id = ?", &[&id])?.is_some() {
            return Ok(Some("Symbol".into()));
        }
        if self.store.get("SELECT id FROM relations WHERE from_id = ? AND from_kind = 'Symbol'", &[&id])?.is_some() {
            return Ok(Some("Symbol".into()));
        }
        if id.starts_with("channel:") {
            return Ok(Some("EventChannel".into()));
        }
        if id.starts_with("http:") {
            return Ok(Some("HttpOperation".into()));
        }
        if self.store.get("SELECT id FROM services WHERE id = ?", &[&id])?.is_some() {
            return Ok(Some("Service".into()));
        }
        if self.store.get("SELECT id FROM repos WHERE id = ?", &[&id])?.is_some() {
            return Ok(Some("Repository".into()));
        }
        Ok(None)
    }

    // ─── Ontology: editing & review ─────────

    pub fn create_concept(&self, input: &ConceptInput) -> Result<ConceptWithWarnings> {
        let id = uuid();
        let now = now_iso();
        let status = input.status.clone().unwrap_or_else(|| "accepted".into());
        let draft = Concept {
            id: id.clone(),
            kind: input.kind.clone(),
            name: js_trim(&input.name).to_string(),
            definition: input.definition.clone().unwrap_or_default(),
            aliases: dedupe(&input.aliases.clone().unwrap_or_default()),
            context_id: if input.kind == "Context" { None } else { input.context_id.clone() },
            status: status.clone(),
            origin: "manual".into(),
            freshness: "valid".into(),
            revision: 1,
            proposal_reason: None,
            draft_definition: None,
            created_at: now.clone(),
            updated_at: now.clone(),
        };
        let warnings = if status == "accepted" { self.validate_concept(&draft)? } else { vec![] };
        self.store.tx(|| {
            self.store.run(
                "INSERT INTO concepts(id, kind, name, definition, aliases_json, context_id, status, origin, freshness, revision, created_at, updated_at) VALUES (?,?,?,?,?,?,?, 'manual', 'valid', 1, ?, ?)",
                &[&id, &draft.kind, &draft.name, &draft.definition, &to_json(&draft.aliases), &draft.context_id, &status, &now, &now],
            )?;
            record_revision(&self.store, Rev { target_type: "concept", target_id: &id, op: "create", after: Some(val(&draft)), reason: input.reason.clone(), ..Default::default() })
        })?;
        self.changed("ontology")?;
        Ok(ConceptWithWarnings { concept: self.get_concept(&id)?, warnings })
    }

    /// Validate a concept for acceptance. Errors on problems; returns warnings.
    pub fn validate_concept(&self, c: &Concept) -> Result<Vec<String>> {
        if js_trim(&c.name).is_empty() {
            return Err(OtoroError::new("name-required", "代表名は必須です / a name is required"));
        }
        if !CONCEPT_KINDS.contains(&c.kind.as_str()) {
            return Err(OtoroError::new("kind-required", "承認するには種類を決めてください / choose a kind before accepting"));
        }
        if c.kind != "Context" {
            let Some(ctx_id) = &c.context_id else {
                return Err(OtoroError::new("context-required", "承認するには所属領域 (Context) を 1 つ指定してください / accepted concepts need a Context"));
            };
            let ctx = self.store.get("SELECT kind, status FROM concepts WHERE id = ?", &[ctx_id])?;
            match ctx {
                Some(ctx) if ctx.s("kind") == "Context" => {
                    if ctx.s("status") != "accepted" {
                        return Err(OtoroError::new("context-not-accepted", "所属領域を先に承認してください / accept the Context first"));
                    }
                }
                _ => return Err(OtoroError::new("context-invalid", "所属領域には Context を指定してください / contextId must point to a Context")),
            }
        }
        let mut warnings = Vec::new();
        let dup = self.store.get(
            "SELECT id FROM concepts WHERE id <> ? AND kind = ? AND COALESCE(context_id, '') = COALESCE(?, '') AND lower(name) = lower(?) AND status = 'accepted'",
            &[&c.id, &c.kind, &c.context_id, &c.name],
        )?;
        if dup.is_some() {
            warnings.push(format!("同じ領域・種類に同名の概念があります / another {} named \"{}\" exists in this context", c.kind, c.name));
        }
        Ok(warnings)
    }

    fn check_revision(current: i64, expected: Option<i64>) -> Result<()> {
        if let Some(e) = expected {
            if e != current {
                return Err(OtoroError::with(
                    "revision-conflict",
                    format!("別の変更が先に保存されました (rev {current}) / the item changed (rev {current}); reload and retry"),
                    json!({ "current": current }),
                ));
            }
        }
        Ok(())
    }

    fn apply_patch(before: &Concept, patch: &ConceptPatch) -> Concept {
        let mut after = before.clone();
        if let Some(k) = &patch.kind {
            after.kind = k.clone();
        }
        if let Some(n) = &patch.name {
            after.name = js_trim(n).to_string();
        }
        if let Some(d) = &patch.definition {
            after.definition = d.clone();
        }
        if let Some(a) = &patch.aliases {
            after.aliases = dedupe(a);
        }
        if let Some(c) = &patch.context_id {
            after.context_id = c.clone();
        }
        if after.kind == "Context" {
            after.context_id = None;
        }
        after
    }

    pub fn update_concept(&self, id: &str, patch: &ConceptPatch, expected_revision: Option<i64>) -> Result<ConceptWithWarnings> {
        let before = self.get_concept(id)?;
        Self::check_revision(before.revision, expected_revision)?;
        let after = Self::apply_patch(&before, patch);
        let warnings = if after.status == "accepted" { self.validate_concept(&after)? } else { vec![] };
        if after.kind != before.kind {
            // Changing kind must keep existing accepted relations valid.
            for r in self.relations(Some(id), None, None, false)? {
                if r.status == "rejected" {
                    continue;
                }
                let fk = if r.from_id == id { after.kind.clone() } else { r.from_kind.clone() };
                let tk = if r.to_id == id { after.kind.clone() } else { r.to_kind.clone() };
                if let Some(issue) = check_relation_kinds(&r.type_, &fk, &tk) {
                    if r.status == "accepted" {
                        return Err(OtoroError::new("type-constraint", issue.message));
                    }
                }
            }
        }
        self.store.tx(|| {
            self.store.run(
                "UPDATE concepts SET kind=?, name=?, definition=?, aliases_json=?, context_id=?, revision=revision+1, updated_at=? WHERE id=?",
                &[&after.kind, &after.name, &after.definition, &to_json(&after.aliases), &after.context_id, &now_iso(), &id],
            )?;
            self.store.run("UPDATE relations SET from_kind = ? WHERE from_id = ?", &[&after.kind, &id])?;
            self.store.run("UPDATE relations SET to_kind = ? WHERE to_id = ?", &[&after.kind, &id])?;
            record_revision(
                &self.store,
                Rev {
                    target_type: "concept",
                    target_id: id,
                    op: "update",
                    before: Some(val(&before)),
                    after: Some(val(&after)),
                    reason: patch.reason.clone(),
                    evidence: Some(val(&self.evidence_for("concept", id)?)),
                    ..Default::default()
                },
            )
        })?;
        self.changed("ontology")?;
        Ok(ConceptWithWarnings { concept: self.get_concept(id)?, warnings })
    }

    pub fn accept_concept(&self, id: &str, patch: &ConceptPatch, expected_revision: Option<i64>) -> Result<ConceptWithWarnings> {
        let before = self.get_concept(id)?;
        Self::check_revision(before.revision, expected_revision)?;
        let warnings = self.store.tx(|| {
            let mut after = Self::apply_patch(&before, patch);
            after.status = "accepted".into();
            let warnings = self.validate_concept(&after)?;
            self.store.run(
                "UPDATE concepts SET kind=?, name=?, definition=?, aliases_json=?, context_id=?, status='accepted', revision=revision+1, updated_at=? WHERE id=?",
                &[&after.kind, &after.name, &after.definition, &to_json(&after.aliases), &after.context_id, &now_iso(), &id],
            )?;
            self.store.run("UPDATE relations SET from_kind = ? WHERE from_id = ?", &[&after.kind, &id])?;
            self.store.run("UPDATE relations SET to_kind = ? WHERE to_id = ?", &[&after.kind, &id])?;
            record_revision(
                &self.store,
                Rev {
                    target_type: "concept",
                    target_id: id,
                    op: "accept",
                    before: Some(val(&before)),
                    after: Some(val(&after)),
                    reason: patch.reason.clone(),
                    evidence: Some(val(&self.evidence_for("concept", id)?)),
                    ..Default::default()
                },
            )?;
            Ok(warnings)
        })?;
        self.changed("ontology")?;
        Ok(ConceptWithWarnings { concept: self.get_concept(id)?, warnings })
    }

    pub fn reject_concept(&self, id: &str, reason: Option<String>, expected_revision: Option<i64>) -> Result<Concept> {
        let before = self.get_concept(id)?;
        Self::check_revision(before.revision, expected_revision)?;
        self.store.tx(|| {
            self.store.run("UPDATE concepts SET status='rejected', revision=revision+1, updated_at=? WHERE id=?", &[&now_iso(), &id])?;
            // Candidate relations that hang off a rejected concept go with it.
            for r in self.relations(Some(id), None, Some(&["candidate".to_string()]), false)? {
                self.store.run("UPDATE relations SET status='rejected', revision=revision+1, updated_at=? WHERE id=?", &[&now_iso(), &r.id])?;
            }
            let mut after = before.clone();
            after.status = "rejected".into();
            record_revision(
                &self.store,
                Rev {
                    target_type: "concept",
                    target_id: id,
                    op: "reject",
                    before: Some(val(&before)),
                    after: Some(val(&after)),
                    reason: reason.clone(),
                    evidence: Some(val(&self.evidence_for("concept", id)?)),
                    ..Default::default()
                },
            )
        })?;
        self.changed("ontology")?;
        self.get_concept(id)
    }

    /// Link a candidate to an existing concept ("既存概念への紐付け"): evidence, aliases and relations move over.
    pub fn merge_concept(&self, candidate_id: &str, into_id: &str, reason: Option<String>) -> Result<Concept> {
        if candidate_id == into_id {
            return Err(OtoroError::new("self-merge", "Cannot merge a concept into itself."));
        }
        let cand = self.get_concept(candidate_id)?;
        let into = self.get_concept(into_id)?;
        if cand.status == "accepted" {
            return Err(OtoroError::new("merge-accepted", "Only candidates can be linked into another concept."));
        }
        self.store.tx(|| {
            let mut all = into.aliases.clone();
            all.extend(cand.aliases.clone());
            if cand.name != into.name {
                all.push(cand.name.clone());
            }
            let aliases = dedupe(&all);
            self.store.run(
                "UPDATE concepts SET aliases_json = ?, revision = revision + 1, updated_at = ? WHERE id = ?",
                &[&to_json(&aliases), &now_iso(), &into_id],
            )?;
            for r in self.relations(Some(candidate_id), None, None, true)? {
                let from_id = if r.from_id == candidate_id { into_id.to_string() } else { r.from_id.clone() };
                let to_id = if r.to_id == candidate_id { into_id.to_string() } else { r.to_id.clone() };
                let from_kind = if r.from_id == candidate_id { into.kind.clone() } else { r.from_kind.clone() };
                let to_kind = if r.to_id == candidate_id { into.kind.clone() } else { r.to_kind.clone() };
                let dup = self
                    .store
                    .get("SELECT id FROM relations WHERE from_id = ? AND type = ? AND to_id = ? AND id <> ?", &[&from_id, &r.type_, &to_id, &r.id])?;
                if dup.is_some() || from_id == to_id || check_relation_kinds(&r.type_, &from_kind, &to_kind).is_some() {
                    self.store.run("DELETE FROM evidence WHERE owner_type='relation' AND owner_id = ?", &[&r.id])?;
                    self.store.run("DELETE FROM relations WHERE id = ?", &[&r.id])?;
                    if let Some(d) = dup {
                        self.store.run("UPDATE proposals SET target_id = ? WHERE target_id = ?", &[&d.s("id"), &r.id])?;
                    }
                    continue;
                }
                self.store.run(
                    "UPDATE relations SET from_id=?, from_kind=?, to_id=?, to_kind=?, updated_at=? WHERE id=?",
                    &[&from_id, &from_kind, &to_id, &to_kind, &now_iso(), &r.id],
                )?;
            }
            self.store.run("UPDATE evidence SET owner_id = ? WHERE owner_type = 'concept' AND owner_id = ?", &[&into_id, &candidate_id])?;
            self.store.run("UPDATE proposals SET target_id = ?, decision = 'merged' WHERE kind = 'concept' AND target_id = ?", &[&into_id, &candidate_id])?;
            self.store.run("UPDATE concepts SET context_id = ? WHERE context_id = ?", &[&into_id, &candidate_id])?;
            self.store.run("DELETE FROM concepts WHERE id = ?", &[&candidate_id])?;
            let after = json!({ "into": into_id });
            record_revision(
                &self.store,
                Rev {
                    target_type: "concept",
                    target_id: into_id,
                    op: "merge",
                    before: Some(val(&cand)),
                    after: Some(after.clone()),
                    reason: reason.clone(),
                    ..Default::default()
                },
            )?;
            record_revision(
                &self.store,
                Rev {
                    target_type: "concept",
                    target_id: candidate_id,
                    op: "merged-into",
                    before: Some(val(&cand)),
                    after: Some(after),
                    reason: reason.clone(),
                    ..Default::default()
                },
            )
        })?;
        self.changed("ontology")?;
        self.get_concept(into_id)
    }

    pub fn delete_concept(&self, id: &str, reason: Option<String>) -> Result<()> {
        let before = self.get_concept(id)?;
        if before.status == "accepted" {
            return Err(OtoroError::new("delete-accepted", "Accepted concepts cannot be deleted; reject them instead so the decision is kept."));
        }
        self.store.tx(|| {
            delete_concept(&self.store, id)?;
            self.store.run("UPDATE proposals SET target_id = NULL WHERE target_id = ?", &[&id])?;
            record_revision(
                &self.store,
                Rev { target_type: "concept", target_id: id, op: "delete", before: Some(val(&before)), reason: reason.clone(), ..Default::default() },
            )
        })?;
        self.changed("ontology")
    }

    pub fn create_relation(&self, input: &RelationInput) -> Result<Relation> {
        let (from_id, to_id, t) = (input.from_id.as_str(), input.to_id.as_str(), input.type_.as_str());
        let Some(rule) = relation_rule(t) else {
            return Err(OtoroError::new("unknown-relation", format!("Unknown relation type: {t}")));
        };
        if rule.derived {
            return Err(OtoroError::new(
                "derived-relation",
                format!("{t} は解析から導出される関係のため手動では登録できません / {t} is derived from code and cannot be stored manually"),
            ));
        }
        if from_id == to_id {
            return Err(OtoroError::new("self-relation", "自己への関係は登録できません / a node cannot relate to itself"));
        }
        let from_kind = self.node_kind(from_id)?.ok_or_else(|| OtoroError::new("node-not-found", format!("Unknown node: {from_id}")))?;
        let to_kind = self.node_kind(to_id)?.ok_or_else(|| OtoroError::new("node-not-found", format!("Unknown node: {to_id}")))?;
        if let Some(issue) = check_relation_kinds(t, &from_kind, &to_kind) {
            return Err(OtoroError::with(issue.code, issue.message, json!({ "fromKind": from_kind, "toKind": to_kind, "type": t })));
        }
        if rule.reason_required && input.reason.as_deref().map(|r| js_trim(r).is_empty()).unwrap_or(true) {
            return Err(OtoroError::new("reason-required", format!("{t} には理由が必要です / {t} requires a reason")));
        }
        let mut existing = self.store.get("SELECT * FROM relations WHERE from_id = ? AND type = ? AND to_id = ?", &[&from_id, &t, &to_id])?;
        if existing.is_none() && rule.symmetric {
            existing = self.store.get("SELECT * FROM relations WHERE from_id = ? AND type = ? AND to_id = ?", &[&to_id, &t, &from_id])?;
        }
        let status = input.status.clone().unwrap_or_else(|| "accepted".into());
        if let Some(e) = &existing {
            if e.s("status") != "rejected" {
                return Err(OtoroError::with(
                    "duplicate-relation",
                    "同じ関係が既に登録されています / this relation already exists",
                    json!({ "id": e.s("id") }),
                ));
            }
        }
        let id = existing.as_ref().map(|e| e.s("id")).unwrap_or_else(uuid);
        let now = now_iso();
        self.store.tx(|| {
            if status == "accepted" {
                self.ensure_endpoints_accepted(from_id, to_id, input.accept_endpoints)?;
            }
            if existing.is_some() {
                self.store.run("UPDATE relations SET status=?, origin='manual', reason=?, revision=revision+1, updated_at=? WHERE id=?", &[&status, &input.reason, &now, &id])?;
            } else {
                self.store.run(
                    "INSERT INTO relations(id, from_id, from_kind, type, to_id, to_kind, origin, status, freshness, reason, revision, created_at, updated_at) VALUES (?,?,?,?,?,?, 'manual', ?, 'valid', ?, 1, ?, ?)",
                    &[&id, &from_id, &from_kind, &t, &to_id, &to_kind, &status, &input.reason, &now, &now],
                )?;
            }
            record_revision(
                &self.store,
                Rev {
                    target_type: "relation",
                    target_id: &id,
                    op: if existing.is_some() { "relink" } else { "create" },
                    after: Some(json!({ "fromId": from_id, "type": t, "toId": to_id, "status": status })),
                    reason: input.reason.clone(),
                    ..Default::default()
                },
            )
        })?;
        self.changed("ontology")?;
        self.get_relation(&id)
    }

    fn ensure_endpoints_accepted(&self, from_id: &str, to_id: &str, accept_endpoints: bool) -> Result<()> {
        for nid in [from_id, to_id] {
            let Some(c) = self.store.get("SELECT * FROM concepts WHERE id = ?", &[&nid])? else { continue };
            if c.s("status") == "accepted" {
                continue;
            }
            if !accept_endpoints {
                let name = c.s("name");
                return Err(OtoroError::with(
                    "endpoint-not-accepted",
                    format!("「{name}」が未承認です。両端と同時に承認してください / \"{name}\" is not accepted yet; accept both ends together"),
                    json!({ "conceptId": nid }),
                ));
            }
            let concept = row_to_concept(&c);
            self.validate_concept(&concept)?;
            self.store.run("UPDATE concepts SET status='accepted', revision=revision+1, updated_at=? WHERE id=?", &[&now_iso(), &concept.id])?;
            let mut after = concept.clone();
            after.status = "accepted".into();
            record_revision(
                &self.store,
                Rev {
                    target_type: "concept",
                    target_id: &concept.id,
                    op: "accept",
                    before: Some(val(&concept)),
                    after: Some(val(&after)),
                    reason: Some("accepted together with a relation".into()),
                    ..Default::default()
                },
            )?;
        }
        Ok(())
    }

    pub fn accept_relation(&self, id: &str, accept_endpoints: bool, reason: Option<String>, expected_revision: Option<i64>) -> Result<Relation> {
        let before = self.get_relation(id)?;
        Self::check_revision(before.revision, expected_revision)?;
        let fk = self.node_kind(&before.from_id)?.unwrap_or_else(|| before.from_kind.clone());
        let tk = self.node_kind(&before.to_id)?.unwrap_or_else(|| before.to_kind.clone());
        if let Some(issue) = check_relation_kinds(&before.type_, &fk, &tk) {
            return Err(OtoroError::new(issue.code, issue.message));
        }
        if relation_rule(&before.type_).map(|r| r.reason_required).unwrap_or(false)
            && reason.clone().or(before.reason.clone()).filter(|r| !r.is_empty()).is_none()
        {
            return Err(OtoroError::new("reason-required", format!("{} requires a reason", before.type_)));
        }
        self.store.tx(|| {
            self.ensure_endpoints_accepted(&before.from_id, &before.to_id, accept_endpoints)?;
            self.store.run(
                "UPDATE relations SET status='accepted', reason=COALESCE(?, reason), revision=revision+1, updated_at=? WHERE id=?",
                &[&reason, &now_iso(), &id],
            )?;
            let mut after = before.clone();
            after.status = "accepted".into();
            record_revision(
                &self.store,
                Rev {
                    target_type: "relation",
                    target_id: id,
                    op: "accept",
                    before: Some(val(&before)),
                    after: Some(val(&after)),
                    reason: reason.clone(),
                    evidence: Some(val(&self.evidence_for("relation", id)?)),
                    ..Default::default()
                },
            )
        })?;
        self.changed("ontology")?;
        self.get_relation(id)
    }

    /// Reject a candidate, or unlink an accepted relation; both keep their history.
    pub fn reject_relation(&self, id: &str, reason: Option<String>, expected_revision: Option<i64>) -> Result<Relation> {
        let before = self.get_relation(id)?;
        Self::check_revision(before.revision, expected_revision)?;
        self.store.tx(|| {
            self.store.run("UPDATE relations SET status='rejected', revision=revision+1, updated_at=? WHERE id=?", &[&now_iso(), &id])?;
            let mut after = before.clone();
            after.status = "rejected".into();
            record_revision(
                &self.store,
                Rev {
                    target_type: "relation",
                    target_id: id,
                    op: if before.status == "accepted" { "unlink" } else { "reject" },
                    before: Some(val(&before)),
                    after: Some(val(&after)),
                    reason: reason.clone(),
                    evidence: Some(val(&self.evidence_for("relation", id)?)),
                    ..Default::default()
                },
            )
        })?;
        self.changed("ontology")?;
        self.get_relation(id)
    }

    pub fn accept_connection(&self, id: &str, reason: Option<String>, expected_revision: Option<i64>) -> Result<Connection> {
        let before = self.get_connection(id)?;
        Self::check_revision(before.revision, expected_revision)?;
        self.store.tx(|| {
            self.store.run("UPDATE connections SET status='accepted', revision=revision+1, updated_at=? WHERE id=?", &[&now_iso(), &id])?;
            record_revision(
                &self.store,
                Rev {
                    target_type: "connection",
                    target_id: id,
                    op: "accept",
                    before: Some(val(&before)),
                    reason: reason.clone(),
                    evidence: Some(val(&self.evidence_for("connection", id)?)),
                    ..Default::default()
                },
            )
        })?;
        self.changed("ontology")?;
        self.get_connection(id)
    }

    pub fn reject_connection(&self, id: &str, reason: Option<String>, expected_revision: Option<i64>) -> Result<Connection> {
        let before = self.get_connection(id)?;
        Self::check_revision(before.revision, expected_revision)?;
        self.store.tx(|| {
            self.store.run("UPDATE connections SET status='rejected', revision=revision+1, updated_at=? WHERE id=?", &[&now_iso(), &id])?;
            record_revision(
                &self.store,
                Rev {
                    target_type: "connection",
                    target_id: id,
                    op: if before.status == "accepted" { "unlink" } else { "reject" },
                    before: Some(val(&before)),
                    reason: reason.clone(),
                    evidence: Some(val(&self.evidence_for("connection", id)?)),
                    ..Default::default()
                },
            )
        })?;
        self.changed("ontology")?;
        self.get_connection(id)
    }

    /// Resolve "要再確認" on an owner:
    ///  - adopt: take the analyzer's new reading (evidence moves to the new code, draft definition updated)
    ///  - keep:  keep the human definition, and confirm it against the new code
    ///  - detach: drop the stale evidence from this owner
    pub fn resolve_stale(&self, owner_type: &str, owner_id: &str, mode: &str, reason: Option<String>) -> Result<()> {
        let stale: Vec<Evidence> = self.evidence_for(owner_type, owner_id)?.into_iter().filter(|e| e.state == "stale").collect();
        self.store.tx(|| {
            for e in stale.iter() {
                if mode == "detach" || e.current.is_null() {
                    self.store.run("DELETE FROM evidence WHERE id = ?", &[&e.id])?;
                    continue;
                }
                let cur = &e.current;
                let text = cur.get("text").and_then(|v| v.as_str()).map(|s| s.to_string());
                let syntax = match cur.get("syntaxHash") {
                    Some(Value::String(s)) => Some(s.clone()),
                    _ => e.syntax_hash.clone(),
                };
                self.store.run(
                    "UPDATE evidence SET commit_sha=?, path=?, start_line=?, end_line=?, note=COALESCE(?, note), syntax_hash=?, state='valid', stale_reason=NULL, current_json=NULL, updated_at=? WHERE id=?",
                    &[
                        &cur.get("commit").and_then(|v| v.as_str()).unwrap_or(""),
                        &cur.get("path").and_then(|v| v.as_str()).unwrap_or(""),
                        &cur.get("startLine").and_then(|v| v.as_i64()).unwrap_or(0),
                        &cur.get("endLine").and_then(|v| v.as_i64()).unwrap_or(0),
                        &text,
                        &syntax,
                        &now_iso(),
                        &e.id,
                    ],
                )?;
            }
            if owner_type == "concept" && mode == "adopt" {
                let row = self.store.get("SELECT payload_json FROM proposals WHERE target_id = ? AND active = 1 ORDER BY updated_at DESC LIMIT 1", &[&owner_id])?;
                if let Some(def) = row.and_then(|r| r.json("payload_json")).and_then(|p| p.get("definition").and_then(|d| d.as_str()).map(|s| s.to_string())) {
                    if !def.is_empty() {
                        self.store.run("UPDATE concepts SET draft_definition = ? WHERE id = ?", &[&def, &owner_id])?;
                    }
                }
            }
            if owner_type == "connection" {
                self.store.run("UPDATE connections SET freshness='valid', stale_reason=NULL WHERE id = ? AND ? = 'keep'", &[&owner_id, &mode])?;
            }
            recompute_freshness(&self.store)?;
            record_revision(&self.store, Rev { target_type: owner_type, target_id: owner_id, op: &format!("resolve-{mode}"), before: Some(val(&stale)), reason: reason.clone(), ..Default::default() })
        })?;
        self.changed("ontology")
    }

    /// Attach manual evidence (a code range) to a concept or relation.
    pub fn add_evidence(&self, owner_type: &str, owner_id: &str, ev: &EvidenceInput) -> Result<String> {
        let id = format!("ev_{}", uuid());
        let now = now_iso();
        self.store.tx(|| {
            self.store.run(
                "INSERT INTO evidence(id, owner_type, owner_id, role, repo_id, commit_sha, path, start_line, end_line, symbol, syntax_hash, method, note, state, origin, created_at, updated_at)
         VALUES (?,?,?, 'manual', ?,?,?,?,?, NULL, NULL, 'manual', ?, 'valid', 'manual', ?, ?)",
                &[&id, &owner_type, &owner_id, &ev.repo_id, &ev.commit, &ev.path, &ev.start_line, &ev.end_line, &ev.note, &now, &now],
            )?;
            record_revision(&self.store, Rev { target_type: owner_type, target_id: owner_id, op: "add-evidence", after: Some(val(ev)), reason: ev.note.clone(), ..Default::default() })
        })?;
        self.changed("ontology")?;
        Ok(id)
    }

    // ─── Backup / restore ───────────────────────────────────────

    pub fn backup(&self, file: &str) -> Result<String> {
        let abs = abs_path(file);
        if abs.exists() {
            std::fs::remove_file(&abs)?;
        }
        let s = abs.to_string_lossy().into_owned();
        self.store.backup_to(&s)?;
        Ok(s)
    }

    pub fn restore(backup_file: &str, dir: &str) -> Result<Workspace> {
        let abs = abs_path(dir);
        std::fs::create_dir_all(&abs)?;
        let target = abs.join(DB_FILE);
        for suffix in ["", "-wal", "-shm"] {
            let p = PathBuf::from(format!("{}{suffix}", target.display()));
            if p.exists() {
                std::fs::remove_file(&p)?;
            }
        }
        std::fs::copy(abs_path(backup_file), &target)?;
        Workspace::open(&abs.to_string_lossy(), false)
    }
}

/// Extract many files using all available cores. Results come back in input order.
fn extract_parallel(items: &[(String, String, String)], cancel: &AtomicBool) -> Vec<FileFacts> {
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).min(items.len().max(1));
    if threads <= 1 || items.len() < 8 {
        return items.iter().map(|(_, path, text)| extract_file(path, text)).collect();
    }
    let next = AtomicUsize::new(0);
    let results: Mutex<Vec<Option<FileFacts>>> = Mutex::new(vec![None; items.len()]);
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| loop {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                let i = next.fetch_add(1, Ordering::SeqCst);
                if i >= items.len() {
                    break;
                }
                let (_, path, text) = &items[i];
                let f = extract_file(path, text);
                results.lock().unwrap()[i] = Some(f);
            });
        }
    });
    results.into_inner().unwrap().into_iter().map(|f| f.unwrap_or_default()).collect()
}
