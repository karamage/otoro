//! The JSON API. Every route mirrors a Workspace method or read model.

use crate::{lock, App};
use axum::body::Bytes;
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use otoro_core::exporter::export_ontology;
use otoro_core::impact::analyze_impact;
use otoro_core::model::{relation_rules_json, CONCEPT_KINDS};
use otoro_core::proposals::Locale;
use otoro_core::search::SearchOptions;
use otoro_core::util::{OtoroError, Result};
use otoro_core::views::{code_annotations, concept_detail, connection_detail, domain_model, relation_detail, repo_map, review_queue, symbol_detail};
use otoro_core::workspace::{AddRepoOptions, ConceptInput, ConceptPatch, EvidenceInput, RelationInput, RepoPatch, ServiceInput, ServicePatch, SourceResult};
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;

fn ok<T: Serialize>(v: T) -> Result<Response> {
    let body = serde_json::to_string(&v).map_err(|e| OtoroError::new("internal", e.to_string()))?;
    let mut res = (StatusCode::OK, body).into_response();
    res.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json; charset=utf-8"));
    res.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(res)
}

pub(crate) fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let hex = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push(h * 16 + l);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// URLSearchParams semantics: first value wins, "+" is a space.
fn parse_query(q: &str) -> HashMap<String, String> {
    let mut m = HashMap::new();
    for pair in q.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let k = percent_decode(&k.replace('+', " "));
        let v = percent_decode(&v.replace('+', " "));
        m.entry(k).or_insert(v);
    }
    m
}

fn from<T: DeserializeOwned>(v: &Value) -> Result<T> {
    serde_json::from_value(v.clone()).map_err(|e| OtoroError::new("bad-request", format!("Invalid request body: {e}")))
}

fn s(v: &Value, key: &str) -> Option<String> {
    match v.get(key) {
        Some(Value::String(x)) => Some(x.clone()),
        Some(Value::Null) | None => None,
        Some(other) => Some(other.to_string()),
    }
}

/// `body.key || undefined`
fn truthy(v: &Value, key: &str) -> Option<String> {
    s(v, key).filter(|x| !x.is_empty())
}

fn rev(v: &Value) -> Option<i64> {
    v.get("revision").and_then(|r| r.as_i64())
}

fn list(q: &HashMap<String, String>, key: &str) -> Option<Vec<String>> {
    q.get(key).map(|v| v.split(',').map(String::from).collect())
}

pub(crate) fn dispatch(app: &Arc<App>, method: &Method, rest: &str, query: &str, body: &Bytes, _headers: &HeaderMap) -> Result<Response> {
    let q = parse_query(query);
    let body: Value = if *method == Method::GET || body.is_empty() {
        json!({})
    } else {
        serde_json::from_slice(body).map_err(|_| OtoroError::new("bad-json", "Invalid JSON body"))?
    };
    let segs: Vec<String> = rest.split('/').map(percent_decode).collect();
    let segs: Vec<&str> = segs.iter().map(|s| s.as_str()).collect();
    let m = method.as_str();
    // Route parameters are never empty: "/api/symbols/" has no route, as in the TS server.
    if segs.iter().any(|s| s.is_empty()) {
        return Err(OtoroError::new("not-found", format!("No route for {m} /api/{rest}")));
    }
    if m == "POST" && segs.as_slice() == ["analyze"] {
        let ids: Vec<String> = body.get("repoIds").and_then(|v| from(v).ok()).unwrap_or_default();
        let full = body.get("full").map(|f| f.as_bool().unwrap_or(!f.is_null())).unwrap_or(false);
        app.start_analysis(ids, full)?;
        return ok(json!({ "started": true }));
    }
    let ws = app.ws();
    let ws = &*ws;

    match (m, segs.as_slice()) {
        // ── Workspace ──
        ("GET", ["info"]) => {
            let mut info = serde_json::to_value(ws.info()?).unwrap_or(Value::Null);
            info["schema"] =
                json!({ "conceptKinds": CONCEPT_KINDS, "relationTypes": otoro_core::model::ontology_relation_types(), "relationRules": relation_rules_json() });
            ok(info)
        }
        ("PATCH", ["workspace"]) => {
            if let Some(n) = truthy(&body, "name") {
                ws.set_name(&n)?;
            }
            if let Some(l) = s(&body, "locale").as_deref().and_then(Locale::parse) {
                ws.set_locale(l)?;
            }
            ok(ws.info()?)
        }
        ("GET", ["history", "recent"]) => ok(ws.recent_history(q.get("limit").and_then(|l| l.parse().ok()).unwrap_or(50))?),
        ("GET", ["history"]) => ok(ws.history(q.get("type").map(|s| s.as_str()).unwrap_or("null"), q.get("id").map(|s| s.as_str()).unwrap_or("null"))?),

        // ── Repositories & services ──
        ("GET", ["repos"]) => {
            let mut out = Vec::new();
            for r in ws.list_repos()? {
                let services = ws.list_services(Some(&r.id))?;
                out.push(otoro_core::views::spread(&r, json!({ "services": services })));
            }
            ok(out)
        }
        ("POST", ["repos"]) => {
            let opts = AddRepoOptions {
                path: s(&body, "path").unwrap_or_else(|| "undefined".into()),
                name: truthy(&body, "name"),
                ref_: truthy(&body, "ref"),
                include: body.get("include").and_then(|v| from(v).ok()),
                exclude: body.get("exclude").and_then(|v| from(v).ok()),
                hosts: body.get("hosts").and_then(|v| from(v).ok()),
                bus: truthy(&body, "bus"),
            };
            ok(ws.add_repo(&opts)?)
        }
        ("POST", ["repos", "check-updates"]) => ok(ws.check_updates()?),
        ("PATCH", ["repos", id]) => ok(ws.update_repo(id, &from::<RepoPatch>(&body)?)?),
        ("GET", ["repos", id, "removal-impact"]) => ok(ws.removal_impact(id)?),
        ("DELETE", ["repos", id]) => {
            ws.remove_repo(id)?;
            ok(json!({ "ok": true }))
        }
        ("POST", ["repos", id, "relocate"]) => ok(ws.relocate_repo(id, &s(&body, "path").unwrap_or_default())?),
        ("GET", ["repos", id, "snapshots"]) => ok(ws.snapshots(id, 20)?),
        ("GET", ["repos", id, "files"]) => ok(ws.files_json(id)?),
        ("GET", ["repos", id, "excluded"]) => ok(ws.excluded_files(id)?),
        ("POST", ["repos", id, "services"]) => ok(ws.add_service(id, &from::<ServiceInput>(&body)?)?),
        ("PATCH", ["services", id]) => ok(ws.update_service(id, &from::<ServicePatch>(&body)?)?),
        ("DELETE", ["services", id]) => {
            ws.remove_service(id)?;
            ok(json!({ "ok": true }))
        }

        // ── Analysis ──
        ("POST", ["analyze", "cancel"]) => {
            ws.cancel_analysis();
            ok(json!({ "ok": true }))
        }
        ("GET", ["analysis"]) => ok(lock(&app.analysis).clone()),

        // ── Views ──
        ("GET", ["search"]) => {
            let opts = SearchOptions {
                limit: Some(q.get("limit").and_then(|l| l.parse().ok()).unwrap_or(40)),
                types: q.get("types").filter(|t| !t.is_empty()).map(|t| t.split(',').map(String::from).collect()),
                repo_ids: q.get("repos").filter(|t| !t.is_empty()).map(|t| t.split(',').map(String::from).collect()).unwrap_or_default(),
            };
            let hits = app.search().search(ws, q.get("q").map(|s| s.as_str()).unwrap_or(""), &opts)?;
            ok(hits)
        }
        ("GET", ["map"]) => {
            let repos: Vec<String> = q.get("repos").map(|r| r.split(',').filter(|x| !x.is_empty()).map(String::from).collect()).unwrap_or_default();
            ok(repo_map(ws, None, &repos)?)
        }
        ("GET", ["model"]) => ok(domain_model(ws, Some(q.get("candidates").map(|c| c.as_str()) != Some("0")))?),
        ("GET", ["review"]) => ok(review_queue(ws)?),
        ("GET", ["unresolved"]) => ok(ws.unresolved(q.get("repo").map(|s| s.as_str()))?),
        ("GET", ["impact"]) => {
            let depth = q.get("depth").and_then(|d| d.parse().ok()).unwrap_or(3);
            ok(analyze_impact(ws, q.get("start").map(|s| s.as_str()).unwrap_or("null"), Some(depth), q.get("candidates").map(|c| c.as_str()) == Some("1"))?)
        }
        ("GET", ["symbols", id]) => ok(symbol_detail(ws, id)?),
        ("GET", ["code"]) => code(ws, &q),

        // ── Ontology ──
        ("GET", ["concepts"]) => {
            ok(ws.concepts(list(&q, "status").as_deref(), list(&q, "kind").as_deref(), None, q.get("rejected").map(|r| r.as_str()) == Some("1"))?)
        }
        ("POST", ["concepts"]) => ok(ws.create_concept(&from::<ConceptInput>(&body)?)?),
        ("GET", ["concepts", id]) => ok(concept_detail(ws, id)?),
        ("PATCH", ["concepts", id]) => ok(ws.update_concept(id, &patch(&body)?, rev(&body))?),
        ("POST", ["concepts", id, "accept"]) => ok(ws.accept_concept(id, &patch(&body)?, rev(&body))?),
        ("POST", ["concepts", id, "reject"]) => ok(ws.reject_concept(id, s(&body, "reason"), rev(&body))?),
        ("POST", ["concepts", id, "merge"]) => ok(ws.merge_concept(id, &s(&body, "into").unwrap_or_else(|| "undefined".into()), s(&body, "reason"))?),
        ("DELETE", ["concepts", id]) => {
            ws.delete_concept(id, None)?;
            ok(json!({ "ok": true }))
        }
        ("GET", ["relations"]) => ok(ws.relations(q.get("node").map(|s| s.as_str()), None, None, false)?),
        ("POST", ["relations"]) => ok(ws.create_relation(&from::<RelationInput>(&body)?)?),
        ("GET", ["relations", id]) => ok(relation_detail(ws, id)?),
        ("POST", ["relations", id, "accept"]) => {
            let accept_endpoints = body.get("acceptEndpoints").map(|v| v.as_bool().unwrap_or(!v.is_null())).unwrap_or(false);
            ok(ws.accept_relation(id, accept_endpoints, s(&body, "reason"), rev(&body))?)
        }
        ("POST", ["relations", id, "reject"]) => ok(ws.reject_relation(id, s(&body, "reason"), rev(&body))?),
        ("GET", ["connections"]) => ok(ws.connections(q.get("repo").map(|s| s.as_str()), false, false, None)?),
        ("GET", ["connections", id]) => ok(connection_detail(ws, id)?),
        ("POST", ["connections", id, "accept"]) => ok(ws.accept_connection(id, s(&body, "reason"), rev(&body))?),
        ("POST", ["connections", id, "reject"]) => ok(ws.reject_connection(id, s(&body, "reason"), rev(&body))?),
        ("POST", ["stale", "resolve"]) => {
            ws.resolve_stale(
                &s(&body, "ownerType").unwrap_or_default(),
                &s(&body, "ownerId").unwrap_or_default(),
                &s(&body, "mode").unwrap_or_default(),
                s(&body, "reason"),
            )?;
            ok(json!({ "ok": true }))
        }
        ("POST", ["evidence"]) => {
            let id = ws.add_evidence(&s(&body, "ownerType").unwrap_or_default(), &s(&body, "ownerId").unwrap_or_default(), &from::<EvidenceInput>(&body)?)?;
            ok(json!({ "id": id }))
        }

        // ── Export & backup ──
        ("GET", ["export"]) => {
            let data = export_ontology(ws, q.get("candidates").map(|c| c.as_str()) == Some("1"))?;
            let mut res = ok(data)?;
            res.headers_mut().insert(header::CONTENT_DISPOSITION, HeaderValue::from_static("attachment; filename=\"otoro-ontology.json\""));
            Ok(res)
        }
        ("GET", ["backup"]) => {
            let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
            let file = std::env::temp_dir().join(format!("otoro-backup-{}-{stamp}.db", std::process::id()));
            ws.backup(&file.to_string_lossy())?;
            let bytes = std::fs::read(&file);
            let _ = std::fs::remove_file(&file);
            let bytes = bytes?;
            let mut res = (StatusCode::OK, bytes).into_response();
            let h = res.headers_mut();
            h.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/vnd.sqlite3"));
            h.insert(header::CONTENT_DISPOSITION, HeaderValue::from_static("attachment; filename=\"otoro-backup.db\""));
            Ok(res)
        }

        _ => Err(OtoroError::new("not-found", format!("No route for {m} /api/{rest}"))),
    }
}

fn patch(body: &Value) -> Result<ConceptPatch> {
    match body.get("patch") {
        Some(p) if !p.is_null() => from(p),
        _ => Ok(ConceptPatch::default()),
    }
}

fn code(ws: &otoro_core::workspace::Workspace, q: &HashMap<String, String>) -> Result<Response> {
    let repo_id = q.get("repo").cloned().unwrap_or_else(|| "null".into());
    let path = q.get("path").cloned().unwrap_or_else(|| "null".into());
    let repo = ws.get_repo(&repo_id)?;
    let commit = q.get("commit").filter(|c| !c.is_empty()).cloned().or_else(|| repo.published_commit.clone()).unwrap_or_default();
    let src = if commit.is_empty() { SourceResult::Err { ok: false, reason: "not-analyzed".into() } } else { ws.read_source(&repo_id, &commit, &path)? };
    let is_published = Some(&commit) == repo.published_commit.as_ref();
    let mut out = json!({ "repoId": repo_id, "repoName": repo.name, "path": path, "commit": commit, "isPublished": is_published });
    let merge = |out: &mut Value, v: Value| {
        if let (Value::Object(o), Value::Object(e)) = (out, v) {
            for (k, x) in e {
                o.insert(k, x);
            }
        }
    };
    merge(&mut out, serde_json::to_value(&src).unwrap_or(Value::Null));
    let ann = code_annotations(ws, &repo_id, &path)?;
    if is_published {
        merge(&mut out, ann);
    } else {
        let annotations: Vec<Value> =
            ann["annotations"].as_array().cloned().unwrap_or_default().into_iter().filter(|a| a["evidence"]["commit"] == commit.as_str()).collect();
        merge(&mut out, json!({ "annotations": annotations, "symbols": [], "endpoints": [], "guards": [] }));
    }
    ok(out)
}
