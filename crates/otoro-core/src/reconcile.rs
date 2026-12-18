//! Reconciliation: merge freshly generated proposals and contract matches into
//! the ontology without ever overwriting a human decision.
//!
//!  - new inference            → stored as a candidate with mandatory evidence
//!  - same input after reject  → not proposed again
//!  - only lines moved         → evidence position updated, judgement kept
//!  - condition / contract changed or vanished → evidence "stale" (要再確認), definition kept

use crate::db::{to_json, Row, Store};
use crate::hash;
use crate::matcher::{ConnectionCandidate, MatchResult, MATCH_RULES_VERSION};
use crate::model::Endpoint;
use crate::proposals::{endpoint_method, ConceptProposal, EvidenceDraft, Generated, ProposalEnd};
use crate::records::{record_revision, val, Rev};
use crate::util::{now_iso, uuid, Result};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashSet;

pub fn evidence_id(owner_type: &str, owner_id: &str, role: &str, anchor: &str) -> String {
    format!("ev_{}", hash!(owner_type, owner_id, role, anchor))
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    /// The owner is still an untouched candidate, so evidence simply follows the code.
    Update,
    /// The owner carries a human decision, so a changed syntax hash makes it stale.
    Track,
}

struct EvidenceWriter<'a> {
    seen: HashSet<String>,
    store: &'a Store,
}

impl<'a> EvidenceWriter<'a> {
    fn upsert(&mut self, owner_type: &str, owner_id: &str, proposal_key: Option<&str>, d: &EvidenceDraft, mode: Mode) -> Result<()> {
        let id = evidence_id(owner_type, owner_id, &d.role, &d.anchor);
        self.seen.insert(id.clone());
        let now = now_iso();
        let Some(ex) = self.store.get("SELECT * FROM evidence WHERE id = ?", &[&id])? else {
            self.store.run(
                "INSERT INTO evidence(id, owner_type, owner_id, role, repo_id, commit_sha, path, start_line, end_line, symbol, syntax_hash, method, note, state, origin, anchor, proposal_key, created_at, updated_at)
         VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?, 'valid', 'extracted', ?, ?, ?, ?)",
                &[&id, &owner_type, &owner_id, &d.role, &d.repo_id, &d.commit, &d.path, &d.start_line, &d.end_line, &d.symbol, &d.syntax_hash, &d.method, &d.note, &d.anchor, &proposal_key, &now, &now],
            )?;
            return Ok(());
        };
        let same_syntax = ex.opt_s("syntax_hash") == d.syntax_hash;
        if same_syntax || mode == Mode::Update {
            let moved = ex.s("commit_sha") != d.commit || ex.s("path") != d.path || ex.i("start_line") != d.start_line || ex.i("end_line") != d.end_line;
            if !moved && ex.s("state") == "valid" && same_syntax && ex.opt_s("note") == d.note {
                return Ok(());
            }
            self.store.run(
                "UPDATE evidence SET repo_id=?, commit_sha=?, path=?, start_line=?, end_line=?, symbol=?, syntax_hash=?, method=?, note=?, state='valid', stale_reason=NULL, current_json=NULL, updated_at=? WHERE id=?",
                &[&d.repo_id, &d.commit, &d.path, &d.start_line, &d.end_line, &d.symbol, &d.syntax_hash, &d.method, &d.note, &now, &id],
            )?;
        } else {
            let current = to_json(
                &json!({ "commit": d.commit, "path": d.path, "startLine": d.start_line, "endLine": d.end_line, "text": d.note, "syntaxHash": d.syntax_hash }),
            );
            if ex.s("state") == "stale" && ex.opt_s("current_json").as_deref() == Some(current.as_str()) {
                return Ok(());
            }
            self.store.run("UPDATE evidence SET state='stale', stale_reason=?, current_json=?, updated_at=? WHERE id=?", &[&"changed", &current, &now, &id])?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ReconcileStats {
    pub concepts_added: i64,
    pub concepts_removed: i64,
    pub reproposed: i64,
    pub relations_added: i64,
    pub relations_removed: i64,
    pub connections_added: i64,
    pub connections_removed: i64,
    pub connections_stale: i64,
    pub evidence_stale: i64,
}

fn proposal_row(store: &Store, key: &str) -> Result<Option<Row>> {
    store.get("SELECT * FROM proposals WHERE key = ?", &[&key])
}

fn concept_row(store: &Store, id: &str) -> Result<Option<Row>> {
    store.get("SELECT * FROM concepts WHERE id = ?", &[&id])
}

fn payload(p: &impl Serialize) -> String {
    to_json(p)
}

pub fn reconcile(store: &Store, generated: &Generated, m: &MatchResult, active_repo_ids: &HashSet<String>) -> Result<ReconcileStats> {
    let mut stats = ReconcileStats::default();
    let mut ev = EvidenceWriter { seen: HashSet::new(), store };
    let now = now_iso();
    let generated_keys: HashSet<&str> = generated.concepts.iter().map(|c| c.key.as_str()).chain(generated.relations.iter().map(|r| r.key.as_str())).collect();

    // ── Concepts. Contexts first so other candidates can point at them. ──
    let mut ordered: Vec<&ConceptProposal> = generated.concepts.iter().collect();
    ordered.sort_by(|a, b| {
        ((b.concept_kind == "Context") as i32).cmp(&((a.concept_kind == "Context") as i32)).then_with(|| {
            if a.key < b.key {
                std::cmp::Ordering::Less
            } else {
                std::cmp::Ordering::Greater
            }
        })
    });
    let context_id_for = |key: Option<&str>| -> Result<Option<String>> {
        let Some(key) = key else { return Ok(None) };
        let Some(row) = proposal_row(store, key)? else { return Ok(None) };
        let Some(tid) = row.truthy_s("target_id") else { return Ok(None) };
        Ok(concept_row(store, &tid)?.filter(|c| c.s("status") != "rejected").map(|c| c.s("id")))
    };

    let create_concept = |p: &ConceptProposal, stats: &mut ReconcileStats| -> Result<String> {
        let id = uuid();
        let ctx = if p.concept_kind == "Context" { None } else { context_id_for(p.context_key.as_deref())? };
        let origin = if p.concept_kind == "BusinessRule" { "inferred" } else { "extracted" };
        let draft = if p.definition.is_empty() { None } else { Some(p.definition.clone()) };
        store.run(
            "INSERT INTO concepts(id, kind, name, definition, aliases_json, context_id, status, origin, freshness, revision, proposal_reason, draft_definition, created_at, updated_at)
       VALUES (?,?,?,?,?,?, 'candidate', ?, 'valid', 1, ?, ?, ?, ?)",
            &[&id, &p.concept_kind, &p.name, &p.definition, &to_json(&p.aliases), &ctx, &origin, &p.reason, &draft, &now, &now],
        )?;
        stats.concepts_added += 1;
        Ok(id)
    };

    let refresh_auto = |id: &str, p: &ConceptProposal| -> Result<()> {
        let ctx = if p.concept_kind == "Context" { None } else { context_id_for(p.context_key.as_deref())? };
        let draft = if p.definition.is_empty() { None } else { Some(p.definition.clone()) };
        store.run(
            "UPDATE concepts SET kind=?, name=?, definition=?, aliases_json=?, context_id=?, proposal_reason=?, draft_definition=?, updated_at=? WHERE id=? AND revision=1 AND status='candidate'",
            &[&p.concept_kind, &p.name, &p.definition, &to_json(&p.aliases), &ctx, &p.reason, &draft, &now, &id],
        )?;
        Ok(())
    };

    for p in ordered {
        let row = proposal_row(store, &p.key)?;

        // A changed condition produces a new key; pair it with the vanished proposal of the same family.
        if row.is_none() {
            if let Some(family) = &p.family {
                let mut pred: Option<Row> = None;
                for r in store.all("SELECT * FROM proposals WHERE family = ? AND active = 1 AND decision = 'tracking' ORDER BY key", &[family])? {
                    if generated_keys.contains(r.s("key").as_str()) {
                        continue;
                    }
                    let Some(tid) = r.truthy_s("target_id") else { continue };
                    let status = concept_row(store, &tid)?.map(|c| c.s("status"));
                    if status.as_deref() != Some("candidate") {
                        pred = Some(r);
                        break;
                    }
                }
                if let Some(pred) = pred {
                    if let Some(target) = concept_row(store, &pred.s("target_id"))? {
                        let target_id = target.s("id");
                        store.run("UPDATE proposals SET active = 0, decision = 'superseded', updated_at = ? WHERE key = ?", &[&now, &pred.s("key")])?;
                        store.run(
                            "INSERT INTO proposals(key, kind, target_id, input_hash, decision, payload_json, previous_json, active, family, updated_at) VALUES (?, 'concept', ?, ?, 'tracking', ?, ?, 1, ?, ?)",
                            &[&p.key, &target_id, &p.input_hash, &payload(p), &pred.opt_s("payload_json"), &p.family, &now],
                        )?;
                        if target.s("status") == "rejected" {
                            // Meaningful change after a rejection: propose again, with the previous proposal kept for the diff.
                            store.run(
                                "UPDATE concepts SET status='candidate', draft_definition=?, proposal_reason=?, revision=revision+1, updated_at=? WHERE id=?",
                                &[&p.definition, &p.reason, &now, &target_id],
                            )?;
                            record_revision(
                                store,
                                Rev {
                                    target_type: "concept",
                                    target_id: &target_id,
                                    op: "reproposed",
                                    before: Some(pred.json("payload_json").unwrap_or(Value::Null)),
                                    after: Some(val(p)),
                                    actor: Some("analyzer"),
                                    reason: Some("input changed after rejection".into()),
                                    ..Default::default()
                                },
                            )?;
                            stats.reproposed += 1;
                            for d in p.evidence.iter() {
                                ev.upsert("concept", &target_id, Some(&p.key), d, Mode::Update)?;
                            }
                        } else {
                            for d in p.evidence.iter() {
                                ev.upsert("concept", &target_id, Some(&p.key), d, Mode::Track)?;
                            }
                        }
                        continue;
                    }
                }
            }
        }

        let Some(row) = row else {
            let id = create_concept(p, &mut stats)?;
            store.run(
                "INSERT INTO proposals(key, kind, target_id, input_hash, decision, payload_json, active, family, updated_at) VALUES (?, 'concept', ?, ?, 'tracking', ?, 1, ?, ?)",
                &[&p.key, &id, &p.input_hash, &payload(p), &p.family, &now],
            )?;
            for d in p.evidence.iter() {
                ev.upsert("concept", &id, Some(&p.key), d, Mode::Update)?;
            }
            continue;
        };

        let mut target_id = row.truthy_s("target_id");
        let mut target = match &target_id {
            Some(t) => concept_row(store, t)?,
            None => None,
        };
        if target.is_none() {
            if row.s("decision") == "merged" {
                continue; // merged target was deleted by a person
            }
            let id = create_concept(p, &mut stats)?;
            target = concept_row(store, &id)?;
            store.run("UPDATE proposals SET target_id = ?, decision = 'tracking' WHERE key = ?", &[&id, &p.key])?;
            target_id = Some(id);
        }
        let target = target.expect("target concept");
        let target_id = target_id.expect("target id");
        store.run("UPDATE proposals SET active = 1, payload_json = ?, updated_at = ? WHERE key = ?", &[&payload(p), &now, &p.key])?;
        if target.s("status") == "rejected" {
            if row.s("input_hash") != p.input_hash {
                store.run("UPDATE proposals SET input_hash = ?, previous_json = ? WHERE key = ?", &[&p.input_hash, &row.opt_s("payload_json"), &p.key])?;
                store.run(
                    "UPDATE concepts SET status='candidate', draft_definition=?, revision=revision+1, updated_at=? WHERE id=?",
                    &[&p.definition, &now, &target_id],
                )?;
                record_revision(
                    store,
                    Rev {
                        target_type: "concept",
                        target_id: &target_id,
                        op: "reproposed",
                        before: Some(row.json("payload_json").unwrap_or(Value::Null)),
                        after: Some(val(p)),
                        actor: Some("analyzer"),
                        reason: Some("input changed after rejection".into()),
                        ..Default::default()
                    },
                )?;
                stats.reproposed += 1;
            }
            for d in p.evidence.iter() {
                ev.upsert("concept", &target_id, Some(&p.key), d, Mode::Track)?;
            }
            continue;
        }
        if target.s("status") == "candidate" && target.i("revision") == 1 {
            refresh_auto(&target_id, p)?;
            for d in p.evidence.iter() {
                ev.upsert("concept", &target_id, Some(&p.key), d, Mode::Update)?;
            }
        } else {
            for d in p.evidence.iter() {
                ev.upsert("concept", &target_id, Some(&p.key), d, Mode::Track)?;
            }
        }
    }

    // Vanished concept proposals.
    for row in store.all("SELECT * FROM proposals WHERE kind = 'concept' AND active = 1", &[])? {
        let key = row.s("key");
        if generated_keys.contains(key.as_str()) {
            continue;
        }
        let target = match row.truthy_s("target_id") {
            Some(t) => concept_row(store, &t)?,
            None => None,
        };
        match target {
            Some(t) if t.s("status") == "candidate" && t.i("revision") == 1 && row.s("decision") == "tracking" => {
                delete_concept(store, &t.s("id"))?;
                store.run("DELETE FROM proposals WHERE key = ?", &[&key])?;
                stats.concepts_removed += 1;
            }
            _ => {
                store.run("UPDATE proposals SET active = 0, updated_at = ? WHERE key = ?", &[&now, &key])?;
            }
        }
    }

    // ── Relations ──
    let resolve_end = |e: &ProposalEnd| -> Result<Option<(String, String)>> {
        match e {
            ProposalEnd::Node { node, node_kind } => Ok(Some((node.clone(), node_kind.clone()))),
            ProposalEnd::Proposal { proposal } => {
                let Some(row) = proposal_row(store, proposal)? else { return Ok(None) };
                let Some(tid) = row.truthy_s("target_id") else { return Ok(None) };
                let Some(c) = concept_row(store, &tid)? else { return Ok(None) };
                if c.s("status") == "rejected" {
                    return Ok(None);
                }
                Ok(Some((c.s("id"), c.s("kind"))))
            }
        }
    };

    for p in generated.relations.iter() {
        let (Some((from_id, from_kind)), Some((to_id, to_kind))) = (resolve_end(&p.from)?, resolve_end(&p.to)?) else { continue };
        let row = proposal_row(store, &p.key)?;
        let mut rel = match row.as_ref().and_then(|r| r.truthy_s("target_id")) {
            Some(t) => store.get("SELECT * FROM relations WHERE id = ?", &[&t])?,
            None => None,
        };
        if rel.is_none() {
            rel = store.get("SELECT * FROM relations WHERE from_id = ? AND type = ? AND to_id = ?", &[&from_id, &p.type_, &to_id])?;
        }
        let rel = match rel {
            Some(r) => r,
            None => {
                let id = uuid();
                let origin = if p.type_ == "guards" { "inferred" } else { "extracted" };
                store.run(
                    "INSERT INTO relations(id, from_id, from_kind, type, to_id, to_kind, origin, status, freshness, reason, revision, created_at, updated_at)
         VALUES (?,?,?,?,?,?,?, 'candidate', 'valid', ?, 1, ?, ?)",
                    &[&id, &from_id, &from_kind, &p.type_, &to_id, &to_kind, &origin, &p.reason, &now, &now],
                )?;
                stats.relations_added += 1;
                store.get("SELECT * FROM relations WHERE id = ?", &[&id])?.expect("inserted relation")
            }
        };
        let rel_id = rel.s("id");
        if row.is_none() {
            store.run(
                "INSERT INTO proposals(key, kind, target_id, input_hash, decision, payload_json, active, updated_at) VALUES (?, 'relation', ?, ?, 'tracking', ?, 1, ?)",
                &[&p.key, &rel_id, &p.input_hash, &payload(p), &now],
            )?;
        } else {
            store
                .run("UPDATE proposals SET target_id = ?, active = 1, payload_json = ?, updated_at = ? WHERE key = ?", &[&rel_id, &payload(p), &now, &p.key])?;
        }
        let status = rel.s("status");
        if status == "candidate" && (rel.s("from_id") != from_id || rel.s("to_id") != to_id) {
            store.run(
                "UPDATE relations SET from_id=?, from_kind=?, to_id=?, to_kind=?, updated_at=? WHERE id=?",
                &[&from_id, &from_kind, &to_id, &to_kind, &now, &rel_id],
            )?;
        } else if rel.s("from_kind") != from_kind || rel.s("to_kind") != to_kind {
            store.run("UPDATE relations SET from_kind=?, to_kind=? WHERE id=?", &[&from_kind, &to_kind, &rel_id])?;
        }
        if status == "rejected" {
            continue;
        }
        let mode = if status == "candidate" && rel.i("revision") == 1 { Mode::Update } else { Mode::Track };
        for d in p.evidence.iter() {
            ev.upsert("relation", &rel_id, Some(&p.key), d, mode)?;
        }
    }

    for row in store.all("SELECT * FROM proposals WHERE kind = 'relation' AND active = 1", &[])? {
        let key = row.s("key");
        if generated_keys.contains(key.as_str()) {
            continue;
        }
        let rel = match row.truthy_s("target_id") {
            Some(t) => store.get("SELECT * FROM relations WHERE id = ?", &[&t])?,
            None => None,
        };
        match rel {
            Some(r) if r.s("status") == "candidate" && r.i("revision") == 1 => {
                let rid = r.s("id");
                store.run("DELETE FROM evidence WHERE owner_type = 'relation' AND owner_id = ?", &[&rid])?;
                store.run("DELETE FROM relations WHERE id = ?", &[&rid])?;
                store.run("DELETE FROM proposals WHERE key = ?", &[&key])?;
                stats.relations_removed += 1;
            }
            _ => {
                store.run("UPDATE proposals SET active = 0, updated_at = ? WHERE key = ?", &[&now, &key])?;
            }
        }
    }

    // ── Connections ──
    reconcile_connections(store, m, active_repo_ids, &mut ev, &mut stats)?;

    // ── Evidence that was not observed any more ──
    for e in store.all("SELECT e.id, e.owner_type, e.owner_id, e.state FROM evidence e WHERE e.origin = 'extracted'", &[])? {
        let id = e.s("id");
        if ev.seen.contains(&id) || e.s("state") == "stale" {
            continue;
        }
        store.run("UPDATE evidence SET state='stale', stale_reason='missing', current_json=NULL, updated_at=? WHERE id=?", &[&now, &id])?;
        stats.evidence_stale += 1;
    }

    // ── Endpoint statuses from matching ──
    for (id, st) in m.status.iter() {
        let reason = match &st.options {
            Some(opts) => Some(format!("{}\n{}", st.reason.clone().unwrap_or_default(), to_json(opts))),
            None => st.reason.clone(),
        };
        store.run("UPDATE endpoints SET status = ?, reason = ? WHERE id = ?", &[&st.status, &reason, id])?;
    }

    recompute_freshness(store)?;
    Ok(stats)
}

fn reconcile_connections(store: &Store, m: &MatchResult, active: &HashSet<String>, ev: &mut EvidenceWriter, stats: &mut ReconcileStats) -> Result<()> {
    let now = now_iso();
    let mut seen: HashSet<String> = HashSet::new();
    let sym_name = |id: &str| -> Result<String> {
        Ok(store.get("SELECT qualified_name FROM symbols WHERE id = ?", &[&id])?.and_then(|r| r.opt_s("qualified_name")).unwrap_or_else(|| id.to_string()))
    };
    let sym_evidence = |c: &ConnectionCandidate, side: &str| -> Result<Vec<EvidenceDraft>> {
        let e: &Endpoint = if side == "from" { &c.from } else { &c.to };
        let name = sym_name(&e.symbol_id)?;
        Ok(e.occurrences
            .iter()
            .enumerate()
            .map(|(i, o)| EvidenceDraft {
                role: side.into(),
                anchor: format!("{}#{i}", e.id),
                repo_id: e.repo_id.clone(),
                commit: o.commit.clone(),
                path: o.path.clone(),
                start_line: o.line,
                end_line: o.end_line,
                symbol: Some(name.clone()),
                syntax_hash: Some(hash!(e.kind, e.key.clone().unwrap_or_default())),
                method: endpoint_method(&e.kind).into(),
                note: e.key.clone(),
            })
            .collect())
    };

    for c in m.candidates.iter() {
        seen.insert(c.id.clone());
        let row = store.get("SELECT * FROM connections WHERE id = ?", &[&c.id])?;
        let mut config = c.config.clone();
        if let Value::Object(o) = &mut config {
            o.insert("matchedBy".into(), json!(c.matched_by));
        }
        let config = to_json(&config);
        let (from_name, to_name) = (sym_name(&c.from.symbol_id)?, sym_name(&c.to.symbol_id)?);
        match &row {
            None => {
                store.run(
                    "INSERT INTO connections(id, kind, contract, from_endpoint, to_endpoint, from_repo, to_repo, from_symbol_id, to_symbol_id, from_symbol, to_symbol, status, freshness, rule_version, config_json, detached, revision, created_at, updated_at)
         VALUES (?,?,?,?,?,?,?,?,?,?,?, 'candidate', 'valid', ?, ?, 0, 1, ?, ?)",
                    &[&c.id, &c.kind, &c.contract, &c.from.id, &c.to.id, &c.from.repo_id, &c.to.repo_id, &c.from.symbol_id, &c.to.symbol_id, &from_name, &to_name, &MATCH_RULES_VERSION, &config, &now, &now],
                )?;
                stats.connections_added += 1;
            }
            Some(_) => {
                store.run(
                    "UPDATE connections SET freshness = 'valid', stale_reason = NULL, detached = 0, from_symbol = ?, to_symbol = ?, config_json = ?, rule_version = ?, updated_at = ? WHERE id = ?",
                    &[&from_name, &to_name, &config, &MATCH_RULES_VERSION, &now, &c.id],
                )?;
            }
        }
        let mode = if row.as_ref().map(|r| r.s("status") == "candidate").unwrap_or(true) { Mode::Update } else { Mode::Track };
        let mut drafts = sym_evidence(c, "from")?;
        drafts.extend(sym_evidence(c, "to")?);
        for d in drafts.iter() {
            ev.upsert("connection", &c.id, None, d, mode)?;
        }
    }

    for row in store.all("SELECT * FROM connections", &[])? {
        let id = row.s("id");
        if seen.contains(&id) {
            continue;
        }
        let keep_evidence = |ev: &mut EvidenceWriter| -> Result<()> {
            for e in store.all("SELECT id FROM evidence WHERE owner_type='connection' AND owner_id = ?", &[&id])? {
                ev.seen.insert(e.s("id"));
            }
            Ok(())
        };
        if !active.contains(&row.s("from_repo")) || !active.contains(&row.s("to_repo")) {
            if !row.b("detached") {
                store.run("UPDATE connections SET detached = 1, updated_at = ? WHERE id = ?", &[&now, &id])?;
            }
            // keep its evidence as history, but it must not look current
            keep_evidence(ev)?;
            continue;
        }
        let status = row.s("status");
        if status == "candidate" {
            store.run("DELETE FROM evidence WHERE owner_type = 'connection' AND owner_id = ?", &[&id])?;
            store.run("DELETE FROM connections WHERE id = ?", &[&id])?;
            stats.connections_removed += 1;
            continue;
        }
        if status == "rejected" {
            keep_evidence(ev)?;
            continue;
        }
        // Accepted but no longer produced: needs review (要再確認).
        let from_ep = store.get("SELECT * FROM endpoints WHERE id = ?", &[&row.s("from_endpoint")])?;
        let to_ep = store.get("SELECT * FROM endpoints WHERE id = ?", &[&row.s("to_endpoint")])?;
        let http = row.s("kind") == "http";
        let from_status = from_ep.as_ref().and_then(|e| m.status.get(&e.s("id")));
        let reason = if from_ep.is_none() {
            if http {
                "request-missing"
            } else {
                "publish-missing"
            }
        } else if to_ep.is_none() {
            if http {
                "route-missing"
            } else {
                "subscribe-missing"
            }
        } else if from_status.map(|s| s.status == "ambiguous").unwrap_or(false) {
            "provider-conflict"
        } else {
            "contract-changed"
        };
        if row.s("freshness") != "stale" || row.opt_s("stale_reason").as_deref() != Some(reason) {
            store.run("UPDATE connections SET freshness = 'stale', stale_reason = ?, detached = 0, updated_at = ? WHERE id = ?", &[&reason, &now, &id])?;
            stats.connections_stale += 1;
        }
    }
    Ok(())
}

pub fn recompute_freshness(store: &Store) -> Result<()> {
    store.run(
        "UPDATE concepts SET freshness = CASE WHEN EXISTS (
      SELECT 1 FROM evidence e WHERE e.owner_type = 'concept' AND e.owner_id = concepts.id AND e.state = 'stale'
    ) THEN 'stale' ELSE 'valid' END",
        &[],
    )?;
    store.run(
        "UPDATE relations SET freshness = CASE
      WHEN EXISTS (SELECT 1 FROM evidence e WHERE e.owner_type = 'relation' AND e.owner_id = relations.id)
       AND NOT EXISTS (SELECT 1 FROM evidence e WHERE e.owner_type = 'relation' AND e.owner_id = relations.id AND e.state = 'valid')
      THEN 'stale' ELSE 'valid' END",
        &[],
    )?;
    Ok(())
}

pub fn delete_concept(store: &Store, id: &str) -> Result<()> {
    for r in store.all("SELECT id FROM relations WHERE from_id = ? OR to_id = ?", &[&id, &id])? {
        let rid = r.s("id");
        store.run("DELETE FROM evidence WHERE owner_type = 'relation' AND owner_id = ?", &[&rid])?;
        store.run("DELETE FROM relations WHERE id = ?", &[&rid])?;
        store.run("DELETE FROM proposals WHERE kind = 'relation' AND target_id = ?", &[&rid])?;
    }
    store.run("DELETE FROM evidence WHERE owner_type = 'concept' AND owner_id = ?", &[&id])?;
    store.run("UPDATE concepts SET context_id = NULL WHERE context_id = ?", &[&id])?;
    store.run("DELETE FROM concepts WHERE id = ?", &[&id])?;
    Ok(())
}
