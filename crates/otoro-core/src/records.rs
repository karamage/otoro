//! Row → record conversion and the revision log.

use crate::analyzer::link::{GuardFact, LinkedSymbol, UnresolvedRef};
use crate::db::{to_json, Row, Store};
use crate::model::*;
use crate::util::{now_iso, uuid, Result};
use serde::Deserialize;
use serde_json::Value;

pub fn row_to_repo(r: &Row) -> Repo {
    Repo {
        id: r.s("id"),
        name: r.s("name"),
        path: r.s("path"),
        ref_: r.opt_s("ref"),
        ref_kind: if r.opt_s("ref_kind").as_deref() == Some("commit") { "commit".into() } else { "branch".into() },
        include: r.json_or("include_json", vec![]),
        exclude: r.json_or("exclude_json", vec![]),
        status: r.s("status"),
        published_snapshot_id: r.opt_s("published_snapshot_id"),
        published_commit: r.opt_s("published_commit"),
        target_commit: r.opt_s("target_sha"),
        analyzed_at: r.opt_s("analyzed_at"),
        last_error: r.opt_s("last_error"),
        created_at: r.s("created_at"),
        removed_at: r.opt_s("removed_at"),
    }
}

pub const REPO_SELECT: &str = "SELECT r.*, sn.commit_sha AS published_commit, sn.finished_at AS analyzed_at
  FROM repos r LEFT JOIN snapshots sn ON sn.id = r.published_snapshot_id";

pub fn row_to_service(r: &Row) -> Service {
    Service {
        id: r.s("id"),
        repo_id: r.s("repo_id"),
        name: r.s("name"),
        root_dir: r.opt_s("root_dir").unwrap_or_default(),
        hosts: r.json_or("hosts_json", vec![]),
        bus: r.opt_s("bus"),
        is_default: r.b("is_default"),
    }
}

pub fn row_to_concept(r: &Row) -> Concept {
    Concept {
        id: r.s("id"),
        kind: r.s("kind"),
        name: r.s("name"),
        definition: r.opt_s("definition").unwrap_or_default(),
        aliases: r.json_or("aliases_json", vec![]),
        context_id: r.opt_s("context_id"),
        status: r.s("status"),
        origin: r.s("origin"),
        freshness: r.s("freshness"),
        revision: r.i("revision"),
        proposal_reason: r.opt_s("proposal_reason"),
        draft_definition: r.opt_s("draft_definition"),
        created_at: r.s("created_at"),
        updated_at: r.s("updated_at"),
    }
}

pub fn row_to_relation(r: &Row) -> Relation {
    Relation {
        id: r.s("id"),
        from_id: r.s("from_id"),
        from_kind: r.s("from_kind"),
        type_: r.s("type"),
        to_id: r.s("to_id"),
        to_kind: r.s("to_kind"),
        origin: r.s("origin"),
        status: r.s("status"),
        freshness: r.s("freshness"),
        reason: r.opt_s("reason"),
        revision: r.i("revision"),
        created_at: r.s("created_at"),
        updated_at: r.s("updated_at"),
    }
}

pub fn row_to_connection(r: &Row) -> Connection {
    Connection {
        id: r.s("id"),
        kind: r.s("kind"),
        contract: r.s("contract"),
        from_endpoint_id: r.s("from_endpoint"),
        to_endpoint_id: r.s("to_endpoint"),
        from_repo_id: r.s("from_repo"),
        to_repo_id: r.s("to_repo"),
        from_symbol_id: r.s("from_symbol_id"),
        to_symbol_id: r.s("to_symbol_id"),
        from_symbol: r.s("from_symbol"),
        to_symbol: r.s("to_symbol"),
        status: r.s("status"),
        freshness: r.s("freshness"),
        stale_reason: r.opt_s("stale_reason"),
        rule_version: r.s("rule_version"),
        config: r.json("config_json").unwrap_or_else(|| Value::Object(Default::default())),
        detached: r.b("detached"),
        revision: r.i("revision"),
        created_at: r.s("created_at"),
        updated_at: r.s("updated_at"),
    }
}

pub fn row_to_evidence(r: &Row) -> Evidence {
    Evidence {
        id: r.s("id"),
        owner_type: r.s("owner_type"),
        owner_id: r.s("owner_id"),
        role: r.s("role"),
        repo_id: r.s("repo_id"),
        commit: r.s("commit_sha"),
        path: r.s("path"),
        start_line: r.i("start_line"),
        end_line: r.i("end_line"),
        symbol: r.opt_s("symbol"),
        syntax_hash: r.opt_s("syntax_hash"),
        method: r.s("method"),
        note: r.opt_s("note"),
        state: r.s("state"),
        stale_reason: r.opt_s("stale_reason"),
        current: r.json("current_json").unwrap_or(Value::Null),
    }
}

pub fn row_to_endpoint(r: &Row) -> Endpoint {
    Endpoint {
        id: r.s("id"),
        repo_id: r.s("repo_id"),
        service_id: r.opt_s("service_id"),
        symbol_id: r.s("symbol_id"),
        kind: r.s("kind"),
        method: r.opt_s("method"),
        url: r.opt_s("url"),
        origin: r.opt_s("origin"),
        http_path: r.opt_s("http_path"),
        bus: r.opt_s("bus"),
        topic: r.opt_s("topic"),
        key: r.opt_s("contract_key"),
        status: r.s("status"),
        reason: r.opt_s("reason"),
        occurrences: r.json_or("occurrences_json", vec![]),
        adapter: r.s("adapter"),
    }
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct SymbolExtra {
    doc_lines: Option<(i64, i64)>,
    members: Option<Vec<String>>,
    readonly_members: Option<i64>,
    param_types: Option<Vec<String>>,
    roles: Option<Vec<String>>,
}

pub fn row_to_symbol(r: &Row) -> LinkedSymbol {
    let extra: SymbolExtra = r.json_or("extra_json", SymbolExtra::default());
    LinkedSymbol {
        id: r.s("id"),
        repo_id: r.s("repo_id"),
        service_id: r.opt_s("service_id"),
        path: r.s("path"),
        kind: r.s("kind"),
        name: r.s("name"),
        qualified_name: r.s("qualified_name"),
        signature: r.opt_s("signature"),
        start_line: r.i("start_line"),
        end_line: r.i("end_line"),
        exported: r.b("exported"),
        doc: r.opt_s("doc"),
        commit: r.s("commit_sha"),
        syntax_hash: r.s("syntax_hash"),
        doc_lines: extra.doc_lines,
        members: extra.members,
        readonly_members: extra.readonly_members.unwrap_or(0),
        param_types: extra.param_types.unwrap_or_default(),
        roles: extra.roles.unwrap_or_default(),
    }
}

pub fn row_to_guard(r: &Row) -> GuardFact {
    GuardFact {
        id: r.s("id"),
        repo_id: r.s("repo_id"),
        symbol_id: r.s("symbol_id"),
        symbol: r.s("symbol"),
        path: r.s("path"),
        start_line: r.i("start_line"),
        end_line: r.i("end_line"),
        reject_when: r.s("reject_when"),
        throws: r.s("throws"),
        message: r.opt_s("message"),
        method: r.s("method"),
        syntax_hash: r.s("syntax_hash"),
        commit: r.s("commit_sha"),
    }
}

pub fn row_to_unresolved(r: &Row) -> UnresolvedRef {
    UnresolvedRef { repo_id: r.s("repo_id"), path: r.s("path"), line: r.i("line"), kind: r.s("kind"), detail: r.s("detail"), reason: r.s("reason") }
}

pub fn row_to_revision(r: &Row) -> RevisionRecord {
    RevisionRecord {
        id: r.s("id"),
        target_type: r.s("target_type"),
        target_id: r.s("target_id"),
        op: r.s("op"),
        before: r.json("before_json").unwrap_or(Value::Null),
        after: r.json("after_json").unwrap_or(Value::Null),
        actor: r.s("actor"),
        at: r.s("at"),
        reason: r.opt_s("reason"),
        evidence: r.json("evidence_json").unwrap_or(Value::Null),
    }
}

/// A revision to record. `None` fields are stored as NULL (TypeScript `undefined`).
#[derive(Default)]
pub struct Rev<'a> {
    pub target_type: &'a str,
    pub target_id: &'a str,
    pub op: &'a str,
    pub before: Option<Value>,
    pub after: Option<Value>,
    pub actor: Option<&'a str>,
    pub reason: Option<String>,
    pub evidence: Option<Value>,
}

pub fn record_revision(store: &Store, rec: Rev) -> Result<()> {
    let seq = store.get("SELECT COALESCE(MAX(seq), 0) + 1 AS m FROM revisions", &[])?.map(|r| r.i("m")).unwrap_or(1);
    let before = rec.before.as_ref().map(|v| to_json(v));
    let after = rec.after.as_ref().map(|v| to_json(v));
    let evidence = rec.evidence.as_ref().map(|v| to_json(v));
    store.run(
        "INSERT INTO revisions(id, seq, target_type, target_id, op, before_json, after_json, actor, at, reason, evidence_json) VALUES (?,?,?,?,?,?,?,?,?,?,?)",
        &[&uuid(), &seq, &rec.target_type, &rec.target_id, &rec.op, &before, &after, &rec.actor.unwrap_or("local"), &now_iso(), &rec.reason, &evidence],
    )?;
    Ok(())
}

/// `serde_json::to_value` that never fails for our plain records.
pub fn val<T: serde::Serialize>(v: &T) -> Value {
    serde_json::to_value(v).unwrap_or(Value::Null)
}
