//! MCP server (stdio): lets coding agents ask the workspace what a business term means,
//! which rules guard a function, and what a change reaches — with file:line evidence.
//! Agents may only *propose* knowledge; proposals land as candidates for human review.
//!
//! The transport is newline-delimited JSON-RPC 2.0 on stdin/stdout. stdout belongs to the
//! protocol; diagnostics go to stderr.

use otoro_core::impact::analyze_impact;
use otoro_core::model::{ontology_relation_types, Evidence, CONCEPT_KINDS};
use otoro_core::search::{SearchIndex, SearchOptions};
use otoro_core::util::{OtoroError, Result};
use otoro_core::views::{code_annotations, concept_detail, repo_map, review_queue};
use otoro_core::workspace::{ConceptInput, RelationInput, Workspace};
use serde_json::{json, Value};
use std::io::{BufRead, Write};

const PROTOCOL_VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

fn text(v: Value) -> Value {
    let t = match v {
        Value::String(s) => s,
        other => serde_json::to_string_pretty(&other).unwrap_or_default(),
    };
    json!({ "content": [{ "type": "text", "text": t }] })
}

fn fail(message: &str) -> Value {
    json!({ "content": [{ "type": "text", "text": message }], "isError": true })
}

fn tools() -> Value {
    let kinds: Vec<&str> = CONCEPT_KINDS.to_vec();
    let rel_types = ontology_relation_types();
    json!([
        {
            "name": "search_domain",
            "description": "Search business terms (Japanese or English), aliases, code symbols, HTTP paths and event topics across all registered repositories.",
            "inputSchema": { "type": "object", "properties": {
                "query": { "type": "string", "description": "e.g. 注文確定, confirmOrder, /orders/confirm, orders.confirmed.v1" },
                "limit": { "type": "integer", "minimum": 1, "maximum": 50 }
            }, "required": ["query"] }
        },
        {
            "name": "get_concept",
            "description": "Explain a business concept: definition, aliases, context, the rules that guard it, related events/entities, implementing code and evidence (file:line@commit). Accepts a name, alias or id.",
            "inputSchema": { "type": "object", "properties": { "term": { "type": "string" } }, "required": ["term"] }
        },
        {
            "name": "code_context",
            "description": "Before editing code: list the business concepts, rules and cross-repository contracts attached to a file (optionally a line) of a registered repository.",
            "inputSchema": { "type": "object", "properties": {
                "repo": { "type": "string", "description": "repository name or id" },
                "path": { "type": "string", "description": "path relative to the repository root" },
                "line": { "type": "integer" }
            }, "required": ["repo", "path"] }
        },
        {
            "name": "impact",
            "description": "Trace what changing a business concept reaches: callers (code calls and HTTP), event subscribers and dependent services, each with the shortest path and evidence. Warns instead of claiming 'no impact' when the picture is incomplete.",
            "inputSchema": { "type": "object", "properties": {
                "term": { "type": "string" },
                "depth": { "type": "integer", "minimum": 1, "maximum": 8 },
                "includeCandidates": { "type": "boolean" }
            }, "required": ["term"] }
        },
        {
            "name": "list_rules",
            "description": "List business rules (accepted by default) with the condition they come from and where it lives.",
            "inputSchema": { "type": "object", "properties": {
                "context": { "type": "string", "description": "context name to filter by" },
                "includeCandidates": { "type": "boolean" }
            } }
        },
        {
            "name": "repository_map",
            "description": "Which registered repositories talk to which, over HTTP and events, with contract names and review status.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "review_queue",
            "description": "What is waiting for a human decision: concept candidates, connection candidates and items that need re-review after code changed.",
            "inputSchema": { "type": "object", "properties": { "limit": { "type": "integer", "minimum": 1, "maximum": 200 } } }
        },
        {
            "name": "propose_concept",
            "description": "Propose a business concept (term, definition, aliases). It is stored as an unreviewed CANDIDATE that a person must accept in the Otoro IDE; it never becomes accepted knowledge by itself.",
            "inputSchema": { "type": "object", "properties": {
                "kind": { "type": "string", "enum": kinds },
                "name": { "type": "string", "minLength": 1 },
                "definition": { "type": "string" },
                "aliases": { "type": "array", "items": { "type": "string" } },
                "context": { "type": "string", "description": "name of an existing Context" },
                "rationale": { "type": "string", "description": "why you propose this; shown to the reviewer" }
            }, "required": ["kind", "name", "rationale"] },
            "annotations": { "destructiveHint": false, "idempotentHint": false }
        },
        {
            "name": "propose_relation",
            "description": "Propose a relation between two concepts (e.g. a BusinessRule guards a UseCase). Stored as a CANDIDATE for human review. Type constraints are enforced.",
            "inputSchema": { "type": "object", "properties": {
                "from": { "type": "string" },
                "type": { "type": "string", "enum": rel_types },
                "to": { "type": "string" },
                "reason": { "type": "string" }
            }, "required": ["from", "type", "to", "reason"] }
        }
    ])
}

/// Check arguments against a tool's input schema: required keys, types, ranges and enums.
fn validate(schema: &Value, args: &Value) -> std::result::Result<(), String> {
    let Some(obj) = args.as_object() else { return Err("arguments must be an object".into()) };
    for r in schema["required"].as_array().into_iter().flatten() {
        let k = r.as_str().unwrap_or("");
        if !obj.contains_key(k) || obj[k].is_null() {
            return Err(format!("{k}: required"));
        }
    }
    for (k, spec) in schema["properties"].as_object().into_iter().flatten() {
        let Some(v) = obj.get(k).filter(|v| !v.is_null()) else { continue };
        let ok = match spec["type"].as_str() {
            Some("string") => v.as_str().map(|s| s.chars().count() as u64 >= spec["minLength"].as_u64().unwrap_or(0)).unwrap_or(false),
            Some("integer") => {
                v.as_i64().map(|n| n >= spec["minimum"].as_i64().unwrap_or(i64::MIN) && n <= spec["maximum"].as_i64().unwrap_or(i64::MAX)).unwrap_or(false)
            }
            Some("boolean") => v.is_boolean(),
            Some("array") => v.as_array().map(|a| a.iter().all(|x| x.is_string())).unwrap_or(false),
            _ => true,
        };
        if !ok {
            return Err(format!("{k}: invalid value"));
        }
        if let Some(allowed) = spec["enum"].as_array() {
            if !allowed.contains(v) {
                return Err(format!("{k}: must be one of {}", allowed.iter().filter_map(|a| a.as_str()).collect::<Vec<_>>().join(", ")));
            }
        }
    }
    Ok(())
}

fn loc(ws: &Workspace, e: &Evidence) -> String {
    let repo = ws.get_repo(&e.repo_id).map(|r| r.name).unwrap_or_else(|_| e.repo_id.clone());
    let range = if e.end_line != e.start_line { format!("{}-{}", e.start_line, e.end_line) } else { e.start_line.to_string() };
    format!("{repo}/{}:{range}@{}", e.path, &e.commit[..e.commit.len().min(10)])
}

fn str_arg<'a>(a: &'a Value, k: &str) -> Option<&'a str> {
    a.get(k).and_then(|v| v.as_str())
}

/// Run one tool against a freshly opened workspace.
pub fn call_tool(ws_dir: &str, name: &str, args: &Value) -> Value {
    let list = tools();
    let Some(tool) = list.as_array().unwrap().iter().find(|t| t["name"] == name) else {
        return fail(&format!("Unknown tool: {name}"));
    };
    if let Err(e) = validate(&tool["inputSchema"], args) {
        return fail(&format!("Invalid arguments for {name}: {e}"));
    }
    let ws = match Workspace::open(ws_dir, false) {
        Ok(ws) => ws,
        Err(e) => return fail(&e.message),
    };
    match run_tool(&ws, name, args) {
        Ok(v) => v,
        Err(e) => fail(&e.message),
    }
}

fn run_tool(ws: &Workspace, name: &str, a: &Value) -> Result<Value> {
    Ok(match name {
        "search_domain" => {
            let limit = a.get("limit").and_then(|l| l.as_u64()).unwrap_or(15) as usize;
            let hits = SearchIndex::default().search(ws, str_arg(a, "query").unwrap_or(""), &SearchOptions { limit: Some(limit), ..Default::default() })?;
            text(Value::Array(
                hits.iter()
                    .map(|h| {
                        let place = match &h.path {
                            Some(p) => json!(format!(
                                "{}/{p}:{}",
                                h.repo_name.clone().unwrap_or_else(|| "null".into()),
                                h.line.map(|l| l.to_string()).unwrap_or_else(|| "null".into())
                            )),
                            None => json!(h.repo_name),
                        };
                        json!({ "type": h.type_, "id": h.id, "name": h.title, "kind": h.kind, "status": h.status, "context": h.context, "where": place })
                    })
                    .collect(),
            ))
        }
        "get_concept" => {
            let term = str_arg(a, "term").unwrap_or("");
            let Some(c) = ws.find_concept(term)? else { return Ok(fail(&format!("No concept named \"{term}\". Try search_domain first."))) };
            let d = concept_detail(ws, &c.id)?;
            let relations: Vec<Value> = d["relations"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|r| r["status"] != "rejected")
                .map(|r| {
                    json!({
                        "direction": if r["outgoing"] == true { "out" } else { "in" },
                        "type": r["type"], "other": r["other"]["label"], "otherKind": r["other"]["kind"], "where": r["other"]["sublabel"],
                        "status": r["status"], "needsReview": r["freshness"] == "stale",
                    })
                })
                .collect();
            let evidence: Vec<Value> = ws
                .evidence_for("concept", &c.id)?
                .iter()
                .map(|e| json!({ "at": loc(ws, e), "method": e.method, "note": e.note, "stale": e.state == "stale" }))
                .collect();
            let context = d["context"].get("name").cloned().unwrap_or(Value::Null);
            text(json!({
                "id": c.id, "kind": c.kind, "name": c.name, "status": c.status, "needsReview": c.freshness == "stale",
                "context": context, "definition": c.definition, "aliases": c.aliases, "relations": relations, "evidence": evidence,
            }))
        }
        "code_context" => {
            let r = ws.find_repo(str_arg(a, "repo").unwrap_or(""))?;
            let path = str_arg(a, "path").unwrap_or("");
            let line = a.get("line").and_then(|l| l.as_i64());
            let ann = code_annotations(ws, &r.id, path)?;
            let within = |s: i64, e: i64| line.map(|l| s <= l && e >= l).unwrap_or(true);
            let attached: Vec<Value> = ann["annotations"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|x| within(x["evidence"]["startLine"].as_i64().unwrap_or(0), x["evidence"]["endLine"].as_i64().unwrap_or(0)))
                .map(|x| json!({ "lines": format!("{}-{}", x["evidence"]["startLine"], x["evidence"]["endLine"]), "type": x["owner"]["type"], "name": x["owner"]["label"], "kind": x["owner"]["kind"], "status": x["owner"]["status"] }))
                .collect();
            let guards: Vec<Value> = ann["guards"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|g| within(g["line"].as_i64().unwrap_or(0), g["endLine"].as_i64().unwrap_or(0)))
                .cloned()
                .collect();
            let contracts: Vec<Value> = ann["endpoints"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|e| json!({ "kind": e["kind"], "key": e["key"], "status": e["status"], "reason": e["reason"] }))
                .collect();
            text(json!({ "repository": r.name, "path": path, "attached": attached, "guards": guards, "contracts": contracts }))
        }
        "impact" => {
            let r = analyze_impact(
                ws,
                str_arg(a, "term").unwrap_or(""),
                Some(a.get("depth").and_then(|d| d.as_i64()).unwrap_or(3)),
                a.get("includeCandidates").and_then(|b| b.as_bool()).unwrap_or(false),
            )?;
            let implemented_by: Vec<String> = r
                .origins
                .iter()
                .map(|o| {
                    format!(
                        "{}/{}:{} {}",
                        o.repo_name.clone().unwrap_or_else(|| "null".into()),
                        o.path.clone().unwrap_or_else(|| "null".into()),
                        o.line.map(|l| l.to_string()).unwrap_or_else(|| "null".into()),
                        o.label
                    )
                })
                .collect();
            let reaches: Vec<Value> = r
                .hits
                .iter()
                .map(|h| {
                    let via: Vec<String> = h
                        .path
                        .iter()
                        .filter(|s| s.counted)
                        .map(|s| {
                            format!("{} {} [{}]", s.via, s.label, s.evidence.iter().map(|e| format!("{}:{}", e.path, e.line)).collect::<Vec<_>>().join(" ⇄ "))
                        })
                        .collect();
                    json!({
                        "target": format!("{}:{}", h.node.repo_name.clone().unwrap_or_default(), h.node.label),
                        "concepts": h.concepts.iter().map(|c| c.name.clone()).collect::<Vec<_>>(),
                        "direction": h.direction, "depth": h.depth, "inferred": h.inferred, "via": via,
                    })
                })
                .collect();
            let mut excluded: Vec<String> = Vec::new();
            for c in r.stale["connections"].as_array().into_iter().flatten() {
                excluded.push(format!(
                    "{} {} ({} → {})",
                    c["kind"].as_str().unwrap_or(""),
                    c["contract"].as_str().unwrap_or(""),
                    c["fromSymbol"].as_str().unwrap_or(""),
                    c["toSymbol"].as_str().unwrap_or("")
                ));
            }
            for x in r.stale["relations"].as_array().into_iter().flatten() {
                excluded.push(format!("{} {} → {}", x["type"].as_str().unwrap_or(""), x["fromId"].as_str().unwrap_or(""), x["toId"].as_str().unwrap_or("")));
            }
            text(json!({
                "start": r.start, "implementedBy": implemented_by, "reaches": reaches, "excludedNeedsReview": excluded,
                "warnings": r.warnings.iter().map(|w| w.message.clone()).collect::<Vec<_>>(), "complete": r.complete,
            }))
        }
        "list_rules" => {
            let ctx = match str_arg(a, "context").filter(|c| !c.is_empty()) {
                Some(c) => ws.find_concept(c)?,
                None => None,
            };
            let statuses: Vec<String> = if a.get("includeCandidates").and_then(|b| b.as_bool()).unwrap_or(false) {
                vec!["accepted".into(), "candidate".into()]
            } else {
                vec!["accepted".into()]
            };
            let mut out = Vec::new();
            for r in ws.concepts(Some(&statuses), Some(&["BusinessRule".to_string()]), None, false)? {
                if let Some(c) = &ctx {
                    if r.context_id.as_deref() != Some(c.id.as_str()) {
                        continue;
                    }
                }
                let mut guards = Vec::new();
                for g in ws.relations(Some(&r.id), Some("guards"), None, false)? {
                    guards.push(ws.get_concept(&g.to_id)?.name);
                }
                let evidence: Vec<Value> = ws.evidence_for("concept", &r.id)?.iter().map(|e| json!({ "at": loc(ws, e), "condition": e.note })).collect();
                out.push(json!({ "name": r.name, "definition": r.definition, "status": r.status, "needsReview": r.freshness == "stale", "guards": guards, "evidence": evidence }));
            }
            text(Value::Array(out))
        }
        "repository_map" => {
            let m = repo_map(ws, None, &[])?;
            let repos = m["repos"].as_array().cloned().unwrap_or_default();
            let name = |id: &Value| -> Value { repos.iter().find(|r| r["id"] == *id).map(|r| r["name"].clone()).unwrap_or_else(|| id.clone()) };
            let repositories: Vec<Value> = repos
                .iter()
                .map(|r| {
                    let svcs = r["services"].as_array().cloned().unwrap_or_default();
                    let hosts: Vec<Value> = svcs.iter().flat_map(|s| s["hosts"].as_array().cloned().unwrap_or_default()).collect();
                    let bus: Vec<Value> = svcs.iter().map(|s| s["bus"].clone()).filter(|b| b.as_str().map(|x| !x.is_empty()).unwrap_or(false)).collect();
                    json!({ "name": r["name"], "status": r["status"], "commit": r["publishedCommit"], "hosts": hosts, "bus": bus })
                })
                .collect();
            let links: Vec<Value> = m["edges"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|e| {
                    let contracts: Vec<String> = e["connections"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|c| {
                            let state = if c["freshness"] == "stale" { "needs review".to_string() } else { c["status"].as_str().unwrap_or("").to_string() };
                            format!("{} {} {} → {} [{state}]", c["kind"].as_str().unwrap_or(""), c["contract"].as_str().unwrap_or(""), c["fromSymbol"].as_str().unwrap_or(""), c["toSymbol"].as_str().unwrap_or(""))
                        })
                        .collect();
                    json!({ "from": name(&e["from"]), "to": name(&e["to"]), "http": e["http"], "events": e["event"], "manual": e["manual"], "contracts": contracts })
                })
                .collect();
            let shared: Vec<Value> = m["shared"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|s| json!({ "between": [name(&s["a"]), name(&s["b"])], "concepts": s["concepts"].as_array().into_iter().flatten().map(|c| c["name"].clone()).collect::<Vec<_>>() }))
                .collect();
            text(json!({ "repositories": repositories, "links": links, "sharedConcepts": shared }))
        }
        "review_queue" => {
            let q = review_queue(ws)?;
            let limit = a.get("limit").and_then(|l| l.as_u64()).unwrap_or(30) as usize;
            let st = |v: &Value, k: &str| v[k].as_str().unwrap_or("").to_string();
            let mut needs: Vec<String> = Vec::new();
            for c in q["stale"]["connections"].as_array().into_iter().flatten() {
                needs.push(format!("connection {}: {}", st(c, "contract"), c["staleReason"].as_str().unwrap_or("null")));
            }
            for c in q["stale"]["concepts"].as_array().into_iter().flatten() {
                needs.push(format!("{} {}", st(c, "kind"), st(c, "name")));
            }
            for r in q["stale"]["relations"].as_array().into_iter().flatten() {
                needs.push(format!("{} {} {}", st(&r["from"], "label"), st(r, "type"), st(&r["to"], "label")));
            }
            let candidates: Vec<Value> = q["candidates"]
                .as_array()
                .into_iter()
                .flatten()
                .take(limit)
                .map(|c| json!({ "id": c["id"], "kind": c["kind"], "name": c["name"], "score": c["score"], "reason": c["proposalReason"] }))
                .collect();
            let connections: Vec<String> = q["connectionCandidates"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|c| {
                    format!(
                        "{} {}: {}:{} → {}:{}",
                        st(c, "kind"),
                        st(c, "contract"),
                        st(c, "fromRepo"),
                        st(c, "fromSymbol"),
                        st(c, "toRepo"),
                        st(c, "toSymbol")
                    )
                })
                .collect();
            text(json!({ "counts": q["counts"], "needsReview": needs, "candidates": candidates, "connections": connections }))
        }
        "propose_concept" => {
            let ctx = match str_arg(a, "context").filter(|c| !c.is_empty()) {
                Some(c) => ws.find_concept(c)?,
                None => None,
            };
            let input = ConceptInput {
                kind: str_arg(a, "kind").unwrap_or("").into(),
                name: str_arg(a, "name").unwrap_or("").into(),
                definition: str_arg(a, "definition").map(String::from),
                aliases: a.get("aliases").and_then(|v| serde_json::from_value(v.clone()).ok()),
                context_id: ctx.filter(|c| c.kind == "Context").map(|c| c.id),
                status: Some("candidate".into()),
                reason: Some(format!("proposed by an agent via MCP: {}", str_arg(a, "rationale").unwrap_or(""))),
            };
            let c = ws.create_concept(&input)?;
            text(json!({ "id": c.concept.id, "status": c.concept.status, "note": "Stored as a candidate. A person reviews it in the Otoro IDE." }))
        }
        "propose_relation" => {
            let (from, to) = (str_arg(a, "from").unwrap_or(""), str_arg(a, "to").unwrap_or(""));
            let (Some(x), Some(y)) = (ws.find_concept(from)?, ws.find_concept(to)?) else {
                let missing = if ws.find_concept(from)?.is_none() { from } else { to };
                return Ok(fail(&format!("Unknown concept: {missing}")));
            };
            let input = RelationInput {
                from_id: x.id,
                type_: str_arg(a, "type").unwrap_or("").into(),
                to_id: y.id,
                reason: Some(format!("proposed by an agent via MCP: {}", str_arg(a, "reason").unwrap_or(""))),
                status: Some("candidate".into()),
                accept_endpoints: false,
            };
            match ws.create_relation(&input) {
                Ok(r) => text(json!({ "id": r.id, "status": r.status })),
                Err(e) => fail(&e.message),
            }
        }
        _ => return Err(OtoroError::new("unknown-tool", format!("Unknown tool: {name}"))),
    })
}

/// Answer one JSON-RPC message; `None` for notifications.
pub fn handle_message(ws_dir: &str, msg: &Value) -> Option<Value> {
    let id = msg.get("id").cloned();
    let method = msg["method"].as_str().unwrap_or("");
    let id = id?; // notifications (initialized, cancelled …) need no answer
    let result = match method {
        "initialize" => {
            let asked = msg["params"]["protocolVersion"].as_str().unwrap_or("");
            let version = if PROTOCOL_VERSIONS.contains(&asked) { asked } else { PROTOCOL_VERSIONS[0] };
            Ok(json!({
                "protocolVersion": version,
                "capabilities": { "tools": { "listChanged": false } },
                "serverInfo": { "name": "otoro", "version": env!("CARGO_PKG_VERSION") },
            }))
        }
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tools() })),
        "tools/call" => {
            let name = msg["params"]["name"].as_str().unwrap_or("");
            let args = msg["params"].get("arguments").cloned().filter(|a| !a.is_null()).unwrap_or_else(|| json!({}));
            Ok(call_tool(ws_dir, name, &args))
        }
        _ => Err((-32601, format!("Method not found: {method}"))),
    };
    Some(match result {
        Ok(r) => json!({ "jsonrpc": "2.0", "id": id, "result": r }),
        Err((code, message)) => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } }),
    })
}

/// Serve MCP on stdio until stdin closes.
pub fn run(ws_dir: &str) -> Result<()> {
    // Fail early (on stderr) if the workspace is missing; stdout belongs to the protocol.
    drop(Workspace::open(ws_dir, false)?);
    eprintln!("otoro MCP server running on stdio (workspace: {ws_dir})");
    let stdin = std::io::stdin();
    let mut out = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(Value::Array(batch)) => {
                let replies: Vec<Value> = batch.iter().filter_map(|m| handle_message(ws_dir, m)).collect();
                if replies.is_empty() {
                    None
                } else {
                    Some(Value::Array(replies))
                }
            }
            Ok(msg) => handle_message(ws_dir, &msg),
            Err(_) => Some(json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": "Parse error" } })),
        };
        if let Some(r) = reply {
            writeln!(out, "{r}")?;
            out.flush()?;
        }
    }
    Ok(())
}
