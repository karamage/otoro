//! Acceptance criteria AC-01 … AC-12, run against real Git repositories built from
//! the three spec sample files.

use otoro_core::demo::{commit_files, create_spec_sample, spec_settings};
use otoro_core::exporter::export_ontology;
use otoro_core::impact::analyze_impact;
use otoro_core::model::Concept;
use otoro_core::search::{SearchIndex, SearchOptions};
use otoro_core::views::{code_annotations, connection_detail, repo_map};
use otoro_core::workspace::{AddRepoOptions, ConceptPatch, RelationInput, ServicePatch, SourceResult, Workspace};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;

const NAMES: [&str; 3] = ["storefront", "orders", "warehouse"];

fn spec_file(name: &str) -> &'static str {
    otoro_core::demo::spec_file(name)
}

struct Spec {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    paths: HashMap<&'static str, PathBuf>,
    ws: Workspace,
    ids: HashMap<String, String>,
}

fn setup(order: &[&str], analyze: bool) -> Spec {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().to_path_buf();
    let paths = create_spec_sample(&root.join("repos")).unwrap();
    let ws = Workspace::open(&root.join("ws").to_string_lossy(), true).unwrap();
    let mut ids = HashMap::new();
    for name in order {
        let (hosts, bus) = spec_settings(name);
        let r = ws.add_repo(&AddRepoOptions { path: paths[name].to_string_lossy().into(), hosts: Some(hosts), bus, ..Default::default() }).unwrap();
        ids.insert(name.to_string(), r.repo.id);
    }
    if analyze {
        ws.analyze(&[], false, &mut |_| {}).unwrap();
    }
    Spec { _tmp: tmp, root, paths, ws, ids }
}

fn analyze(ws: &Workspace, ids: &[&String], full: bool) -> Vec<otoro_core::workspace::AnalysisResult> {
    let ids: Vec<String> = ids.iter().map(|s| s.to_string()).collect();
    ws.analyze(&ids, full, &mut |_| {}).unwrap()
}

fn repo_name(ws: &Workspace, id: &str) -> String {
    ws.get_repo(id).unwrap().name
}

fn connection_signature(ws: &Workspace) -> Vec<String> {
    let mut v: Vec<String> = ws
        .connections(None, false, false, None)
        .unwrap()
        .iter()
        .map(|c| format!("{}|{}|{}:{}|{}:{}", c.kind, c.contract, repo_name(ws, &c.from_repo_id), c.from_symbol, repo_name(ws, &c.to_repo_id), c.to_symbol))
        .collect();
    v.sort();
    v
}

fn concept_by_name(ws: &Workspace, name: &str, kind: &str) -> Concept {
    ws.concepts(None, None, None, true).unwrap().into_iter().find(|c| c.name == name && c.kind == kind).unwrap_or_else(|| panic!("concept not found: {name}"))
}

fn head(p: &Path) -> String {
    String::from_utf8(Command::new("git").arg("-C").arg(p).args(["rev-parse", "HEAD"]).output().unwrap().stdout).unwrap().trim().to_string()
}

fn named(name: &str) -> ConceptPatch {
    ConceptPatch { name: Some(name.into()), ..Default::default() }
}

struct Accepted {
    uc: Concept,
    rule: Concept,
}

/// Review the spec scenario the way a person would.
fn accept_spec_scenario(ws: &Workspace, ids: &HashMap<String, String>) -> Accepted {
    let ctx = |repo: &str, name: &str| -> Concept {
        let svc = ws.list_services(Some(&ids[repo])).unwrap().remove(0);
        let c = ws.all_concepts().unwrap().into_iter().find(|x| x.kind == "Context" && x.name == svc.name).unwrap();
        ws.accept_concept(&c.id, &named(name), None).unwrap().concept
    };
    let orders_ctx = ctx("orders", "受注");
    let store_ctx = ctx("storefront", "購買");
    let wh_ctx = ctx("warehouse", "物流");
    let confirm = concept_by_name(ws, "confirmOrder", "UseCase");
    let uc = ws
        .accept_concept(
            &confirm.id,
            &ConceptPatch {
                name: Some("注文確定".into()),
                definition: Some("受け付けた注文を確定する".into()),
                aliases: Some(vec!["confirmOrder".into()]),
                context_id: Some(Some(orders_ctx.id.clone())),
                ..Default::default()
            },
            None,
        )
        .unwrap()
        .concept;
    let rule = ws.all_concepts().unwrap().into_iter().find(|c| c.kind == "BusinessRule").unwrap();
    let rule = ws
        .accept_concept(
            &rule.id,
            &ConceptPatch {
                name: Some("支払条件".into()),
                definition: Some("注文確定には支払済みであることが必要".into()),
                context_id: Some(Some(orders_ctx.id.clone())),
                ..Default::default()
            },
            None,
        )
        .unwrap()
        .concept;
    let guards = ws.relations(None, Some("guards"), None, false).unwrap().into_iter().find(|r| r.from_id == rule.id).unwrap();
    ws.accept_relation(&guards.id, false, None, None).unwrap();
    let accept_uc = |name: &str, new: &str, alias: &str, ctx: &Concept| -> Concept {
        let c = concept_by_name(ws, name, "UseCase");
        ws.accept_concept(
            &c.id,
            &ConceptPatch { name: Some(new.into()), aliases: Some(vec![alias.into()]), context_id: Some(Some(ctx.id.clone())), ..Default::default() },
            None,
        )
        .unwrap()
        .concept
    };
    let checkout = accept_uc("checkout", "購入手続き", "checkout", &store_ctx);
    let reserve = accept_uc("reserveStock", "在庫引当", "reserveStock", &wh_ctx);
    for r in ws.relations(None, Some("realizes"), Some(&["candidate".to_string()]), false).unwrap() {
        if [&uc.id, &checkout.id, &reserve.id].contains(&&r.to_id) {
            ws.accept_relation(&r.id, false, None, None).unwrap();
        }
    }
    for c in ws.connections(None, false, false, Some(&["candidate".to_string()])).unwrap() {
        ws.accept_connection(&c.id, None, None).unwrap();
    }
    Accepted { uc, rule }
}

fn dump_facts(ws: &Workspace) -> Value {
    let q = |sql: &str| -> Value { Value::Array(ws.store.all(sql, &[]).unwrap().iter().map(|r| r.to_value()).collect()) };
    json!({
        "symbols": q("SELECT id, repo_id, service_id, path, kind, name, qualified_name, signature, start_line, end_line, exported, doc, commit_sha, syntax_hash, extra_json FROM symbols ORDER BY id"),
        "calls": q("SELECT repo_id, from_symbol, to_symbol, path, line FROM calls ORDER BY from_symbol, to_symbol, path, line"),
        "endpoints": q("SELECT * FROM endpoints ORDER BY id"),
        "guards": q("SELECT * FROM guards ORDER BY id"),
        "unresolved": q("SELECT * FROM unresolved ORDER BY repo_id, path, line, kind, detail"),
        "connections": q("SELECT id, kind, contract, from_endpoint, to_endpoint, from_symbol, to_symbol, status, freshness FROM connections ORDER BY id"),
    })
}

fn permutations(xs: &[&'static str]) -> Vec<Vec<&'static str>> {
    if xs.len() <= 1 {
        return vec![xs.to_vec()];
    }
    let mut out = Vec::new();
    for i in 0..xs.len() {
        let mut rest = xs.to_vec();
        let x = rest.remove(i);
        for mut p in permutations(&rest) {
            p.insert(0, x);
            out.push(p);
        }
    }
    out
}

#[test]
fn ac01_registration_order_does_not_matter() {
    let mut sigs = HashSet::new();
    let mut first = None;
    for order in permutations(&NAMES) {
        let s = setup(&order, true);
        let mut idx = SearchIndex::default();
        let files = idx.search(&s.ws, "index.ts", &SearchOptions { types: Some(vec!["file".into()]), ..Default::default() }).unwrap();
        let mut names: Vec<String> = files.iter().filter_map(|f| f.repo_name.clone()).collect();
        names.sort();
        assert_eq!(names, vec!["orders", "storefront", "warehouse"]);
        let sig = connection_signature(&s.ws);
        first.get_or_insert(sig.clone());
        sigs.insert(sig);
    }
    assert_eq!(sigs.len(), 1);
    assert_eq!(
        first.unwrap(),
        vec!["event|orders.confirmed.v1|orders:confirmOrder|warehouse:reserveStock", "http|POST /orders/confirm|storefront:checkout|orders:confirmOrder"]
    );
}

#[test]
fn ac02_one_repository_first_then_the_rest() {
    let s = setup(&["orders"], true);
    let ws = &s.ws;
    let eps = ws.endpoints(None, None).unwrap();
    let publ = eps.iter().find(|e| e.kind == "event-publish").unwrap();
    assert_eq!(publ.key.as_deref(), Some("orders.confirmed.v1"));
    assert_eq!(publ.status, "no-match");
    assert!(ws.connections(None, false, false, None).unwrap().is_empty());

    let sf = ws.add_repo(&AddRepoOptions { path: s.paths["storefront"].to_string_lossy().into(), ..Default::default() }).unwrap().repo;
    let wh =
        ws.add_repo(&AddRepoOptions { path: s.paths["warehouse"].to_string_lossy().into(), bus: Some("commerce".into()), ..Default::default() }).unwrap().repo;
    analyze(ws, &[&sf.id, &wh.id], false);
    let conns = ws.connections(None, false, false, None).unwrap();
    assert_eq!(conns.iter().filter(|c| c.kind == "http").count(), 1);
    assert_eq!(conns.iter().filter(|c| c.kind == "event").count(), 1);
    assert_eq!(conns.iter().filter(|c| c.from_repo_id == sf.id && c.to_repo_id == wh.id).count(), 0);
    let map = repo_map(ws, None, &[]).unwrap();
    assert!(map["edges"].as_array().unwrap().iter().all(|e| !(e["from"] == sf.id.as_str() && e["to"] == wh.id.as_str())));
}

#[test]
fn ac03_connection_details() {
    let s = setup(&NAMES, true);
    let ws = &s.ws;
    let conns = ws.connections(None, false, false, None).unwrap();
    let http = conns.iter().find(|c| c.kind == "http").unwrap();
    let hd = connection_detail(ws, &http.id).unwrap();
    assert_eq!(hd["fromRepo"], "storefront");
    let ends = |v: &Value, repo: bool| -> Vec<Value> {
        v.as_array()
            .unwrap()
            .iter()
            .map(|e| if repo { json!([e["repoId"], e["path"], e["startLine"], e["commit"]]) } else { json!([e["path"], e["startLine"], e["commit"]]) })
            .collect()
    };
    assert_eq!(ends(&hd["from"], false), vec![json!(["index.ts", 2, head(&s.paths["storefront"])])]);
    assert_eq!(ends(&hd["to"], false), vec![json!(["index.ts", 8, head(&s.paths["orders"])])]);
    let ev = conns.iter().find(|c| c.kind == "event").unwrap();
    let ed = connection_detail(ws, &ev.id).unwrap();
    assert_eq!(ends(&ed["from"], true), vec![json!([s.ids["orders"], "index.ts", 6, head(&s.paths["orders"])])]);
    assert_eq!(ends(&ed["to"], true), vec![json!([s.ids["warehouse"], "index.ts", 4, head(&s.paths["warehouse"])])]);
}

#[test]
fn ac04_definitions_survive_a_restart_and_link_both_ways() {
    let s = setup(&NAMES, true);
    let Accepted { uc, rule } = accept_spec_scenario(&s.ws, &s.ids);
    let reopened = Workspace::open(&s.root.join("ws").to_string_lossy(), false).unwrap();
    assert_eq!(reopened.find_concept("注文確定").unwrap().unwrap().id, uc.id);
    assert_eq!(reopened.find_concept("confirmOrder").unwrap().unwrap().id, uc.id);
    let mut idx = SearchIndex::default();
    assert_eq!(idx.search(&reopened, "注文確定", &SearchOptions::default()).unwrap()[0].id, uc.id);
    assert_eq!(idx.search(&reopened, "confirmOrder", &SearchOptions::default()).unwrap()[0].id, uc.id);
    let ev = reopened.evidence_for("concept", &rule.id).unwrap().into_iter().find(|e| e.role == "condition").unwrap();
    assert_eq!((ev.repo_id.as_str(), ev.path.as_str(), ev.start_line), (s.ids["orders"].as_str(), "index.ts", 5));
    let notes = code_annotations(&reopened, &s.ids["orders"], "index.ts").unwrap();
    let hit = notes["annotations"].as_array().unwrap().iter().any(|a| {
        a["evidence"]["startLine"].as_i64().unwrap() <= 5
            && a["evidence"]["endLine"].as_i64().unwrap() >= 5
            && a["owner"]["id"] == rule.id.as_str()
            && a["owner"]["label"] == "支払条件"
    });
    assert!(hit);
    assert_eq!(reopened.get_concept(&rule.id).unwrap().definition, "注文確定には支払済みであることが必要");
}

#[test]
fn ac05_homonyms_and_type_constraints() {
    let s = setup(&NAMES, true);
    let ws = &s.ws;
    commit_files(
        &s.paths["warehouse"],
        &[("order.ts", Some("export class Order {\n  constructor(public id: string, public destination: string) {}\n}\n"))],
        "logistics order",
    )
    .unwrap();
    analyze(ws, &[&s.ids["warehouse"]], false);
    let orders: Vec<Concept> = ws.all_concepts().unwrap().into_iter().filter(|c| c.name == "Order").collect();
    assert_eq!(orders.len(), 2);
    let logistics = orders.iter().find(|o| o.kind == "Entity").expect("an Entity Order");
    let usecase = concept_by_name(ws, "confirmOrder", "UseCase");
    let err = ws
        .create_relation(&RelationInput { from_id: logistics.id.clone(), type_: "guards".into(), to_id: usecase.id.clone(), ..Default::default() })
        .unwrap_err();
    assert_eq!(err.code, "type-constraint");
    assert!(err.message.contains("guards は BusinessRule → UseCase"), "{}", err.message);
    assert_eq!(ws.relations(None, Some("guards"), None, false).unwrap().iter().filter(|r| r.from_id == logistics.id).count(), 0);
}

#[test]
fn ac06_ambiguity_and_fan_out() {
    let s = setup(&NAMES, true);
    let ws = &s.ws;
    let replica = s.root.join("repos/orders-replica");
    commit_files(&replica, &[("index.ts", Some(spec_file("orders")))], "replica").unwrap();
    ws.add_repo(&AddRepoOptions { path: replica.to_string_lossy().into(), hosts: Some(vec!["https://orders.example.test".into()]), ..Default::default() })
        .unwrap();
    let notifications = s.root.join("repos/notifications");
    commit_files(
        &notifications,
        &[("index.ts", Some("export function notifyCustomer(e: unknown) {}\nbus.subscribe(\"orders.confirmed.v1\", notifyCustomer);\n"))],
        "notifications",
    )
    .unwrap();
    let notif = ws.add_repo(&AddRepoOptions { path: notifications.to_string_lossy().into(), bus: Some("commerce".into()), ..Default::default() }).unwrap().repo;
    ws.analyze(&[], false, &mut |_| {}).unwrap();

    assert_eq!(ws.connections(None, false, false, None).unwrap().iter().filter(|c| c.kind == "http").count(), 0);
    let req = ws.endpoints(None, None).unwrap().into_iter().find(|e| e.kind == "http-request").unwrap();
    assert_eq!(req.status, "ambiguous");
    let events: Vec<_> =
        ws.connections(None, false, false, None).unwrap().into_iter().filter(|c| c.kind == "event" && c.from_symbol == "confirmOrder").collect();
    let subs: HashSet<String> = events.iter().map(|e| e.to_symbol.clone()).collect();
    assert_eq!(subs, HashSet::from(["reserveStock".to_string(), "notifyCustomer".to_string()]));
    let orders_id = ws.find_repo("orders").unwrap().id;
    assert_eq!(events.iter().filter(|e| e.from_repo_id == orders_id).count(), 2);

    let svc = ws.list_services(Some(&notif.id)).unwrap().remove(0);
    ws.update_service(&svc.id, &ServicePatch { bus: Some(Some("marketing".into())), ..Default::default() }).unwrap();
    let after: Vec<_> = ws.connections(None, false, false, None).unwrap().into_iter().filter(|c| c.kind == "event").collect();
    assert!(!after.iter().any(|c| c.to_symbol == "notifyCustomer"));
    assert!(after.iter().any(|c| c.to_symbol == "reserveStock"));
}

#[test]
fn ac07_impact_of_order_confirmation() {
    let s = setup(&NAMES, true);
    let ws = &s.ws;
    let Accepted { uc, .. } = accept_spec_scenario(ws, &s.ids);
    let r = analyze_impact(ws, "注文確定", None, false).unwrap();
    assert_eq!(r.start["id"], uc.id.as_str());
    let by_label: HashMap<String, _> = r.hits.iter().filter(|h| h.node.type_ == "symbol").map(|h| (h.node.label.clone(), h)).collect();
    assert_eq!(by_label["checkout"].direction, "caller");
    assert!(by_label["checkout"].concepts.iter().any(|c| c.name == "購入手続き"));
    assert_eq!(by_label["reserveStock"].direction, "downstream");
    assert!(by_label["reserveStock"].concepts.iter().any(|c| c.name == "在庫引当"));
    let lines = |via: &str, label: &str| -> Vec<String> {
        let step = by_label[label].path.iter().find(|s| s.via == via).unwrap();
        let mut v: Vec<String> = step.evidence.iter().map(|e| format!("{}:{}", e.path, e.line)).collect();
        v.sort();
        v
    };
    assert_eq!(lines("http", "checkout"), vec!["index.ts:2", "index.ts:8"]);
    assert_eq!(lines("event", "reserveStock"), vec!["index.ts:4", "index.ts:6"]);

    // A manual dependency cycle must not loop forever.
    let svc = |n: &str| ws.list_services(Some(&s.ids[n])).unwrap().remove(0).id;
    let dep = |a: &str, b: &str, reason: &str| {
        ws.create_relation(&RelationInput { from_id: svc(a), type_: "dependsOn".into(), to_id: svc(b), reason: Some(reason.into()), ..Default::default() })
            .unwrap();
    };
    dep("orders", "warehouse", "在庫照会");
    dep("warehouse", "orders", "注文照会");
    let cyc = analyze_impact(ws, &uc.id, Some(10), false).unwrap();
    assert!(cyc.hits.iter().any(|h| h.node.label == "reserveStock"));
    assert!(cyc.hits.iter().any(|h| h.node.type_ == "service"));
}

#[test]
fn ac08_one_side_moves_to_v2() {
    let s = setup(&NAMES, true);
    let ws = &s.ws;
    let Accepted { uc, rule } = accept_spec_scenario(ws, &s.ids);
    let ev_conn = ws.connections(None, false, false, None).unwrap().into_iter().find(|c| c.kind == "event").unwrap();
    commit_files(&s.paths["orders"], &[("index.ts", Some(&spec_file("orders").replace("orders.confirmed.v1", "orders.confirmed.v2")))], "v2").unwrap();
    let res = analyze(ws, &[&s.ids["orders"]], false);
    assert!(res[0].ok);
    let old = ws.get_connection(&ev_conn.id).unwrap();
    assert_eq!((old.status.as_str(), old.freshness.as_str()), ("accepted", "stale"));
    let publ = ws.endpoints(Some(&s.ids["orders"]), None).unwrap().into_iter().find(|e| e.kind == "event-publish").unwrap();
    let sub = ws.endpoints(Some(&s.ids["warehouse"]), None).unwrap().into_iter().find(|e| e.kind == "event-subscribe").unwrap();
    assert_eq!((publ.key.as_deref(), publ.status.as_str()), (Some("orders.confirmed.v2"), "no-match"));
    assert_eq!((sub.key.as_deref(), sub.status.as_str()), (Some("orders.confirmed.v1"), "no-match"));
    let impact = analyze_impact(ws, &uc.id, None, false).unwrap();
    assert!(!impact.hits.iter().any(|h| h.node.label == "reserveStock"));
    assert!(impact.hits.iter().any(|h| h.node.label == "checkout"));
    assert!(impact.stale["connections"].as_array().unwrap().iter().any(|c| c["id"] == ev_conn.id.as_str()));
    assert!(!impact.complete);
    assert_eq!(ws.get_concept(&rule.id).unwrap().definition, "注文確定には支払済みであることが必要");
    assert!(ws.history("connection", &ev_conn.id).unwrap().iter().any(|h| h.op == "accept"));
}

#[test]
fn ac09_rejections_stick_and_moved_lines_only_move_evidence() {
    let s = setup(&NAMES, true);
    let ws = &s.ws;
    let orders = &s.ids["orders"];
    let rule = ws.all_concepts().unwrap().into_iter().find(|c| c.kind == "BusinessRule").unwrap();
    ws.reject_concept(&rule.id, Some("テスト用の却下".into()), None).unwrap();
    let count_before = ws.concepts(None, None, None, true).unwrap().len();
    analyze(ws, &[orders], true);
    analyze(ws, &[orders], true);
    assert_eq!(ws.concepts(None, None, None, true).unwrap().len(), count_before);
    assert!(ws.concepts(None, Some(&["BusinessRule".to_string()]), None, false).unwrap().is_empty());
    assert_eq!(ws.get_concept(&rule.id).unwrap().status, "rejected");

    commit_files(&s.paths["orders"], &[("index.ts", Some(&format!("\n{}", spec_file("orders"))))], "blank line").unwrap();
    analyze(ws, &[orders], false);
    assert_eq!(ws.concepts(None, None, None, true).unwrap().len(), count_before);
    assert_eq!(ws.get_concept(&rule.id).unwrap().status, "rejected");
    let ev = ws.evidence_for("concept", &rule.id).unwrap().into_iter().find(|e| e.role == "condition").unwrap();
    assert_eq!((ev.start_line, ev.state.as_str()), (6, "valid"));
    let conn = ws.connections(None, false, false, None).unwrap().into_iter().find(|c| c.kind == "event").unwrap();
    assert_eq!(ws.evidence_for("connection", &conn.id).unwrap().into_iter().find(|e| e.role == "from").unwrap().start_line, 7);

    commit_files(
        &s.paths["orders"],
        &[("index.ts", Some(&format!("\n{}", spec_file("orders").replace("!order.paid", "!order.paid || order.cancelled"))))],
        "condition changed",
    )
    .unwrap();
    analyze(ws, &[orders], false);
    assert_eq!(ws.get_concept(&rule.id).unwrap().status, "candidate");
    let ops: Vec<String> = ws.history("concept", &rule.id).unwrap().into_iter().map(|h| h.op).collect();
    assert!(ops.contains(&"reject".to_string()) && ops.contains(&"reproposed".to_string()));
    assert_eq!(ws.concepts(None, Some(&["BusinessRule".to_string()]), None, false).unwrap().len(), 1);
}

#[test]
fn ac10_interruptions_never_corrupt_the_published_result() {
    let s = setup(&NAMES, true);
    let ws = &s.ws;
    let wh = s.ids["warehouse"].clone();
    let baseline = dump_facts(ws);
    let base_conns = connection_signature(ws);

    // 1. cancellation in the middle of an analysis
    commit_files(&s.paths["warehouse"], &[("extra.ts", Some("export function audit() {}\n"))], "extra").unwrap();
    let mid = ws
        .analyze(std::slice::from_ref(&wh), true, &mut |p| {
            if p.phase == "list" {
                ws.cancel_analysis();
            }
        })
        .unwrap();
    assert_eq!(mid[0].status, "cancelled");
    assert_eq!(dump_facts(ws), baseline);

    // 2. syntax error
    commit_files(&s.paths["warehouse"], &[("broken.ts", Some("export function (\n"))], "broken").unwrap();
    let failed = analyze(ws, &[&wh], false);
    assert_eq!(failed[0].status, "failed");
    assert_eq!((failed[0].errors[0].path.as_str(), failed[0].errors[0].line), ("broken.ts", Some(1)));
    assert_eq!(ws.get_repo(&wh).unwrap().status, "failed");
    assert_eq!(dump_facts(ws), baseline);
    assert_eq!(connection_signature(ws), base_conns);
    commit_files(&s.paths["warehouse"], &[("broken.ts", None), ("extra.ts", None)], "fix").unwrap();

    // 3. move the repository and reconnect with the same ID
    let moved = s.root.join("repos/warehouse-moved");
    std::fs::rename(&s.paths["warehouse"], &moved).unwrap();
    ws.check_updates().unwrap();
    assert_eq!(ws.get_repo(&wh).unwrap().status, "unreachable");
    let unreachable = analyze(ws, &[&wh], false);
    assert!(!unreachable[0].ok);
    assert_eq!(connection_signature(ws), base_conns);
    let relocated = ws.relocate_repo(&wh, &moved.to_string_lossy()).unwrap();
    assert_eq!(relocated.id, wh);
    let ok = analyze(ws, &[&wh], false);
    assert!(ok[0].ok);
    assert_eq!(connection_signature(ws), base_conns);

    // 4. unregister
    let impact = ws.removal_impact(&wh).unwrap();
    assert_eq!(impact["connections"], 1);
    ws.remove_repo(&wh).unwrap();
    let map = repo_map(ws, None, &[]).unwrap();
    let mut names: Vec<String> = map["repos"].as_array().unwrap().iter().map(|r| r["name"].as_str().unwrap().to_string()).collect();
    names.sort();
    assert_eq!(names, vec!["orders", "storefront"]);
    assert!(map["edges"].as_array().unwrap().iter().all(|e| e["from"] != wh.as_str() && e["to"] != wh.as_str()));
    assert!(!ws.connections(None, false, false, None).unwrap().iter().any(|c| c.to_repo_id == wh));
    assert!(ws.history("repo", &wh).unwrap().iter().any(|h| h.op == "unregister"));
}

#[test]
fn ac11_local_only_export_and_restore() {
    let s = setup(&NAMES, true);
    let ws = &s.ws;
    let snapshot = |p: &Path| -> (String, String, Vec<String>) {
        let run = |args: &[&str]| String::from_utf8(Command::new("git").arg("-C").arg(p).args(args).output().unwrap().stdout).unwrap();
        let mut files: Vec<String> = std::fs::read_dir(p).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        files.sort();
        (run(&["rev-parse", "HEAD"]), run(&["status", "--porcelain", "--ignored"]), files)
    };
    let before: Vec<_> = NAMES.iter().map(|n| snapshot(&s.paths[n])).collect();
    let Accepted { uc, rule } = accept_spec_scenario(ws, &s.ids);
    ws.analyze(&[], true, &mut |_| {}).unwrap();

    let exported = export_ontology(ws, false).unwrap();
    let text = exported.to_string();
    assert_eq!(exported["format"], "otoro.ontology/v1");
    assert!(exported["concepts"].as_array().unwrap().iter().any(|c| c["name"] == "支払条件"));
    assert!(!text.contains(&*s.root.to_string_lossy()));
    assert!(!text.contains("inventory.reserve"));
    assert!(!text.contains("payment required"));

    let other = tempfile::tempdir().unwrap();
    let backup = other.path().join("backup.db");
    ws.backup(&backup.to_string_lossy()).unwrap();
    assert!(backup.exists());
    let restored = Workspace::restore(&backup.to_string_lossy(), &other.path().join("restored").to_string_lossy()).unwrap();
    assert_eq!(restored.get_concept(&rule.id).unwrap().definition, "注文確定には支払済みであることが必要");
    assert_eq!(restored.find_concept("confirmOrder").unwrap().unwrap().id, uc.id);
    assert!(restored.history("concept", &rule.id).unwrap().iter().any(|h| h.op == "accept"));
    let ev = restored.evidence_for("concept", &rule.id).unwrap().remove(0);
    match restored.read_source(&s.ids["orders"], &ev.commit, &ev.path).unwrap() {
        SourceResult::Ok { content, .. } => assert!(content.split('\n').nth(ev.start_line as usize - 1).unwrap().contains("!order.paid")),
        SourceResult::Err { reason, .. } => panic!("source not readable: {reason}"),
    }
    let after: Vec<_> = NAMES.iter().map(|n| snapshot(&s.paths[n])).collect();
    assert_eq!(after, before);
}

#[test]
fn ac12_incremental_equals_full() {
    let s = setup(&NAMES, true);
    let ws = &s.ws;
    commit_files(
        &s.paths["orders"],
        &[("payments.ts", Some("import { confirmOrder } from \"./index\";\nexport function settle(o: any) {\n  confirmOrder(o);\n}\n"))],
        "add",
    )
    .unwrap();
    ws.analyze(&[], false, &mut |_| {}).unwrap();
    commit_files(
        &s.paths["orders"],
        &[
            ("payments.ts", None),
            ("refunds.ts", Some("export function refund(o: { paid: boolean }) {\n  if (o.paid === false) throw new Error(\"not paid\");\n}\n")),
        ],
        "change + delete",
    )
    .unwrap();
    commit_files(&s.paths["warehouse"], &[("index.ts", Some(&spec_file("warehouse").replace("reserveStock", "reserveInventory")))], "rename").unwrap();
    ws.analyze(&[], false, &mut |_| {}).unwrap();
    let incremental = dump_facts(ws);
    ws.analyze(&[], true, &mut |_| {}).unwrap();
    assert_eq!(dump_facts(ws), incremental);

    // A brand-new workspace analyzing the same SHAs agrees too (modulo generated repo IDs).
    let fresh = setup(&NAMES, false);
    for (name, id) in fresh.ids.iter() {
        let p = s.paths[name.as_str()].to_string_lossy().into_owned();
        fresh.ws.store.run("UPDATE repos SET path = ?, real_path = ? WHERE id = ?", &[&p, &p, id]).unwrap();
    }
    fresh.ws.analyze(&[], true, &mut |_| {}).unwrap();
    assert_eq!(connection_signature(&fresh.ws), connection_signature(ws));
    let norm = |w: &Workspace| -> Vec<String> {
        let mut v: Vec<String> = w
            .store
            .all("SELECT * FROM symbols", &[])
            .unwrap()
            .iter()
            .map(|r| {
                format!(
                    "{}:{}:{}:{}:{}-{}:{}",
                    repo_name(w, &r.s("repo_id")),
                    r.s("path"),
                    r.s("kind"),
                    r.s("qualified_name"),
                    r.s("start_line"),
                    r.s("end_line"),
                    r.s("syntax_hash")
                )
            })
            .collect();
        v.sort();
        v
    };
    assert_eq!(norm(&fresh.ws), norm(ws));
}
