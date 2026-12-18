//! Read models for the IDE: repository map, domain model, detail panes, code annotations
//! and the review queue. Pure reads over the workspace.

use crate::db::Row;
use crate::model::{Concept, Connection, Relation};
use crate::records::{row_to_connection, val};
use crate::util::{locale_cmp, Result};
use crate::workspace::Workspace;
use indexmap::{IndexMap, IndexSet};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

/// `{ ...base, ...extra }`
pub fn spread(base: impl Serialize, extra: Value) -> Value {
    let mut v = val(&base);
    if let (Value::Object(o), Value::Object(e)) = (&mut v, extra) {
        for (k, x) in e {
            o.insert(k, x);
        }
    }
    v
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeLabel {
    pub id: String,
    pub kind: String,
    pub label: String,
    pub sublabel: Option<String>,
    pub status: Option<String>,
    pub repo_id: Option<String>,
    pub path: Option<String>,
    pub line: Option<i64>,
    pub commit: Option<String>,
}

impl NodeLabel {
    fn bare(id: &str, kind: &str, label: String, sublabel: Option<String>) -> Self {
        NodeLabel { id: id.into(), kind: kind.into(), label, sublabel, status: None, repo_id: None, path: None, line: None, commit: None }
    }
}

pub fn label_node(ws: &Workspace, id: &str, kind_hint: Option<&str>) -> Result<NodeLabel> {
    let st = &ws.store;
    if let Some(c) = st.get("SELECT * FROM concepts WHERE id = ?", &[&id])? {
        let ctx = match c.truthy_s("context_id") {
            Some(cid) => st.get("SELECT name FROM concepts WHERE id = ?", &[&cid])?,
            None => None,
        };
        let mut n = NodeLabel::bare(id, &c.s("kind"), c.s("name"), ctx.map(|x| x.s("name")));
        n.status = Some(c.s("status"));
        return Ok(n);
    }
    if let Some(s) = st.get("SELECT s.*, r.name AS repo_name FROM symbols s JOIN repos r ON r.id = s.repo_id WHERE s.id = ?", &[&id])? {
        return Ok(NodeLabel {
            id: id.into(),
            kind: "Symbol".into(),
            label: s.s("qualified_name"),
            sublabel: Some(format!("{} · {}:{}", s.s("repo_name"), s.s("path"), s.s("start_line"))),
            status: None,
            repo_id: Some(s.s("repo_id")),
            path: Some(s.s("path")),
            line: Some(s.i("start_line")),
            commit: Some(s.s("commit_sha")),
        });
    }
    if id.starts_with("channel:") {
        let parts: Vec<&str> = id.split(':').collect();
        let bus = parts.get(1).copied().unwrap_or("");
        let topic = parts.get(2..).map(|t| t.join(":")).unwrap_or_default();
        return Ok(NodeLabel::bare(id, "EventChannel", topic, if bus == "-" { None } else { Some(format!("bus {bus}")) }));
    }
    if let Some(rest) = id.strip_prefix("http:") {
        let (sid, label) = match rest.find(':') {
            Some(i) => (&rest[..i], &rest[i + 1..]),
            None => ("", rest),
        };
        let svc = st.get("SELECT name FROM services WHERE id = ?", &[&sid])?;
        return Ok(NodeLabel::bare(id, "HttpOperation", label.into(), svc.map(|s| s.s("name"))));
    }
    if let Some(svc) = st.get("SELECT s.*, r.name AS repo_name FROM services s JOIN repos r ON r.id = s.repo_id WHERE s.id = ?", &[&id])? {
        let mut n = NodeLabel::bare(id, "Service", svc.s("name"), Some(svc.s("repo_name")));
        n.repo_id = Some(svc.s("repo_id"));
        return Ok(n);
    }
    // A symbol that disappeared: recover a label from its evidence.
    if let Some(ev) = st.get("SELECT * FROM evidence WHERE anchor = ? LIMIT 1", &[&id])? {
        return Ok(NodeLabel {
            id: id.into(),
            kind: kind_hint.unwrap_or("Symbol").into(),
            label: ev.opt_s("symbol").unwrap_or_else(|| id.into()),
            sublabel: Some(format!("{}:{} (消失 / gone)", ev.s("path"), ev.s("start_line"))),
            status: Some("gone".into()),
            repo_id: Some(ev.s("repo_id")),
            path: Some(ev.s("path")),
            line: Some(ev.i("start_line")),
            commit: Some(ev.s("commit_sha")),
        });
    }
    Ok(NodeLabel::bare(id, kind_hint.unwrap_or("Unknown"), id.into(), None))
}

// ─── Repository map ──────────────────────────────────────────────────────

#[derive(Serialize)]
struct MapEdge {
    id: String,
    from: String,
    to: String,
    http: i64,
    event: i64,
    manual: i64,
    accepted: i64,
    candidate: i64,
    stale: i64,
    connections: Vec<Connection>,
    dependencies: Vec<Relation>,
}

#[derive(Serialize)]
struct Shared {
    id: String,
    a: String,
    b: String,
    concepts: Vec<Value>,
}

pub fn repo_map(ws: &Workspace, include_candidates: Option<bool>, repo_ids: &[String]) -> Result<Value> {
    let repos: Vec<_> = ws.list_repos()?.into_iter().filter(|r| repo_ids.is_empty() || repo_ids.contains(&r.id)).collect();
    let ids: HashSet<String> = repos.iter().map(|r| r.id.clone()).collect();
    let conns: Vec<Connection> =
        ws.connections(None, false, false, None)?.into_iter().filter(|c| ids.contains(&c.from_repo_id) && ids.contains(&c.to_repo_id)).collect();
    let services = ws.list_services(None)?;
    let st = &ws.store;
    let counts = |repo_id: &str| -> Result<Value> {
        Ok(json!({
            "symbols": st.count("SELECT COUNT(*) AS n FROM symbols WHERE repo_id = ? AND kind <> 'module'", &[&repo_id])?,
            "files": ws.files(repo_id)?.len(),
            "endpoints": st.count("SELECT COUNT(*) AS n FROM endpoints WHERE repo_id = ?", &[&repo_id])?,
            "unresolved": st.count("SELECT COUNT(*) AS n FROM endpoints WHERE repo_id = ? AND status IN ('unresolved','config-missing','ambiguous')", &[&repo_id])?,
            "rules": st.count("SELECT COUNT(*) AS n FROM guards WHERE repo_id = ?", &[&repo_id])?,
        }))
    };

    let mut edges: IndexMap<String, MapEdge> = IndexMap::new();
    fn edge<'a>(edges: &'a mut IndexMap<String, MapEdge>, from: &str, to: &str) -> &'a mut MapEdge {
        let key = format!("{from}->{to}");
        edges.entry(key.clone()).or_insert_with(|| MapEdge {
            id: key,
            from: from.into(),
            to: to.into(),
            http: 0,
            event: 0,
            manual: 0,
            accepted: 0,
            candidate: 0,
            stale: 0,
            connections: vec![],
            dependencies: vec![],
        })
    }
    for c in conns.iter() {
        if c.from_repo_id == c.to_repo_id {
            continue;
        }
        if c.status == "candidate" && include_candidates == Some(false) {
            continue;
        }
        let e = edge(&mut edges, &c.from_repo_id, &c.to_repo_id);
        e.connections.push(c.clone());
        if c.kind == "http" {
            e.http += 1;
        } else {
            e.event += 1;
        }
        if c.freshness == "stale" {
            e.stale += 1;
        } else if c.status == "accepted" {
            e.accepted += 1;
        } else {
            e.candidate += 1;
        }
    }
    let svc_repo: HashMap<&str, &str> = services.iter().map(|s| (s.id.as_str(), s.repo_id.as_str())).collect();
    for r in ws.relations(None, Some("dependsOn"), None, false)? {
        let (Some(a), Some(b)) = (svc_repo.get(r.from_id.as_str()).copied(), svc_repo.get(r.to_id.as_str()).copied()) else { continue };
        if a == b || !ids.contains(a) || !ids.contains(b) {
            continue;
        }
        // Arrow follows the call direction: the dependent calls the dependency.
        let e = edge(&mut edges, a, b);
        e.manual += 1;
        if r.status == "accepted" {
            e.accepted += 1;
        } else {
            e.candidate += 1;
        }
        e.dependencies.push(r);
    }

    // Shared business concepts: a different line style, never counted as communication.
    let realizes = st.all(
        "SELECT r.to_id AS concept_id, s.repo_id FROM relations r JOIN symbols s ON s.id = r.from_id WHERE r.type = 'realizes' AND r.status = 'accepted'",
        &[],
    )?;
    let mut repos_by_concept: IndexMap<String, IndexSet<String>> = IndexMap::new();
    for r in realizes.iter() {
        repos_by_concept.entry(r.s("concept_id")).or_default().insert(r.s("repo_id"));
    }
    let mut shared: IndexMap<String, Shared> = IndexMap::new();
    let mut add_shared = |a: &str, b: &str, concept_id: &str| -> Result<()> {
        if a == b || !ids.contains(a) || !ids.contains(b) {
            return Ok(());
        }
        let (x, y) = if a < b { (a, b) } else { (b, a) };
        let key = format!("{x}~{y}");
        let s = shared.entry(key.clone()).or_insert_with(|| Shared { id: key, a: x.into(), b: y.into(), concepts: vec![] });
        if !s.concepts.iter().any(|c| c["id"] == concept_id) {
            let name = st.get("SELECT name FROM concepts WHERE id = ?", &[&concept_id])?.map(|r| r.s("name")).unwrap_or_else(|| concept_id.into());
            s.concepts.push(json!({ "id": concept_id, "name": name }));
        }
        Ok(())
    };
    for (cid, set) in repos_by_concept.iter() {
        let arr: Vec<&String> = set.iter().collect();
        for i in 0..arr.len() {
            for j in i + 1..arr.len() {
                add_shared(arr[i], arr[j], cid)?;
            }
        }
    }
    for r in ws.relations(None, Some("correspondsTo"), Some(&["accepted".to_string()]), false)? {
        let empty = IndexSet::new();
        for a in repos_by_concept.get(&r.from_id).unwrap_or(&empty) {
            for b in repos_by_concept.get(&r.to_id).unwrap_or(&empty) {
                add_shared(a, b, &r.from_id)?;
            }
        }
    }

    let mut repos_out = Vec::new();
    for r in repos.iter() {
        let svcs: Vec<_> = services.iter().filter(|s| s.repo_id == r.id).collect();
        repos_out.push(spread(r, json!({ "services": svcs, "counts": counts(&r.id)? })));
    }
    let internal: Vec<&Connection> = conns.iter().filter(|c| c.from_repo_id == c.to_repo_id).collect();
    Ok(json!({
        "repos": repos_out,
        "edges": edges.values().collect::<Vec<_>>(),
        "shared": shared.values().collect::<Vec<_>>(),
        "internal": internal,
    }))
}

// ─── Domain model ────────────────────────────────────────────────────────

fn proposal_scores(ws: &Workspace) -> Result<HashMap<String, f64>> {
    let mut scores: HashMap<String, f64> = HashMap::new();
    for p in ws.store.all("SELECT target_id, payload_json FROM proposals WHERE kind = 'concept' AND active = 1", &[])? {
        let score = p.json("payload_json").and_then(|v| v.get("score").and_then(|s| s.as_f64())).unwrap_or(0.0);
        let id = p.s("target_id");
        let cur = scores.get(&id).copied().unwrap_or(0.0);
        scores.insert(id, cur.max(score));
    }
    Ok(scores)
}

/// JS numbers print integers without a fraction.
pub fn num(x: f64) -> Value {
    if x.fract() == 0.0 && x.abs() < 1e15 {
        Value::from(x as i64)
    } else {
        Value::from(x)
    }
}

pub fn domain_model(ws: &Workspace, include_candidates: Option<bool>) -> Result<Value> {
    let include = include_candidates != Some(false);
    let concepts: Vec<Concept> = ws.all_concepts()?.into_iter().filter(|c| include || c.status == "accepted").collect();
    let ids: HashSet<&str> = concepts.iter().map(|c| c.id.as_str()).collect();
    let relations: Vec<Relation> = ws
        .relations(None, None, None, false)?
        .into_iter()
        .filter(|r| ids.contains(r.from_id.as_str()) && ids.contains(r.to_id.as_str()) && (include || r.status == "accepted"))
        .collect();
    let mut imp: HashMap<String, i64> = HashMap::new();
    for r in ws.store.all("SELECT to_id, COUNT(*) AS n FROM relations WHERE type = 'realizes' AND status <> 'rejected' GROUP BY to_id", &[])? {
        imp.insert(r.s("to_id"), r.i("n"));
    }
    let scores = proposal_scores(ws)?;
    let mut repo_ids: HashMap<String, IndexSet<String>> = HashMap::new();
    for r in ws.store.all("SELECT DISTINCT owner_id, repo_id FROM evidence WHERE owner_type = 'concept'", &[])? {
        repo_ids.entry(r.s("owner_id")).or_default().insert(r.s("repo_id"));
    }
    for r in ws.store.all(
        "SELECT DISTINCT r.to_id, s.repo_id FROM relations r JOIN symbols s ON s.id = r.from_id WHERE r.type = 'realizes' AND r.status <> 'rejected'",
        &[],
    )? {
        repo_ids.entry(r.s("to_id")).or_default().insert(r.s("repo_id"));
    }
    let out: Vec<Value> = concepts
        .iter()
        .map(|c| {
            let score = scores.get(&c.id).copied().unwrap_or(if c.origin == "manual" { 1.0 } else { 0.0 });
            spread(
                c,
                json!({
                    "implementations": imp.get(&c.id).copied().unwrap_or(0),
                    "score": num(score),
                    "repoIds": repo_ids.get(&c.id).map(|s| s.iter().cloned().collect::<Vec<_>>()).unwrap_or_default(),
                }),
            )
        })
        .collect();
    Ok(json!({ "concepts": out, "relations": relations }))
}

// ─── Detail panes ────────────────────────────────────────────────────────

pub fn concept_detail(ws: &Workspace, id: &str) -> Result<Value> {
    let concept = ws.get_concept(id)?;
    let context = match &concept.context_id {
        Some(cid) => Some(ws.get_concept(cid)?),
        None => None,
    };
    let mut relations = Vec::new();
    for r in ws.relations(Some(id), None, None, true)? {
        let outgoing = r.from_id == id;
        let other = if outgoing { label_node(ws, &r.to_id, Some(&r.to_kind))? } else { label_node(ws, &r.from_id, Some(&r.from_kind))? };
        let evidence = ws.evidence_for("relation", &r.id)?;
        relations.push(spread(&r, json!({ "other": other, "outgoing": outgoing, "evidence": evidence })));
    }
    let proposals: Vec<Value> = ws
        .store
        .all("SELECT * FROM proposals WHERE kind = 'concept' AND target_id = ? ORDER BY updated_at DESC", &[&id])?
        .iter()
        .map(|p| {
            json!({
                "key": p.s("key"),
                "active": p.b("active"),
                "decision": p.s("decision"),
                "payload": p.json("payload_json"),
                "previous": p.json("previous_json"),
            })
        })
        .collect();
    let members: Vec<Concept> =
        if concept.kind == "Context" { ws.all_concepts()?.into_iter().filter(|c| c.context_id.as_deref() == Some(id)).collect() } else { vec![] };
    Ok(json!({
        "concept": concept,
        "context": context,
        "relations": relations,
        "evidence": ws.evidence_for("concept", id)?,
        "history": ws.history("concept", id)?,
        "proposals": proposals,
        "members": members,
    }))
}

pub fn relation_detail(ws: &Workspace, id: &str) -> Result<Value> {
    let relation = ws.get_relation(id)?;
    let from = label_node(ws, &relation.from_id, Some(&relation.from_kind))?;
    let to = label_node(ws, &relation.to_id, Some(&relation.to_kind))?;
    Ok(json!({
        "relation": relation,
        "from": from,
        "to": to,
        "evidence": ws.evidence_for("relation", id)?,
        "history": ws.history("relation", id)?,
    }))
}

fn repo_name(ws: &Workspace, id: &str) -> String {
    ws.get_repo(id).map(|r| r.name).unwrap_or_else(|_| id.to_string())
}

pub fn connection_detail(ws: &Workspace, id: &str) -> Result<Value> {
    let connection = ws.get_connection(id)?;
    let ep = |eid: &str| -> Result<Value> {
        Ok(match ws.store.get("SELECT * FROM endpoints WHERE id = ?", &[&eid])? {
            Some(r) => json!({
                "id": r.s("id"),
                "kind": r.s("kind"),
                "key": r.truthy_s("contract_key"),
                "status": r.s("status"),
                "reason": r.truthy_s("reason"),
                "url": r.truthy_s("url"),
                "bus": r.truthy_s("bus"),
            }),
            None => Value::Null,
        })
    };
    let evidence = ws.evidence_for("connection", id)?;
    let from: Vec<_> = evidence.iter().filter(|e| e.role == "from").collect();
    let to: Vec<_> = evidence.iter().filter(|e| e.role == "to").collect();
    Ok(json!({
        "connection": connection,
        "fromRepo": repo_name(ws, &connection.from_repo_id),
        "toRepo": repo_name(ws, &connection.to_repo_id),
        "fromEndpoint": ep(&connection.from_endpoint_id)?,
        "toEndpoint": ep(&connection.to_endpoint_id)?,
        "from": from,
        "to": to,
        "history": ws.history("connection", id)?,
    }))
}

pub fn symbol_detail(ws: &Workspace, id: &str) -> Result<Value> {
    let Some(symbol) = ws.get_symbol(id)? else { return Ok(Value::Null) };
    let mut realizes = Vec::new();
    for r in ws.relations(Some(id), Some("realizes"), None, false)? {
        let concept = label_node(ws, &r.to_id, None)?;
        realizes.push(json!({ "relation": r, "concept": concept }));
    }
    let mut callers = Vec::new();
    for r in ws.store.all("SELECT DISTINCT from_symbol FROM calls WHERE to_symbol = ?", &[&id])? {
        callers.push(label_node(ws, &r.s("from_symbol"), None)?);
    }
    let mut callees = Vec::new();
    for r in ws.store.all("SELECT DISTINCT to_symbol FROM calls WHERE from_symbol = ?", &[&id])? {
        callees.push(label_node(ws, &r.s("to_symbol"), None)?);
    }
    let endpoints: Vec<_> = ws.endpoints(Some(&symbol.repo_id), None)?.into_iter().filter(|e| e.symbol_id == id).collect();
    let connections: Vec<_> = ws.connections(None, false, false, None)?.into_iter().filter(|c| c.from_symbol_id == id || c.to_symbol_id == id).collect();
    Ok(json!({ "symbol": symbol, "realizes": realizes, "callers": callers, "callees": callees, "endpoints": endpoints, "connections": connections }))
}

/// Lines in a file that carry evidence, so code can lead back to rules and terms.
pub fn code_annotations(ws: &Workspace, repo_id: &str, path: &str) -> Result<Value> {
    let st = &ws.store;
    let rows: Vec<Row> = st.all("SELECT * FROM evidence WHERE repo_id = ? AND path = ? ORDER BY start_line", &[&repo_id, &path])?;
    let mut out = Vec::new();
    for r in rows.iter() {
        let owner_type = r.s("owner_type");
        let owner_id = r.s("owner_id");
        let mut owner: Option<(String, String, String, String)> = None; // type, label, kind, status
        if owner_type == "concept" {
            if let Some(c) = st.get("SELECT name, kind, status FROM concepts WHERE id = ?", &[&owner_id])? {
                owner = Some(("concept".into(), c.s("name"), c.s("kind"), c.s("status")));
            }
        } else if owner_type == "relation" {
            if let Some(rel) = st.get("SELECT * FROM relations WHERE id = ?", &[&owner_id])? {
                let concept_id = if rel.s("from_kind") == "Symbol" { rel.s("to_id") } else { rel.s("from_id") };
                let c = st.get("SELECT name, kind FROM concepts WHERE id = ?", &[&concept_id])?;
                let t = rel.s("type");
                let label = match &c {
                    Some(c) if t != "realizes" => format!("{} ({t})", c.s("name")),
                    _ => format!("{t} → {}", c.as_ref().map(|c| c.s("name")).unwrap_or(concept_id.clone())),
                };
                owner = Some(("relation".into(), label, t.clone(), rel.s("status")));
            }
        } else if owner_type == "connection" {
            if let Some(c) = st.get("SELECT * FROM connections WHERE id = ?", &[&owner_id])? {
                if !c.b("detached") {
                    let label = format!("{} {}", if c.s("kind") == "http" { "HTTP" } else { "Event" }, c.s("contract"));
                    owner = Some(("connection".into(), label, c.s("kind"), c.s("status")));
                }
            }
        }
        let Some((t, label, kind, status)) = owner else { continue };
        if status == "rejected" {
            continue;
        }
        let mut evidence = r.to_value();
        if let Value::Object(o) = &mut evidence {
            o.insert("id".into(), json!(r.s("id")));
            o.insert("startLine".into(), json!(r.i("start_line")));
            o.insert("endLine".into(), json!(r.i("end_line")));
            o.insert("commit".into(), json!(r.s("commit_sha")));
            o.insert("state".into(), r.to_value()["state"].clone());
            o.insert("role".into(), json!(r.s("role")));
            o.insert("path".into(), json!(r.s("path")));
            o.insert("repoId".into(), json!(r.s("repo_id")));
        }
        out.push(json!({ "evidence": evidence, "owner": { "type": t, "id": owner_id, "label": label, "kind": kind, "status": status } }));
    }
    let symbols = ws.symbols_in(Some(repo_id), Some(path))?;
    let endpoints: Vec<_> = ws.endpoints(Some(repo_id), None)?.into_iter().filter(|e| e.occurrences.iter().any(|o| o.path == path)).collect();
    let guards: Vec<Value> = st
        .all("SELECT * FROM guards WHERE repo_id = ? AND path = ? ORDER BY start_line", &[&repo_id, &path])?
        .iter()
        .map(|g| json!({ "id": g.s("id"), "line": g.i("start_line"), "endLine": g.i("end_line"), "rejectWhen": g.s("reject_when"), "symbol": g.s("symbol") }))
        .collect();
    Ok(json!({ "annotations": out, "symbols": symbols, "endpoints": endpoints, "guards": guards }))
}

// ─── Review queue ────────────────────────────────────────────────────────

pub fn review_queue(ws: &Workspace) -> Result<Value> {
    let scores = proposal_scores(ws)?;
    let reproposed: HashSet<String> =
        ws.store.all("SELECT DISTINCT target_id FROM revisions WHERE op = 'reproposed'", &[])?.iter().map(|r| r.s("target_id")).collect();
    let mut cands: Vec<(Concept, f64, bool)> = ws
        .concepts(Some(&["candidate".to_string()]), None, None, false)?
        .into_iter()
        .map(|c| {
            let s = scores.get(&c.id).copied().unwrap_or(0.0);
            let rp = reproposed.contains(&c.id);
            (c, s, rp)
        })
        .collect();
    cands.sort_by(|a, b| {
        (b.2 as i32).cmp(&(a.2 as i32)).then_with(|| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal)).then_with(|| locale_cmp(&a.0.name, &b.0.name))
    });
    let candidates: Vec<Value> = cands.iter().map(|(c, s, rp)| spread(c, json!({ "score": num(*s), "reproposed": rp }))).collect();
    let mut relation_candidates = Vec::new();
    for r in ws.relations(None, None, Some(&["candidate".to_string()]), false)? {
        if r.type_ == "realizes" || r.type_ == "carries" {
            continue;
        }
        let from = label_node(ws, &r.from_id, Some(&r.from_kind))?;
        let to = label_node(ws, &r.to_id, Some(&r.to_kind))?;
        relation_candidates.push(spread(&r, json!({ "from": from, "to": to })));
    }
    let with_repos = |c: &Connection| spread(c, json!({ "fromRepo": repo_name(ws, &c.from_repo_id), "toRepo": repo_name(ws, &c.to_repo_id) }));
    let connection_candidates: Vec<Value> = ws.connections(None, false, false, Some(&["candidate".to_string()]))?.iter().map(with_repos).collect();
    let stale_concepts: Vec<Concept> =
        ws.concepts(Some(&["accepted".to_string()]), None, None, false)?.into_iter().filter(|c| c.freshness == "stale").collect();
    let mut stale_relations = Vec::new();
    for r in ws.relations(None, None, Some(&["accepted".to_string()]), false)? {
        if r.freshness != "stale" {
            continue;
        }
        let from = label_node(ws, &r.from_id, Some(&r.from_kind))?;
        let to = label_node(ws, &r.to_id, Some(&r.to_kind))?;
        stale_relations.push(spread(&r, json!({ "from": from, "to": to })));
    }
    let stale_connections: Vec<Value> = ws
        .store
        .all("SELECT * FROM connections WHERE detached = 0 AND status = 'accepted' AND freshness = 'stale'", &[])?
        .iter()
        .map(row_to_connection)
        .map(|c| with_repos(&c))
        .collect();
    let counts = json!({
        "candidates": candidates.len(),
        "relations": relation_candidates.len(),
        "connections": connection_candidates.len(),
        "stale": stale_concepts.len() + stale_relations.len() + stale_connections.len(),
    });
    Ok(json!({
        "candidates": candidates,
        "relationCandidates": relation_candidates,
        "connectionCandidates": connection_candidates,
        "stale": { "concepts": stale_concepts, "relations": stale_relations, "connections": stale_connections },
        "counts": counts,
    }))
}
