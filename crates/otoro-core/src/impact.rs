//! Impact analysis.
//!
//! From the implementations of a starting concept, follow
//!   - code calls and HTTP towards the callers,
//!   - events from publisher to subscribers,
//!   - manual service dependencies towards the depending side,
//!   - rules towards the use cases they guard.
//!
//! Context membership, aliases and correspondsTo never propagate impact.
//! Moving through "realizes" or a contract does not count as a hop; calls / HTTP / events /
//! dependencies do (default limit: 3). Visited nodes stop cycles; each hit keeps the
//! shortest path with evidence for every step.

use crate::db::Row;
use crate::model::{Concept, Connection, Relation, Repo};
use crate::records::{row_to_connection, row_to_relation};
use crate::util::{locale_cmp, OtoroError, Result};
use crate::workspace::Workspace;
use indexmap::{IndexMap, IndexSet};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImpactNode {
    pub key: String,
    #[serde(rename = "type")]
    pub type_: String,
    pub id: String,
    pub label: String,
    pub repo_id: Option<String>,
    pub repo_name: Option<String>,
    pub path: Option<String>,
    pub line: Option<i64>,
    pub kind: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StepEvidence {
    pub repo_id: String,
    pub commit: String,
    pub path: String,
    pub line: i64,
    pub end_line: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImpactStep {
    pub via: String,
    pub direction: String,
    pub counted: bool,
    pub basis: String,
    pub label: String,
    pub evidence: Vec<StepEvidence>,
    pub ref_id: Option<String>,
    pub from: String,
    pub to: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ConceptRef {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub status: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ImpactHit {
    pub node: ImpactNode,
    pub depth: i64,
    pub direction: String,
    pub inferred: bool,
    pub path: Vec<ImpactStep>,
    pub concepts: Vec<ConceptRef>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Warning {
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<Value>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImpactResult {
    pub start: Value,
    pub options: Value,
    pub origins: Vec<ImpactNode>,
    pub hits: Vec<ImpactHit>,
    pub nodes: IndexMap<String, ImpactNode>,
    pub stale: Value,
    pub warnings: Vec<Warning>,
    pub complete: bool,
    pub truncated: bool,
}

#[derive(Clone)]
struct Edge {
    to: String,
    step: ImpactStep, // from/to filled when traversed
}

fn step(via: &str, direction: &str, counted: bool, basis: &str, label: &str, evidence: Vec<StepEvidence>, ref_id: Option<String>) -> ImpactStep {
    ImpactStep {
        via: via.into(),
        direction: direction.into(),
        counted,
        basis: basis.into(),
        label: label.into(),
        evidence,
        ref_id,
        from: String::new(),
        to: String::new(),
    }
}

pub fn analyze_impact(ws: &Workspace, start_id: &str, max_depth: Option<i64>, include_candidates: bool) -> Result<ImpactResult> {
    let max_depth = max_depth.unwrap_or(3);
    let store = &ws.store;
    let repos: IndexMap<String, Repo> = ws.list_repos()?.into_iter().map(|r| (r.id.clone(), r)).collect();
    let ok_status = |s: &str| s == "accepted" || (include_candidates && s == "candidate");

    let start: Option<Concept> = match ws.get_concept(start_id) {
        Ok(c) => Some(c),
        Err(_) => ws.find_concept(start_id)?,
    };
    let start_symbol = if start.is_none() { ws.get_symbol(start_id)? } else { None };
    if start.is_none() && start_symbol.is_none() {
        return Err(OtoroError::new("not-found", format!("Unknown concept or symbol: {start_id}")));
    }

    let relations: Vec<Relation> = store.all("SELECT * FROM relations WHERE status IN ('accepted','candidate')", &[])?.iter().map(row_to_relation).collect();
    let connections: Vec<Connection> =
        store.all("SELECT * FROM connections WHERE detached = 0 AND status IN ('accepted','candidate')", &[])?.iter().map(row_to_connection).collect();
    let concepts: HashMap<String, Concept> = ws.all_concepts()?.into_iter().map(|c| (c.id.clone(), c)).collect();
    let symbol_row = |id: &str| -> Result<Option<Row>> {
        store.get("SELECT id, repo_id, service_id, path, qualified_name, kind, start_line, end_line, commit_sha FROM symbols WHERE id = ?", &[&id])
    };

    let mut nodes: IndexMap<String, ImpactNode> = IndexMap::new();
    let node_for = |nodes: &mut IndexMap<String, ImpactNode>, key: &str| -> Result<ImpactNode> {
        if let Some(n) = nodes.get(key) {
            return Ok(n.clone());
        }
        let (t, id) = (&key[..1], &key[2..]);
        let n = if t == "s" {
            let s = symbol_row(id)?;
            let repo = s.as_ref().and_then(|s| repos.get(&s.s("repo_id")));
            ImpactNode {
                key: key.into(),
                type_: "symbol".into(),
                id: id.into(),
                label: s.as_ref().map(|s| s.s("qualified_name")).unwrap_or_else(|| id.into()),
                repo_id: s.as_ref().map(|s| s.s("repo_id")),
                repo_name: repo.map(|r| r.name.clone()),
                path: s.as_ref().map(|s| s.s("path")),
                line: s.as_ref().map(|s| s.i("start_line")),
                kind: s.as_ref().map(|s| s.s("kind")).unwrap_or_else(|| "symbol".into()),
            }
        } else if t == "c" {
            let c = concepts.get(id);
            ImpactNode {
                key: key.into(),
                type_: "concept".into(),
                id: id.into(),
                label: c.map(|c| c.name.clone()).unwrap_or_else(|| id.into()),
                repo_id: None,
                repo_name: None,
                path: None,
                line: None,
                kind: c.map(|c| c.kind.clone()).unwrap_or_else(|| "Concept".into()),
            }
        } else {
            let svc = store.get("SELECT * FROM services WHERE id = ?", &[&id])?;
            let repo = svc.as_ref().and_then(|s| repos.get(&s.s("repo_id")));
            ImpactNode {
                key: key.into(),
                type_: "service".into(),
                id: id.into(),
                label: svc.as_ref().map(|s| s.s("name")).unwrap_or_else(|| id.into()),
                repo_id: svc.as_ref().map(|s| s.s("repo_id")),
                repo_name: repo.map(|r| r.name.clone()),
                path: None,
                line: None,
                kind: "Service".into(),
            }
        };
        nodes.insert(key.into(), n.clone());
        Ok(n)
    };

    let evidence_of = |owner_type: &str, id: &str| -> Result<Vec<StepEvidence>> {
        Ok(ws
            .evidence_for(owner_type, id)?
            .into_iter()
            .filter(|e| e.state == "valid")
            .map(|e| StepEvidence { repo_id: e.repo_id, commit: e.commit, path: e.path, line: e.start_line, end_line: e.end_line })
            .collect())
    };
    let usable = |r: &Relation| ok_status(&r.status) && r.freshness == "valid";
    let basis_of = |status: &str| if status == "accepted" { "accepted" } else { "candidate" };

    // ── Adjacency in the direction impact travels ──
    let mut adj: HashMap<String, Vec<Edge>> = HashMap::new();
    let mut add = |from: String, to: String, s: ImpactStep| adj.entry(from).or_default().push(Edge { to, step: s });
    for r in relations.iter() {
        if !usable(r) {
            continue;
        }
        let b = basis_of(&r.status);
        match r.type_.as_str() {
            "realizes" => {
                let ev = evidence_of("relation", &r.id)?;
                add(format!("c:{}", r.to_id), format!("s:{}", r.from_id), step("realizes", "internal", false, b, "realizes", ev.clone(), Some(r.id.clone())));
                add(format!("s:{}", r.from_id), format!("c:{}", r.to_id), step("realizes", "internal", false, b, "realizes", ev, Some(r.id.clone())));
            }
            "guards" => {
                add(
                    format!("c:{}", r.from_id),
                    format!("c:{}", r.to_id),
                    step("guards", "internal", false, b, "guards", evidence_of("relation", &r.id)?, Some(r.id.clone())),
                );
            }
            "dependsOn" => {
                // A depends on B: impact on B reaches A.
                add(
                    format!("v:{}", r.to_id),
                    format!("v:{}", r.from_id),
                    step("dependsOn", "dependent", true, b, r.reason.as_deref().unwrap_or("dependsOn"), vec![], Some(r.id.clone())),
                );
            }
            _ => {}
        }
    }
    for c in connections.iter() {
        if !ok_status(&c.status) || c.freshness != "valid" {
            continue;
        }
        let ev = evidence_of("connection", &c.id)?;
        let b = basis_of(&c.status);
        if c.kind == "http" {
            add(format!("s:{}", c.to_symbol_id), format!("s:{}", c.from_symbol_id), step("http", "caller", true, b, &c.contract, ev, Some(c.id.clone())));
        } else {
            add(format!("s:{}", c.from_symbol_id), format!("s:{}", c.to_symbol_id), step("event", "downstream", true, b, &c.contract, ev, Some(c.id.clone())));
        }
    }

    let edges_from = |key: &str| -> Result<Vec<Edge>> {
        let mut out: Vec<Edge> = adj.get(key).cloned().unwrap_or_default();
        if let Some(sid) = key.strip_prefix("s:") {
            for r in store.all("SELECT c.*, s.commit_sha FROM calls c JOIN symbols s ON s.id = c.from_symbol WHERE c.to_symbol = ?", &[&sid])? {
                out.push(Edge {
                    to: format!("s:{}", r.s("from_symbol")),
                    step: step(
                        "calls",
                        "caller",
                        true,
                        "fact",
                        "calls",
                        vec![StepEvidence { repo_id: r.s("repo_id"), commit: r.s("commit_sha"), path: r.s("path"), line: r.i("line"), end_line: r.i("line") }],
                        None,
                    ),
                });
            }
            if let Some(s) = symbol_row(sid)? {
                if let Some(svc) = s.truthy_s("service_id") {
                    out.push(Edge { to: format!("v:{svc}"), step: step("service", "internal", false, "fact", "service", vec![], None) });
                }
            }
        }
        Ok(out)
    };

    // ── Start set ──
    let mut start_keys: Vec<String> = Vec::new();
    let mut start_steps: HashMap<String, Vec<ImpactStep>> = HashMap::new();
    if let Some(start) = &start {
        start_keys.push(format!("c:{}", start.id));
        // Entities / events: start from the use cases that act on / emit / handle them.
        for r in relations.iter() {
            if !usable(r) {
                continue;
            }
            if r.to_id == start.id && matches!(r.type_.as_str(), "actsOn" | "emits" | "handles") {
                let k = format!("c:{}", r.from_id);
                start_keys.push(k.clone());
                let mut s = step(&r.type_, "internal", false, basis_of(&r.status), &r.type_, evidence_of("relation", &r.id)?, Some(r.id.clone()));
                s.from = format!("c:{}", start.id);
                s.to = k.clone();
                start_steps.insert(k, vec![s]);
            }
        }
    } else {
        start_keys.push(format!("s:{}", start_symbol.as_ref().unwrap().id));
    }

    // ── 0-1 BFS ──
    let mut dist: IndexMap<String, i64> = IndexMap::new();
    let mut prev: IndexMap<String, Vec<ImpactStep>> = IndexMap::new();
    let mut deque: VecDeque<String> = VecDeque::new();
    for k in start_keys.iter() {
        dist.insert(k.clone(), 0);
        prev.insert(k.clone(), start_steps.get(k).cloned().unwrap_or_default());
        deque.push_back(k.clone());
    }
    let mut truncated = false;
    while let Some(cur) = deque.pop_front() {
        let d = dist[&cur];
        for e in edges_from(&cur)? {
            let nd = d + if e.step.counted { 1 } else { 0 };
            if nd > max_depth {
                if !dist.contains_key(&e.to) {
                    truncated = true;
                }
                continue;
            }
            if let Some(&old) = dist.get(&e.to) {
                if old <= nd {
                    continue;
                }
            }
            dist.insert(e.to.clone(), nd);
            let mut path = prev[&cur].clone();
            let mut s = e.step.clone();
            s.from = cur.clone();
            s.to = e.to.clone();
            path.push(s);
            prev.insert(e.to.clone(), path);
            if e.step.counted {
                deque.push_back(e.to.clone());
            } else {
                deque.push_front(e.to.clone());
            }
        }
    }

    // ── Collect results ──
    let concepts_of_symbol = |sid: &str| -> Vec<ConceptRef> {
        relations
            .iter()
            .filter(|r| r.type_ == "realizes" && r.from_id == sid && (r.status == "accepted" || include_candidates) && r.freshness == "valid")
            .filter_map(|r| concepts.get(&r.to_id))
            .map(|c| ConceptRef { id: c.id.clone(), name: c.name.clone(), kind: c.kind.clone(), status: c.status.clone() })
            .collect()
    };
    let mut origins = Vec::new();
    let mut hits = Vec::new();
    for (key, &d) in dist.iter() {
        if key.starts_with("c:") {
            continue;
        }
        let node = node_for(&mut nodes, key)?;
        let path = prev[key].clone();
        if d == 0 {
            if key.starts_with("s:") {
                origins.push(node);
            }
            continue;
        }
        // A service is only a result when a manual dependency reached it.
        if key.starts_with("v:") && path.last().map(|s| s.via.as_str()) != Some("dependsOn") {
            continue;
        }
        let direction = path.iter().find(|s| s.counted).map(|s| s.direction.clone()).unwrap_or_else(|| "internal".into());
        let inferred = path.iter().any(|s| s.basis == "candidate");
        let concepts = if let Some(sid) = key.strip_prefix("s:") { concepts_of_symbol(sid) } else { vec![] };
        hits.push(ImpactHit { node, depth: d, direction, inferred, path, concepts });
    }
    for steps in prev.values() {
        for s in steps.iter() {
            node_for(&mut nodes, &s.from)?;
            node_for(&mut nodes, &s.to)?;
        }
    }
    hits.sort_by(|a, b| a.depth.cmp(&b.depth).then_with(|| locale_cmp(&a.direction, &b.direction)).then_with(|| locale_cmp(&a.node.label, &b.node.label)));

    // ── Stale items touching what we reached (shown separately) ──
    let reached_symbols: IndexSet<String> = dist.keys().filter_map(|k| k.strip_prefix("s:").map(String::from)).collect();
    let reached_concepts: IndexSet<String> = dist.keys().filter_map(|k| k.strip_prefix("c:").map(String::from)).collect();
    let stale_connections: Vec<Connection> = store
        .all("SELECT * FROM connections WHERE detached = 0 AND status = 'accepted' AND freshness = 'stale'", &[])?
        .iter()
        .map(row_to_connection)
        .filter(|c| reached_symbols.contains(&c.from_symbol_id) || reached_symbols.contains(&c.to_symbol_id))
        .collect();
    let stale_relations: Vec<Relation> = store
        .all("SELECT * FROM relations WHERE status = 'accepted' AND freshness = 'stale'", &[])?
        .iter()
        .map(row_to_relation)
        .filter(|r| reached_concepts.contains(&r.from_id) || reached_concepts.contains(&r.to_id) || reached_symbols.contains(&r.from_id))
        .collect();

    // ── Never claim "no impact" when the picture is incomplete ──
    let mut warnings: Vec<Warning> = Vec::new();
    let not_ready: Vec<&Repo> = repos.values().filter(|r| r.status != "ready").collect();
    if !not_ready.is_empty() {
        let list = not_ready.iter().map(|r| format!("{} ({})", r.name, r.status)).collect::<Vec<_>>().join(", ");
        warnings.push(Warning {
            code: "repos-not-ready".into(),
            message: format!("未解析・失敗・更新ありのリポジトリがあります / some repositories are not analyzed or out of date: {list}"),
            detail: Some(json!(not_ready.iter().map(|r| r.id.clone()).collect::<Vec<_>>())),
        });
    }
    let mut reached_repos: IndexSet<String> = IndexSet::new();
    for s in reached_symbols.iter() {
        if let Some(r) = symbol_row(s)? {
            let id = r.s("repo_id");
            if !id.is_empty() {
                reached_repos.insert(id);
            }
        }
    }
    for repo_id in reached_repos.iter() {
        let n = store.count("SELECT COUNT(*) AS n FROM endpoints WHERE repo_id = ? AND status IN ('unresolved','config-missing','ambiguous')", &[repo_id])?;
        if n > 0 {
            let name = repos.get(repo_id).map(|r| r.name.clone()).unwrap_or_else(|| repo_id.clone());
            warnings.push(Warning {
                code: "unresolved".into(),
                message: format!("{name} に未解決・設定不足・曖昧な通信が {n} 件あります / {n} unresolved, unconfigured or ambiguous contract(s)"),
                detail: Some(json!({ "repoId": repo_id, "count": n })),
            });
        }
    }
    if !stale_connections.is_empty() || !stale_relations.is_empty() {
        let n = stale_connections.len() + stale_relations.len();
        warnings.push(Warning {
            code: "stale".into(),
            message: format!("要再確認の関係が {n} 件あり、通常の経路から除外しています / {n} stale link(s) excluded from paths"),
            detail: None,
        });
    }
    if truncated {
        warnings.push(Warning {
            code: "depth-limit".into(),
            message: format!("深さ {max_depth} で打ち切りました / stopped at depth {max_depth}"),
            detail: None,
        });
    }
    if origins.is_empty() && start.is_some() {
        warnings.push(Warning {
            code: "no-implementation".into(),
            message: "承認済みの実装が紐付いていません / no accepted implementation is linked to this concept".into(),
            detail: None,
        });
    }
    let pending = !include_candidates
        && connections.iter().any(|c| c.status == "candidate" && (reached_symbols.contains(&c.from_symbol_id) || reached_symbols.contains(&c.to_symbol_id)));
    if pending {
        warnings.push(Warning {
            code: "candidates-excluded".into(),
            message: "未承認の接続候補を除外しています / unreviewed connection candidates are excluded".into(),
            detail: None,
        });
    }

    let start_v = match (&start, &start_symbol) {
        (Some(s), _) => json!({ "id": s.id, "name": s.name, "kind": s.kind }),
        (None, Some(s)) => json!({ "id": s.id, "name": s.qualified_name, "kind": "Symbol" }),
        _ => Value::Null,
    };
    let complete = warnings.iter().all(|w| w.code == "candidates-excluded");
    Ok(ImpactResult {
        start: start_v,
        options: json!({ "maxDepth": max_depth, "includeCandidates": include_candidates }),
        origins,
        hits,
        nodes,
        stale: json!({ "connections": stale_connections, "relations": stale_relations }),
        warnings,
        complete,
        truncated,
    })
}
