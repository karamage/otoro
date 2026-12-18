/**
 * Reconciliation (SPEC §5.2): merge freshly generated proposals and contract matches into
 * the ontology without ever overwriting a human decision.
 *
 *  - new inference            → stored as a candidate with mandatory evidence
 *  - same input after reject  → not proposed again
 *  - only lines moved         → evidence position updated, judgement kept
 *  - condition / contract changed or vanished → evidence "stale" (要再確認), definition kept
 */
import type { Store, Row } from "./db.ts";
import { json } from "./db.ts";
import type { Endpoint, NodeKind } from "./model.ts";
import type { ConceptProposal, EvidenceDraft, ProposalEnd, RelationProposal } from "./proposals.ts";
import type { MatchResult, ConnectionCandidate } from "./matcher.ts";
import { MATCH_RULES_VERSION } from "./matcher.ts";
import { hash, nowIso, uuid } from "./util.ts";
import { recordRevision } from "./records.ts";

type OwnerType = "concept" | "relation" | "connection";

export function evidenceId(ownerType: OwnerType, ownerId: string, role: string, anchor: string): string {
  return "ev_" + hash(ownerType, ownerId, role, anchor);
}

class EvidenceWriter {
  readonly seen = new Set<string>();
  private store: Store;
  constructor(store: Store) {
    this.store = store;
  }

  /**
   * mode "update": the owner is still an untouched candidate, so evidence simply follows the code.
   * mode "track": the owner carries a human decision, so a changed syntax hash makes it stale.
   */
  upsert(ownerType: OwnerType, ownerId: string, proposalKey: string | null, d: EvidenceDraft, mode: "update" | "track") {
    const id = evidenceId(ownerType, ownerId, d.role, d.anchor);
    this.seen.add(id);
    const now = nowIso();
    const ex = this.store.get<Row>("SELECT * FROM evidence WHERE id = ?", id);
    if (!ex) {
      this.store.run(
        `INSERT INTO evidence(id, owner_type, owner_id, role, repo_id, commit_sha, path, start_line, end_line, symbol, syntax_hash, method, note, state, origin, anchor, proposal_key, created_at, updated_at)
         VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?, 'valid', 'extracted', ?, ?, ?, ?)`,
        id, ownerType, ownerId, d.role, d.repoId, d.commit, d.path, d.startLine, d.endLine, d.symbol, d.syntaxHash, d.method, d.note, d.anchor, proposalKey, now, now,
      );
      return;
    }
    const sameSyntax = (ex.syntax_hash ?? null) === (d.syntaxHash ?? null);
    if (sameSyntax || mode === "update") {
      const moved = ex.commit_sha !== d.commit || ex.path !== d.path || Number(ex.start_line) !== d.startLine || Number(ex.end_line) !== d.endLine;
      if (!moved && ex.state === "valid" && sameSyntax && ex.note === d.note) return;
      this.store.run(
        `UPDATE evidence SET repo_id=?, commit_sha=?, path=?, start_line=?, end_line=?, symbol=?, syntax_hash=?, method=?, note=?, state='valid', stale_reason=NULL, current_json=NULL, updated_at=? WHERE id=?`,
        d.repoId, d.commit, d.path, d.startLine, d.endLine, d.symbol, d.syntaxHash, d.method, d.note, now, id,
      );
    } else {
      const current = JSON.stringify({ commit: d.commit, path: d.path, startLine: d.startLine, endLine: d.endLine, text: d.note, syntaxHash: d.syntaxHash });
      if (ex.state === "stale" && ex.current_json === current) return;
      this.store.run(
        "UPDATE evidence SET state='stale', stale_reason=?, current_json=?, updated_at=? WHERE id=?",
        "changed",
        current,
        now,
        id,
      );
    }
  }
}

export interface ReconcileStats {
  conceptsAdded: number;
  conceptsRemoved: number;
  reproposed: number;
  relationsAdded: number;
  relationsRemoved: number;
  connectionsAdded: number;
  connectionsRemoved: number;
  connectionsStale: number;
  evidenceStale: number;
}

export function reconcile(
  store: Store,
  generated: { concepts: ConceptProposal[]; relations: RelationProposal[] },
  match: MatchResult,
  activeRepoIds: Set<string>,
): ReconcileStats {
  const stats: ReconcileStats = {
    conceptsAdded: 0,
    conceptsRemoved: 0,
    reproposed: 0,
    relationsAdded: 0,
    relationsRemoved: 0,
    connectionsAdded: 0,
    connectionsRemoved: 0,
    connectionsStale: 0,
    evidenceStale: 0,
  };
  const ev = new EvidenceWriter(store);
  const now = nowIso();
  const generatedKeys = new Set([...generated.concepts.map((c) => c.key), ...generated.relations.map((r) => r.key)]);
  const proposalRow = (key: string) => store.get<Row>("SELECT * FROM proposals WHERE key = ?", key);
  const conceptRow = (id: string) => store.get<Row>("SELECT * FROM concepts WHERE id = ?", id);

  // ── Concepts. Contexts first so other candidates can point at them. ──
  const ordered = [...generated.concepts].sort((a, b) => Number(b.conceptKind === "Context") - Number(a.conceptKind === "Context") || (a.key < b.key ? -1 : 1));
  const contextIdFor = (key: string | null): string | null => {
    if (!key) return null;
    const row = proposalRow(key);
    if (!row?.target_id) return null;
    const c = conceptRow(String(row.target_id));
    return c && c.status !== "rejected" ? String(c.id) : null;
  };

  const createConcept = (p: ConceptProposal): string => {
    const id = uuid();
    store.run(
      `INSERT INTO concepts(id, kind, name, definition, aliases_json, context_id, status, origin, freshness, revision, proposal_reason, draft_definition, created_at, updated_at)
       VALUES (?,?,?,?,?,?, 'candidate', ?, 'valid', 1, ?, ?, ?, ?)`,
      id, p.conceptKind, p.name, p.definition, JSON.stringify(p.aliases), p.conceptKind === "Context" ? null : contextIdFor(p.contextKey),
      p.conceptKind === "BusinessRule" ? "inferred" : "extracted", p.reason, p.definition || null, now, now,
    );
    stats.conceptsAdded++;
    return id;
  };

  const refreshAuto = (id: string, p: ConceptProposal) => {
    store.run(
      "UPDATE concepts SET kind=?, name=?, definition=?, aliases_json=?, context_id=?, proposal_reason=?, draft_definition=?, updated_at=? WHERE id=? AND revision=1 AND status='candidate'",
      p.conceptKind, p.name, p.definition, JSON.stringify(p.aliases), p.conceptKind === "Context" ? null : contextIdFor(p.contextKey), p.reason, p.definition || null, now, id,
    );
  };

  for (const p of ordered) {
    let row = proposalRow(p.key);

    // A changed condition produces a new key; pair it with the vanished proposal of the same family.
    if (!row && p.family) {
      const pred = store
        .all<Row>("SELECT * FROM proposals WHERE family = ? AND active = 1 AND decision = 'tracking' ORDER BY key", p.family)
        .find((r) => !generatedKeys.has(String(r.key)) && r.target_id && conceptRow(String(r.target_id))?.status !== "candidate");
      if (pred) {
        const target = conceptRow(String(pred.target_id))!;
        store.run("UPDATE proposals SET active = 0, decision = 'superseded', updated_at = ? WHERE key = ?", now, pred.key as string);
        store.run(
          "INSERT INTO proposals(key, kind, target_id, input_hash, decision, payload_json, previous_json, active, family, updated_at) VALUES (?, 'concept', ?, ?, 'tracking', ?, ?, 1, ?, ?)",
          p.key, target.id as string, p.inputHash, JSON.stringify(p), pred.payload_json as string, p.family, now,
        );
        if (target.status === "rejected") {
          // Meaningful change after a rejection: propose again, with the previous proposal kept for the diff.
          store.run(
            "UPDATE concepts SET status='candidate', draft_definition=?, proposal_reason=?, revision=revision+1, updated_at=? WHERE id=?",
            p.definition, p.reason, now, target.id as string,
          );
          recordRevision(store, { targetType: "concept", targetId: String(target.id), op: "reproposed", before: json(pred.payload_json, null), after: p, actor: "analyzer", reason: "input changed after rejection" });
          stats.reproposed++;
          for (const d of p.evidence) ev.upsert("concept", String(target.id), p.key, d, "update");
        } else {
          for (const d of p.evidence) ev.upsert("concept", String(target.id), p.key, d, "track");
        }
        continue;
      }
    }

    if (!row) {
      const id = createConcept(p);
      store.run(
        "INSERT INTO proposals(key, kind, target_id, input_hash, decision, payload_json, active, family, updated_at) VALUES (?, 'concept', ?, ?, 'tracking', ?, 1, ?, ?)",
        p.key, id, p.inputHash, JSON.stringify(p), p.family, now,
      );
      for (const d of p.evidence) ev.upsert("concept", id, p.key, d, "update");
      continue;
    }

    let targetId = row.target_id ? String(row.target_id) : null;
    let target = targetId ? conceptRow(targetId) : undefined;
    if (!target) {
      if (row.decision === "merged") continue; // merged target was deleted by a person
      targetId = createConcept(p);
      target = conceptRow(targetId)!;
      store.run("UPDATE proposals SET target_id = ?, decision = 'tracking' WHERE key = ?", targetId, p.key);
    }
    const wasActive = !!row.active;
    store.run("UPDATE proposals SET active = 1, payload_json = ?, updated_at = ? WHERE key = ?", JSON.stringify(p), now, p.key);
    if (target.status === "rejected") {
      if (row.input_hash !== p.inputHash) {
        store.run("UPDATE proposals SET input_hash = ?, previous_json = ? WHERE key = ?", p.inputHash, row.payload_json as string, p.key);
        store.run("UPDATE concepts SET status='candidate', draft_definition=?, revision=revision+1, updated_at=? WHERE id=?", p.definition, now, targetId!);
        recordRevision(store, { targetType: "concept", targetId: targetId!, op: "reproposed", before: json(row.payload_json, null), after: p, actor: "analyzer", reason: "input changed after rejection" });
        stats.reproposed++;
      }
      for (const d of p.evidence) ev.upsert("concept", targetId!, p.key, d, "track");
      continue;
    }
    if (target.status === "candidate" && Number(target.revision) === 1) {
      refreshAuto(targetId!, p);
      for (const d of p.evidence) ev.upsert("concept", targetId!, p.key, d, "update");
    } else {
      for (const d of p.evidence) ev.upsert("concept", targetId!, p.key, d, "track");
    }
    void wasActive;
  }

  // Vanished concept proposals.
  for (const row of store.all<Row>("SELECT * FROM proposals WHERE kind = 'concept' AND active = 1")) {
    if (generatedKeys.has(String(row.key))) continue;
    const target = row.target_id ? conceptRow(String(row.target_id)) : undefined;
    if (target && target.status === "candidate" && Number(target.revision) === 1 && row.decision === "tracking") {
      deleteConcept(store, String(target.id));
      store.run("DELETE FROM proposals WHERE key = ?", row.key as string);
      stats.conceptsRemoved++;
    } else {
      store.run("UPDATE proposals SET active = 0, updated_at = ? WHERE key = ?", now, row.key as string);
    }
  }

  // ── Relations ──
  const resolveEnd = (e: ProposalEnd): { id: string; kind: NodeKind } | null => {
    if ("node" in e) return { id: e.node, kind: e.nodeKind };
    const row = proposalRow(e.proposal);
    if (!row?.target_id) return null;
    const c = conceptRow(String(row.target_id));
    if (!c || c.status === "rejected") return null;
    return { id: String(c.id), kind: c.kind as NodeKind };
  };

  for (const p of generated.relations) {
    const from = resolveEnd(p.from);
    const to = resolveEnd(p.to);
    if (!from || !to) continue;
    const row = proposalRow(p.key);
    let rel = row?.target_id ? store.get<Row>("SELECT * FROM relations WHERE id = ?", String(row.target_id)) : undefined;
    if (!rel) {
      rel = store.get<Row>("SELECT * FROM relations WHERE from_id = ? AND type = ? AND to_id = ?", from.id, p.type, to.id);
    }
    if (!rel) {
      const id = uuid();
      store.run(
        `INSERT INTO relations(id, from_id, from_kind, type, to_id, to_kind, origin, status, freshness, reason, revision, created_at, updated_at)
         VALUES (?,?,?,?,?,?,?, 'candidate', 'valid', ?, 1, ?, ?)`,
        id, from.id, from.kind, p.type, to.id, to.kind, p.type === "guards" ? "inferred" : "extracted", p.reason, now, now,
      );
      rel = store.get<Row>("SELECT * FROM relations WHERE id = ?", id)!;
      stats.relationsAdded++;
    }
    const relId = String(rel.id);
    if (!row) {
      store.run(
        "INSERT INTO proposals(key, kind, target_id, input_hash, decision, payload_json, active, updated_at) VALUES (?, 'relation', ?, ?, 'tracking', ?, 1, ?)",
        p.key, relId, p.inputHash, JSON.stringify(p), now,
      );
    } else {
      store.run("UPDATE proposals SET target_id = ?, active = 1, payload_json = ?, updated_at = ? WHERE key = ?", relId, JSON.stringify(p), now, p.key);
    }
    if (rel.status === "candidate" && (rel.from_id !== from.id || rel.to_id !== to.id)) {
      store.run("UPDATE relations SET from_id=?, from_kind=?, to_id=?, to_kind=?, updated_at=? WHERE id=?", from.id, from.kind, to.id, to.kind, now, relId);
    } else if (rel.from_kind !== from.kind || rel.to_kind !== to.kind) {
      store.run("UPDATE relations SET from_kind=?, to_kind=? WHERE id=?", from.kind, to.kind, relId);
    }
    if (rel.status === "rejected") continue;
    const mode = rel.status === "candidate" && Number(rel.revision) === 1 ? "update" : "track";
    for (const d of p.evidence) ev.upsert("relation", relId, p.key, d, mode);
  }

  for (const row of store.all<Row>("SELECT * FROM proposals WHERE kind = 'relation' AND active = 1")) {
    if (generatedKeys.has(String(row.key))) continue;
    const rel = row.target_id ? store.get<Row>("SELECT * FROM relations WHERE id = ?", String(row.target_id)) : undefined;
    if (rel && rel.status === "candidate" && Number(rel.revision) === 1) {
      store.run("DELETE FROM evidence WHERE owner_type = 'relation' AND owner_id = ?", String(rel.id));
      store.run("DELETE FROM relations WHERE id = ?", String(rel.id));
      store.run("DELETE FROM proposals WHERE key = ?", row.key as string);
      stats.relationsRemoved++;
    } else {
      store.run("UPDATE proposals SET active = 0, updated_at = ? WHERE key = ?", now, row.key as string);
    }
  }

  // ── Connections ──
  reconcileConnections(store, match, activeRepoIds, ev, stats);

  // ── Evidence that was not observed any more ──
  const extracted = store.all<Row>("SELECT e.id, e.owner_type, e.owner_id, e.state FROM evidence e WHERE e.origin = 'extracted'");
  for (const e of extracted) {
    if (ev.seen.has(String(e.id))) continue;
    if (e.state === "stale") continue;
    store.run("UPDATE evidence SET state='stale', stale_reason='missing', current_json=NULL, updated_at=? WHERE id=?", now, String(e.id));
    stats.evidenceStale++;
  }

  // ── Endpoint statuses from matching ──
  for (const [id, st] of match.status) {
    store.run("UPDATE endpoints SET status = ?, reason = ? WHERE id = ?", st.status, st.options ? `${st.reason ?? ""}\n${JSON.stringify(st.options)}` : st.reason, id);
  }

  recomputeFreshness(store);
  return stats;
}

function reconcileConnections(store: Store, match: MatchResult, active: Set<string>, ev: EvidenceWriter, stats: ReconcileStats) {
  const now = nowIso();
  const seen = new Set<string>();
  const symName = (id: string) => String(store.get<Row>("SELECT qualified_name FROM symbols WHERE id = ?", id)?.qualified_name ?? id);
  const symEvidence = (c: ConnectionCandidate, side: "from" | "to"): EvidenceDraft[] => {
    const e: Endpoint = side === "from" ? c.from : c.to;
    return e.occurrences.map((o, i) => ({
      role: side,
      anchor: `${e.id}#${i}`,
      repoId: e.repoId,
      commit: o.commit,
      path: o.path,
      startLine: o.line,
      endLine: o.endLine,
      symbol: symName(e.symbolId),
      syntaxHash: hash(e.kind, e.key ?? ""),
      method: e.kind === "http-request" ? "http-request" : e.kind === "http-serve" ? "http-route" : e.kind === "event-publish" ? "event-publish" : "event-subscribe",
      note: e.key,
    }));
  };

  for (const c of match.candidates) {
    seen.add(c.id);
    const row = store.get<Row>("SELECT * FROM connections WHERE id = ?", c.id);
    const config = JSON.stringify({ ...c.config, matchedBy: c.matchedBy });
    if (!row) {
      store.run(
        `INSERT INTO connections(id, kind, contract, from_endpoint, to_endpoint, from_repo, to_repo, from_symbol_id, to_symbol_id, from_symbol, to_symbol, status, freshness, rule_version, config_json, detached, revision, created_at, updated_at)
         VALUES (?,?,?,?,?,?,?,?,?,?,?, 'candidate', 'valid', ?, ?, 0, 1, ?, ?)`,
        c.id, c.kind, c.contract, c.from.id, c.to.id, c.from.repoId, c.to.repoId, c.from.symbolId, c.to.symbolId, symName(c.from.symbolId), symName(c.to.symbolId), MATCH_RULES_VERSION, config, now, now,
      );
      stats.connectionsAdded++;
    } else {
      store.run(
        "UPDATE connections SET freshness = 'valid', stale_reason = NULL, detached = 0, from_symbol = ?, to_symbol = ?, config_json = ?, rule_version = ?, updated_at = ? WHERE id = ?",
        symName(c.from.symbolId), symName(c.to.symbolId), config, MATCH_RULES_VERSION, now, c.id,
      );
    }
    const mode = !row || row.status === "candidate" ? "update" : "track";
    for (const d of [...symEvidence(c, "from"), ...symEvidence(c, "to")]) ev.upsert("connection", c.id, null, d, mode);
  }

  for (const row of store.all<Row>("SELECT * FROM connections")) {
    const id = String(row.id);
    if (seen.has(id)) continue;
    if (!active.has(String(row.from_repo)) || !active.has(String(row.to_repo))) {
      if (!row.detached) store.run("UPDATE connections SET detached = 1, updated_at = ? WHERE id = ?", now, id);
      // keep its evidence as history, but it must not look current
      for (const e of store.all<Row>("SELECT id FROM evidence WHERE owner_type='connection' AND owner_id = ?", id)) ev.seen.add(String(e.id));
      continue;
    }
    if (row.status === "candidate") {
      store.run("DELETE FROM evidence WHERE owner_type = 'connection' AND owner_id = ?", id);
      store.run("DELETE FROM connections WHERE id = ?", id);
      stats.connectionsRemoved++;
      continue;
    }
    if (row.status === "rejected") {
      for (const e of store.all<Row>("SELECT id FROM evidence WHERE owner_type='connection' AND owner_id = ?", id)) ev.seen.add(String(e.id));
      continue;
    }
    // Accepted but no longer produced: needs review (要再確認).
    const fromEp = store.get<Row>("SELECT * FROM endpoints WHERE id = ?", String(row.from_endpoint));
    const toEp = store.get<Row>("SELECT * FROM endpoints WHERE id = ?", String(row.to_endpoint));
    let reason: string;
    const fromStatus = fromEp ? match.status.get(String(fromEp.id)) : undefined;
    if (!fromEp) reason = row.kind === "http" ? "request-missing" : "publish-missing";
    else if (!toEp) reason = row.kind === "http" ? "route-missing" : "subscribe-missing";
    else if (fromStatus?.status === "ambiguous") reason = "provider-conflict";
    else reason = "contract-changed";
    if (row.freshness !== "stale" || row.stale_reason !== reason) {
      store.run("UPDATE connections SET freshness = 'stale', stale_reason = ?, detached = 0, updated_at = ? WHERE id = ?", reason, now, id);
      stats.connectionsStale++;
    }
  }
}

export function recomputeFreshness(store: Store) {
  store.run(`UPDATE concepts SET freshness = CASE WHEN EXISTS (
      SELECT 1 FROM evidence e WHERE e.owner_type = 'concept' AND e.owner_id = concepts.id AND e.state = 'stale'
    ) THEN 'stale' ELSE 'valid' END`);
  store.run(`UPDATE relations SET freshness = CASE
      WHEN EXISTS (SELECT 1 FROM evidence e WHERE e.owner_type = 'relation' AND e.owner_id = relations.id)
       AND NOT EXISTS (SELECT 1 FROM evidence e WHERE e.owner_type = 'relation' AND e.owner_id = relations.id AND e.state = 'valid')
      THEN 'stale' ELSE 'valid' END`);
}

export function deleteConcept(store: Store, id: string) {
  for (const r of store.all<Row>("SELECT id FROM relations WHERE from_id = ? OR to_id = ?", id, id)) {
    store.run("DELETE FROM evidence WHERE owner_type = 'relation' AND owner_id = ?", String(r.id));
    store.run("DELETE FROM relations WHERE id = ?", String(r.id));
    store.run("DELETE FROM proposals WHERE kind = 'relation' AND target_id = ?", String(r.id));
  }
  store.run("DELETE FROM evidence WHERE owner_type = 'concept' AND owner_id = ?", id);
  store.run("UPDATE concepts SET context_id = NULL WHERE context_id = ?", id);
  store.run("DELETE FROM concepts WHERE id = ?", id);
}
