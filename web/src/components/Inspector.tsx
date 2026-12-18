import { useState } from "react";
import { Check, Code2, ExternalLink, Pencil, Radar, X } from "lucide-react";
import { api, useApi } from "../api";
import { useT } from "../i18n";
import { useWorkbench } from "../store";
import type { ConceptDetail, ConnectionDetail, Evidence, NodeLabel, RepoWithServices, RevisionRecord, Relation } from "../types";
import { EvidenceItem, KindChip, StatusBadge, shortSha, useAction } from "./common";

const CONCEPT_KINDS = ["Context", "Entity", "ValueObject", "UseCase", "BusinessRule", "DomainEvent", "Unclassified"];

export function useRepoNames() {
  const { data } = useApi<RepoWithServices[]>("/api/repos");
  return (id: string) => data?.find((r) => r.id === id)?.name ?? id.slice(0, 8);
}

export function useNavigate() {
  const wb = useWorkbench();
  return {
    toNode: (n: NodeLabel) => {
      if (CONCEPT_KINDS.includes(n.kind)) wb.openConcept(n.id);
      else if (n.repoId && n.path) wb.openCode(n.repoId, n.path, { line: n.line ?? undefined, commit: n.commit });
    },
    toEvidence: (e: Pick<Evidence, "repoId" | "path" | "startLine" | "endLine" | "commit">) => wb.openCode(e.repoId, e.path, { line: e.startLine, endLine: e.endLine, commit: e.commit }),
  };
}

export function History({ items }: { items: RevisionRecord[] }) {
  if (!items.length) return <div className="mute small">—</div>;
  return (
    <div className="hist">
      {items
        .slice()
        .reverse()
        .map((h) => (
          <div key={h.id} className={`hist-item ${h.op}`}>
            <div className="row">
              <span className="code" style={{ fontSize: 11.5 }}>
                {h.op}
              </span>
              <span className="mute tiny">{h.actor}</span>
              <span className="mute tiny" style={{ marginLeft: "auto" }}>
                {new Date(h.at).toLocaleString()}
              </span>
            </div>
            {h.reason && <div className="mute small">{h.reason}</div>}
          </div>
        ))}
    </div>
  );
}

export function Inspector() {
  const { state, dispatch } = useWorkbench();
  const sel = state.selection;
  // The concept page already shows everything the inspector would: do not repeat it beside itself.
  const active = state.tabs[state.groups[state.focus]?.active ?? ""];
  const redundant = sel?.type === "concept" && state.groups.length === 1 && active?.type === "concept" && active.params.id === sel.id;
  return (
    <aside className={`inspector ${state.inspectorOpen && sel && !redundant ? "" : "closed"}`} aria-label="inspector">
      {sel && (
        <>
          <div style={{ position: "absolute", right: 8, top: 8, zIndex: 3 }}>
            <button className="btn ghost icon" aria-label="close inspector" onClick={() => dispatch({ type: "select", selection: null })}>
              <X size={15} />
            </button>
          </div>
          {sel.type === "concept" && <ConceptInspector id={sel.id} />}
          {sel.type === "connection" && <ConnectionInspector id={sel.id} />}
          {sel.type === "relation" && <RelationInspector id={sel.id} />}
          {sel.type === "symbol" && <SymbolInspector id={sel.id} />}
          {sel.type === "edge" && <EdgeInspector data={sel.data} />}
          {sel.type === "repo" && <RepoInspector id={sel.id} />}
        </>
      )}
    </aside>
  );
}

export function ConceptInspector({ id }: { id: string }) {
  const t = useT();
  const wb = useWorkbench();
  const nav = useNavigate();
  const run = useAction();
  const repoName = useRepoNames();
  const { data, error } = useApi<ConceptDetail>(`/api/concepts/${id}`);
  if (error) return <div className="insp-body notice error">{error.message}</div>;
  if (!data) return <div className="insp-body mute">{t("common.loading")}</div>;
  const c = data.concept;
  const accept = async () => {
    const r = await run(() => api.post(`/api/concepts/${id}/accept`, { revision: c.revision }), `${c.name}: ${t("status.accepted")}`);
    if (!r) wb.openConcept(id);
  };
  const staleEv = data.evidence.filter((e) => e.state === "stale");
  const rels = data.relations.filter((r) => r.status !== "rejected" && r.type !== "realizes");
  const impl = data.relations.filter((r) => r.type === "realizes" && r.status !== "rejected");
  const previous = data.proposals.find((p) => p.previous)?.previous;
  const reproposed = data.history.some((h) => h.op === "reproposed") && c.status === "candidate";
  return (
    <>
      <div className="insp-head">
        <div className="row" style={{ paddingRight: 30 }}>
          <KindChip kind={c.kind} />
          <StatusBadge status={c.status} freshness={c.freshness} />
          <span className="badge inferred">{t(`origin.${c.origin}`)}</span>
        </div>
        <div className="insp-title">{c.name}</div>
        {data.context && (
          <button className="btn ghost small" style={{ paddingLeft: 0 }} onClick={() => wb.openConcept(data.context!.id)}>
            <span className="word">{data.context.name}</span>
          </button>
        )}
        <div className="actions">
          {c.status !== "accepted" && (
            <button className="btn accept small" onClick={accept}>
              <Check size={13} /> {t("act.accept")}
            </button>
          )}
          {c.status !== "rejected" && (
            <button className="btn reject small" onClick={() => run(() => api.post(`/api/concepts/${id}/reject`, { revision: c.revision }), `${c.name}: ${t("status.rejected")}`)}>
              <X size={13} /> {t("act.reject")}
            </button>
          )}
          <button className="btn small" onClick={() => wb.openConcept(id)}>
            <Pencil size={13} /> {t("act.save") === "保存" ? "編集" : "Edit"}
          </button>
          {c.kind !== "Context" && (
            <button className="btn small" onClick={() => wb.openImpact(id, c.name)}>
              <Radar size={13} /> {t("tab.impact")}
            </button>
          )}
        </div>
      </div>
      <div className="insp-body">
        {reproposed && <div className="notice warn" style={{ marginTop: 12 }}>{t("concept.reproposed")}</div>}
        {staleEv.length > 0 && <StaleResolver ownerType="concept" ownerId={id} />}
        {c.definition ? <p className="definition">{c.definition}</p> : <p className="mute small">{t("concept.definition")}: —</p>}
        {c.draftDefinition && c.draftDefinition !== c.definition && (
          <div className="insp-section">
            <h4>{t("concept.draft")}</h4>
            <div className="reason">{c.draftDefinition}</div>
          </div>
        )}
        {c.aliases.length > 0 && (
          <div className="insp-section">
            <h4>{t("concept.aliases")}</h4>
            {c.aliases.map((a) => (
              <span key={a} className="alias code">
                {a}
              </span>
            ))}
          </div>
        )}
        {c.proposalReason && (
          <div className="insp-section">
            <h4>{t("concept.reason")}</h4>
            <div className="reason">{c.proposalReason}</div>
          </div>
        )}
        {previous && (
          <div className="insp-section">
            <h4>{t("concept.previous")}</h4>
            <div className="reason">
              <div className="word">{previous.name}</div>
              <div>{previous.definition}</div>
            </div>
          </div>
        )}
        {impl.length > 0 && (
          <div className="insp-section">
            <h4>{t("concept.implementations")}</h4>
            {impl.map((r) => (
              <RelationRow key={r.id} r={r} other={r.other} outgoing={r.outgoing} />
            ))}
          </div>
        )}
        {rels.length > 0 && (
          <div className="insp-section">
            <h4>{t("concept.relations")}</h4>
            {rels.map((r) => (
              <RelationRow key={r.id} r={r} other={r.other} outgoing={r.outgoing} />
            ))}
          </div>
        )}
        {data.members.length > 0 && (
          <div className="insp-section">
            <h4>{t("concept.members")}</h4>
            {data.members.map((m) => (
              <div key={m.id} className="rel">
                <KindChip kind={m.kind} />
                <button className="rel-other word grow ellipsis" onClick={() => wb.openConcept(m.id)}>
                  {m.name}
                </button>
                <StatusBadge status={m.status} freshness={m.freshness} />
              </div>
            ))}
          </div>
        )}
        <div className="insp-section">
          <h4>{t("concept.evidence")}</h4>
          {data.evidence.length ? data.evidence.map((e) => <EvidenceItem key={e.id} ev={e} repoName={repoName(e.repoId)} onOpen={() => nav.toEvidence(e)} />) : <div className="mute small">—</div>}
        </div>
        <div className="insp-section">
          <h4>{t("concept.history")}</h4>
          <History items={data.history} />
        </div>
      </div>
    </>
  );
}

function RelationRow({ r, other, outgoing }: { r: Relation; other: NodeLabel; outgoing: boolean }) {
  const nav = useNavigate();
  const wb = useWorkbench();
  return (
    <div className="rel">
      <span className="rel-type" title={r.type}>
        {outgoing ? "→" : "←"} {r.type}
      </span>
      <button className={`rel-other grow ellipsis ${CONCEPT_KINDS.includes(other.kind) ? "word" : "code"}`} onClick={() => nav.toNode(other)} title={other.sublabel ?? ""}>
        {other.label}
        {other.sublabel && <span className="mute tiny"> {other.sublabel}</span>}
      </button>
      <button className="btn ghost small" onClick={() => wb.select({ type: "relation", id: r.id })} title="relation">
        <StatusBadge status={r.status} freshness={r.freshness} />
      </button>
    </div>
  );
}

export function StaleResolver({ ownerType, ownerId }: { ownerType: "concept" | "relation" | "connection"; ownerId: string }) {
  const t = useT();
  const run = useAction();
  const resolve = (mode: string) => run(() => api.post("/api/stale/resolve", { ownerType, ownerId, mode }), t("status.valid"));
  return (
    <div className="notice warn" style={{ marginTop: 12 }}>
      <div>{t("evidence.stale")}</div>
      <div className="actions" style={{ marginTop: 8 }}>
        {ownerType === "concept" && (
          <button className="btn small" onClick={() => resolve("adopt")}>
            {t("act.adopt")}
          </button>
        )}
        <button className="btn small" onClick={() => resolve("keep")}>
          {t("act.keep")}
        </button>
        <button className="btn small" onClick={() => resolve("detach")}>
          {t("act.detach")}
        </button>
      </div>
    </div>
  );
}

function RelationInspector({ id }: { id: string }) {
  const t = useT();
  const nav = useNavigate();
  const run = useAction();
  const repoName = useRepoNames();
  const [both, setBoth] = useState(true);
  const { data } = useApi<{ relation: Relation; from: NodeLabel; to: NodeLabel; evidence: Evidence[]; history: RevisionRecord[] }>(`/api/relations/${id}`);
  if (!data) return <div className="insp-body mute">{t("common.loading")}</div>;
  const r = data.relation;
  return (
    <>
      <div className="insp-head">
        <div className="row" style={{ paddingRight: 30 }}>
          <span className="code" style={{ color: "var(--otoro)" }}>
            {r.type}
          </span>
          <StatusBadge status={r.status} freshness={r.freshness} />
          <span className="badge inferred">{t(`origin.${r.origin}`)}</span>
        </div>
        <div className="col" style={{ marginTop: 10, gap: 4 }}>
          <button className="rel-other btn ghost" style={{ justifyContent: "flex-start" }} onClick={() => nav.toNode(data.from)}>
            <KindChip kind={data.from.kind} /> <span className="word">{data.from.label}</span>
          </button>
          <span className="mute" style={{ paddingLeft: 12 }}>
            ↓ {r.type}
          </span>
          <button className="rel-other btn ghost" style={{ justifyContent: "flex-start" }} onClick={() => nav.toNode(data.to)}>
            <KindChip kind={data.to.kind} /> <span className="word">{data.to.label}</span>
          </button>
        </div>
        <div className="actions">
          {r.status !== "accepted" && (
            <>
              <button className="btn accept small" onClick={() => run(() => api.post(`/api/relations/${id}/accept`, { revision: r.revision, acceptEndpoints: both }), t("status.accepted"))}>
                <Check size={13} /> {t("act.accept")}
              </button>
              <label className="check">
                <input type="checkbox" checked={both} onChange={(e) => setBoth(e.target.checked)} /> {t("act.acceptBoth")}
              </label>
            </>
          )}
          {r.status !== "rejected" && (
            <button className="btn reject small" onClick={() => run(() => api.post(`/api/relations/${id}/reject`, { revision: r.revision }), r.status === "accepted" ? t("act.unlink") : t("status.rejected"))}>
              <X size={13} /> {r.status === "accepted" ? t("act.unlink") : t("act.reject")}
            </button>
          )}
        </div>
      </div>
      <div className="insp-body">
        {r.freshness === "stale" && <StaleResolver ownerType="relation" ownerId={id} />}
        {r.reason && (
          <div className="insp-section">
            <h4>{t("concept.reason")}</h4>
            <div className="reason">{r.reason}</div>
          </div>
        )}
        <div className="insp-section">
          <h4>{t("concept.evidence")}</h4>
          {data.evidence.length ? data.evidence.map((e) => <EvidenceItem key={e.id} ev={e} repoName={repoName(e.repoId)} onOpen={() => nav.toEvidence(e)} />) : <div className="mute small">—</div>}
        </div>
        <div className="insp-section">
          <h4>{t("concept.history")}</h4>
          <History items={data.history} />
        </div>
      </div>
    </>
  );
}

export function ConnectionInspector({ id }: { id: string }) {
  const t = useT();
  const wb = useWorkbench();
  const nav = useNavigate();
  const run = useAction();
  const { data } = useApi<ConnectionDetail>(`/api/connections/${id}`);
  if (!data) return <div className="insp-body mute">{t("common.loading")}</div>;
  const c = data.connection;
  return (
    <>
      <div className="insp-head">
        <div className="row" style={{ paddingRight: 30 }}>
          <span className="badge">{c.kind === "http" ? "HTTP" : t("map.event")}</span>
          <StatusBadge status={c.status} freshness={c.freshness} />
        </div>
        <div className="insp-title code" style={{ fontFamily: "var(--f-code)", fontSize: 15 }}>
          {c.contract}
        </div>
        <div className="mute small">
          {data.fromRepo} → {data.toRepo}
        </div>
        <ConnectionActions id={id} status={c.status} revision={c.revision} />
      </div>
      <div className="insp-body">
        {c.freshness === "stale" && (
          <>
            <div className="notice warn" style={{ marginTop: 12 }}>
              {t("status.stale")}: <span className="code">{c.staleReason}</span>
            </div>
            <StaleResolver ownerType="connection" ownerId={id} />
          </>
        )}
        <div className="insp-section">
          <h4>{t("conn.from")}</h4>
          <div className="code small">
            {data.fromRepo}:{c.fromSymbol}
          </div>
          {data.from.map((e) => (
            <EvidenceItem key={e.id} ev={e} repoName={data.fromRepo} onOpen={() => nav.toEvidence(e)} />
          ))}
        </div>
        <div className="insp-section">
          <h4>{t("conn.to")}</h4>
          <div className="code small">
            {data.toRepo}:{c.toSymbol}
          </div>
          {data.to.map((e) => (
            <EvidenceItem key={e.id} ev={e} repoName={data.toRepo} onOpen={() => nav.toEvidence(e)} />
          ))}
        </div>
        <div className="insp-section">
          <h4>{t("concept.reason")}</h4>
          <div className="reason code tiny">
            {c.ruleVersion} · {JSON.stringify(c.config)}
          </div>
        </div>
        <button className="btn small" style={{ marginTop: 12 }} onClick={() => wb.openConnection(id)}>
          <ExternalLink size={13} /> {t("conn.contract")}
        </button>
        <div className="insp-section">
          <h4>{t("concept.history")}</h4>
          <History items={data.history} />
        </div>
      </div>
    </>
  );
  void run;
}

export function ConnectionActions({ id, status, revision }: { id: string; status: string; revision: number }) {
  const t = useT();
  const run = useAction();
  return (
    <div className="actions">
      {status !== "accepted" && (
        <button className="btn accept small" onClick={() => run(() => api.post(`/api/connections/${id}/accept`, { revision }), t("status.accepted"))}>
          <Check size={13} /> {t("act.accept")}
        </button>
      )}
      {status !== "rejected" && (
        <button className="btn reject small" onClick={() => run(() => api.post(`/api/connections/${id}/reject`, { revision }), t("status.rejected"))}>
          <X size={13} /> {status === "accepted" ? t("act.unlink") : t("act.reject")}
        </button>
      )}
    </div>
  );
}

function SymbolInspector({ id }: { id: string }) {
  const t = useT();
  const wb = useWorkbench();
  const nav = useNavigate();
  const repoName = useRepoNames();
  const { data } = useApi<any>(`/api/symbols/${encodeURIComponent(id)}`);
  if (!data) return <div className="insp-body mute">{t("common.loading")}</div>;
  const s = data.symbol;
  return (
    <>
      <div className="insp-head">
        <div className="row">
          <KindChip kind="Symbol" /> <span className="mute small">{s.kind}</span>
        </div>
        <div className="insp-title code" style={{ fontFamily: "var(--f-code)", fontSize: 16 }}>
          {s.qualifiedName}
        </div>
        <button className="btn small" onClick={() => wb.openCode(s.repoId, s.path, { line: s.startLine, endLine: s.endLine })}>
          <Code2 size={13} /> {repoName(s.repoId)}/{s.path}:{s.startLine}
        </button>
      </div>
      <div className="insp-body">
        {s.doc && <p className="definition">{s.doc}</p>}
        <div className="insp-section">
          <h4>{t("concept.implementations")}</h4>
          {data.realizes.length ? data.realizes.map((r: any) => (
            <div key={r.relation.id} className="rel">
              <span className="rel-type">realizes</span>
              <button className="rel-other word grow" onClick={() => nav.toNode(r.concept)}>
                {r.concept.label}
              </button>
              <StatusBadge status={r.relation.status} />
            </div>
          )) : <div className="mute small">—</div>}
        </div>
        {[["callers", data.callers], ["callees", data.callees]].map(([label, items]: any) => (
          <div key={label} className="insp-section">
            <h4>{label}</h4>
            {items.length ? items.map((n: NodeLabel) => (
              <button key={n.id} className="rel-other code small" style={{ display: "block", padding: "2px 0" }} onClick={() => nav.toNode(n)}>
                {n.label} <span className="mute tiny">{n.sublabel}</span>
              </button>
            )) : <div className="mute small">—</div>}
          </div>
        ))}
        <div className="insp-section">
          <h4>{t("conn.contract")}</h4>
          {data.endpoints.map((e: any) => (
            <div key={e.id} className="small">
              <span className="code">{e.kind}</span> {e.key ?? "?"} <span className="badge">{e.status}</span>
            </div>
          ))}
        </div>
      </div>
    </>
  );
}

function EdgeInspector({ data }: { data: any }) {
  const t = useT();
  const wb = useWorkbench();
  return (
    <>
      <div className="insp-head">
        <div className="insp-title" style={{ fontFamily: "var(--f-ui)", fontSize: 16 }}>
          {data.fromName} → {data.toName}
        </div>
        <div className="mute small">{t("map.contracts")}</div>
      </div>
      <div className="insp-body">
        {data.connections.map((c: any) => (
          <button key={c.id} className="ev" onClick={() => wb.openConnection(c.id)}>
            <div className="row">
              <span className="badge">{c.kind === "http" ? "HTTP" : t("map.event")}</span>
              <span className="ev-loc grow ellipsis">{c.contract}</span>
              <StatusBadge status={c.status} freshness={c.freshness} />
            </div>
            <div className="ev-meta code">
              {c.fromSymbol} → {c.toSymbol}
            </div>
          </button>
        ))}
        {data.dependencies.map((r: any) => (
          <button key={r.id} className="ev" onClick={() => wb.select({ type: "relation", id: r.id })}>
            <div className="row">
              <span className="badge">{t("map.manual")}</span>
              <span className="grow">{r.reason}</span>
              <StatusBadge status={r.status} />
            </div>
          </button>
        ))}
      </div>
    </>
  );
}

function RepoInspector({ id }: { id: string }) {
  const t = useT();
  const wb = useWorkbench();
  const { data } = useApi<RepoWithServices[]>("/api/repos");
  const r = data?.find((x) => x.id === id);
  if (!r) return null;
  return (
    <>
      <div className="insp-head">
        <div className="row">
          <span className={`badge ${r.status === "ready" ? "accepted" : r.status === "outdated" ? "stale" : ""}`}>{t(`status.${r.status}`)}</span>
        </div>
        <div className="insp-title" style={{ fontFamily: "var(--f-ui)" }}>
          {r.name}
        </div>
        <div className="mute small code">
          {r.ref} @ {shortSha(r.publishedCommit)}
        </div>
        <button className="btn small" style={{ marginTop: 10 }} onClick={() => wb.open("repo", { id }, { state: { title: r.name } })}>
          <ExternalLink size={13} /> {t("side.repos")}
        </button>
      </div>
      <div className="insp-body">
        {r.services.map((s) => (
          <div key={s.id} className="insp-section">
            <h4>{s.name}</h4>
            <div className="small code">{s.hosts.join(", ") || "—"}</div>
            <div className="small code mute">bus: {s.bus ?? "—"}</div>
          </div>
        ))}
        {r.lastError && <div className="notice error">{r.lastError}</div>}
      </div>
    </>
  );
}
