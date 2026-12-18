//! Schema-versioned JSON export: concepts, relations, connections, decisions and
//! evidence locations. Source text, credentials and absolute local paths are never included.

use crate::model::{Evidence, EXPORT_FORMAT, SCHEMA_VERSION};
use crate::util::{now_iso, Result};
use crate::workspace::{analyzer_version, Workspace};
use indexmap::IndexSet;
use serde_json::{json, Map, Value};
use std::collections::HashSet;

fn put_opt(o: &mut Map<String, Value>, key: &str, v: &Option<String>) {
    if let Some(v) = v {
        o.insert(key.into(), json!(v));
    }
}

pub fn export_ontology(ws: &Workspace, include_candidates: bool) -> Result<Value> {
    let keep = |status: &str| status == "accepted" || (include_candidates && status == "candidate");
    let concepts: Vec<_> = ws.concepts(None, None, None, true)?.into_iter().filter(|c| keep(&c.status)).collect();
    let concept_ids: HashSet<&str> = concepts.iter().map(|c| c.id.as_str()).collect();
    let relations: Vec<_> = ws.relations(None, None, None, true)?.into_iter().filter(|r| keep(&r.status)).collect();
    let connections: Vec<_> = ws.connections(None, false, true, None)?.into_iter().filter(|c| keep(&c.status)).collect();
    let mut symbol_ids: IndexSet<String> = IndexSet::new();
    for r in relations.iter() {
        if r.from_kind == "Symbol" {
            symbol_ids.insert(r.from_id.clone());
        }
        if r.to_kind == "Symbol" {
            symbol_ids.insert(r.to_id.clone());
        }
    }
    for c in connections.iter() {
        symbol_ids.insert(c.from_symbol_id.clone());
        symbol_ids.insert(c.to_symbol_id.clone());
    }
    let mut evidence: Vec<Evidence> = Vec::new();
    for c in concepts.iter() {
        evidence.extend(ws.evidence_for("concept", &c.id)?);
    }
    for r in relations.iter() {
        evidence.extend(ws.evidence_for("relation", &r.id)?);
    }
    for c in connections.iter() {
        evidence.extend(ws.evidence_for("connection", &c.id)?);
    }
    let ev_ids = |t: &str, id: &str| -> Vec<String> { evidence.iter().filter(|e| e.owner_type == t && e.owner_id == id).map(|e| e.id.clone()).collect() };

    let mut symbols = Vec::new();
    for id in symbol_ids.iter() {
        if let Some(s) = ws.store.get("SELECT id, repo_id, path, kind, qualified_name, signature FROM symbols WHERE id = ?", &[id])? {
            symbols.push(json!({ "id": id, "repoId": s.s("repo_id"), "path": s.s("path"), "kind": s.s("kind"), "qualifiedName": s.s("qualified_name"), "signature": s.truthy_s("signature") }));
        } else {
            let ev = ws.store.get("SELECT repo_id, path, symbol FROM evidence WHERE anchor = ? LIMIT 1", &[id])?;
            symbols.push(json!({
                "id": id,
                "repoId": ev.as_ref().map(|e| e.s("repo_id")),
                "path": ev.as_ref().map(|e| e.s("path")),
                "kind": null,
                "qualifiedName": ev.as_ref().and_then(|e| e.truthy_s("symbol")),
                "signature": null,
                "missing": true,
            }));
        }
    }
    let rel_ids: HashSet<&str> = relations.iter().map(|r| r.id.as_str()).collect();
    let conn_ids: HashSet<&str> = connections.iter().map(|c| c.id.as_str()).collect();
    let decisions: Vec<Value> = ws
        .store
        .all("SELECT * FROM revisions WHERE target_type IN ('concept','relation','connection') ORDER BY seq", &[])?
        .iter()
        .filter(|r| {
            let t = r.s("target_id");
            concept_ids.contains(t.as_str()) || rel_ids.contains(t.as_str()) || conn_ids.contains(t.as_str())
        })
        .map(|r| json!({ "id": r.s("id"), "targetType": r.s("target_type"), "targetId": r.s("target_id"), "op": r.s("op"), "actor": r.s("actor"), "at": r.s("at"), "reason": r.truthy_s("reason") }))
        .collect();

    let info = ws.info()?;
    let mut repositories = Vec::new();
    for r in ws.list_repos()? {
        let remote = ws.store.get("SELECT remote_url FROM repos WHERE id = ?", &[&r.id])?.and_then(|x| x.truthy_s("remote_url"));
        repositories.push(json!({ "id": r.id, "name": r.name, "ref": r.ref_, "commit": r.published_commit, "remote": remote }));
    }
    let services: Vec<Value> = ws
        .list_services(None)?
        .into_iter()
        .map(|s| json!({ "id": s.id, "repoId": s.repo_id, "name": s.name, "rootDir": s.root_dir, "hosts": s.hosts, "bus": s.bus }))
        .collect();
    let concepts_out: Vec<Value> = concepts
        .iter()
        .map(|c| {
            let mut o = Map::new();
            o.insert("id".into(), json!(c.id));
            o.insert("kind".into(), json!(c.kind));
            put_opt(&mut o, "contextId", &c.context_id);
            o.insert("name".into(), json!(c.name));
            o.insert("definition".into(), json!(c.definition));
            o.insert("aliases".into(), json!(c.aliases));
            o.insert("status".into(), json!(c.status));
            o.insert("origin".into(), json!(c.origin));
            o.insert("freshness".into(), json!(c.freshness));
            o.insert("revision".into(), json!(c.revision));
            o.insert("evidenceIds".into(), json!(ev_ids("concept", &c.id)));
            Value::Object(o)
        })
        .collect();
    let relations_out: Vec<Value> = relations
        .iter()
        .map(|r| {
            let mut o = Map::new();
            o.insert("id".into(), json!(r.id));
            o.insert("from".into(), json!(r.from_id));
            o.insert("type".into(), json!(r.type_));
            o.insert("to".into(), json!(r.to_id));
            o.insert("origin".into(), json!(r.origin));
            o.insert("status".into(), json!(r.status));
            o.insert("freshness".into(), json!(r.freshness));
            put_opt(&mut o, "reason", &r.reason);
            o.insert("evidenceIds".into(), json!(ev_ids("relation", &r.id)));
            Value::Object(o)
        })
        .collect();
    let connections_out: Vec<Value> = connections
        .iter()
        .map(|c| {
            json!({
                "id": c.id,
                "kind": c.kind,
                "contract": c.contract,
                "from": { "repoId": c.from_repo_id, "symbolId": c.from_symbol_id, "symbol": c.from_symbol },
                "to": { "repoId": c.to_repo_id, "symbolId": c.to_symbol_id, "symbol": c.to_symbol },
                "status": c.status,
                "freshness": c.freshness,
                "ruleVersion": c.rule_version,
                "evidenceIds": ev_ids("connection", &c.id),
            })
        })
        .collect();
    let evidence_out: Vec<Value> = evidence
        .iter()
        .map(|e| {
            let mut o = Map::new();
            o.insert("id".into(), json!(e.id));
            o.insert("repoId".into(), json!(e.repo_id));
            o.insert("commit".into(), json!(e.commit));
            o.insert("path".into(), json!(e.path));
            o.insert("lines".into(), json!([e.start_line, e.end_line]));
            put_opt(&mut o, "symbol", &e.symbol);
            o.insert("method".into(), json!(e.method));
            o.insert("state".into(), json!(e.state));
            Value::Object(o)
        })
        .collect();

    Ok(json!({
        "format": EXPORT_FORMAT,
        "schemaVersion": SCHEMA_VERSION,
        "generator": { "name": "otoro", "analyzer": analyzer_version() },
        "exportedAt": now_iso(),
        "workspace": { "id": info.id, "name": info.name },
        "repositories": repositories,
        "services": services,
        "concepts": concepts_out,
        "relations": relations_out,
        "connections": connections_out,
        "symbols": symbols,
        "evidence": evidence_out,
        "decisions": decisions,
    }))
}
