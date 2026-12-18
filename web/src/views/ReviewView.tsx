import { Check, X } from "lucide-react";
import { api, useApi } from "../api";
import { useT } from "../i18n";
import { useWorkbench, type Tab } from "../store";
import type { ReviewData } from "../types";
import { KindChip, StatusBadge, useAction } from "../components/common";

export function ReviewView({ tab }: { tab: Tab }) {
  const t = useT();
  const wb = useWorkbench();
  const run = useAction();
  const { data } = useApi<ReviewData>("/api/review");
  const showLow: boolean = tab.state.showLow ?? false;
  const sel = wb.state.selection;
  if (!data) return <div className="view mute">{t("common.loading")}</div>;
  const staleCount = data.stale.concepts.length + data.stale.relations.length + data.stale.connections.length;
  const high = data.candidates.filter((c) => c.score >= 0.5 || c.reproposed || c.kind === "Context");
  const low = data.candidates.filter((c) => !high.includes(c));
  const empty = !staleCount && !data.candidates.length && !data.connectionCandidates.length && !data.relationCandidates.length;

  const acceptConcept = (id: string, revision: number, name: string) => run(() => api.post(`/api/concepts/${id}/accept`, { revision }), `${name}: ${t("status.accepted")}`);
  const rejectConcept = (id: string, revision: number) => run(() => api.post(`/api/concepts/${id}/reject`, { revision }));

  return (
    <div className="view" style={{ maxWidth: 1080 }}>
      <div className="view-head">
        <h2 className="view-title">{t("tab.review")}</h2>
        <span className="mute">{t("review.lead")}</span>
      </div>
      {empty && <div className="empty">{t("review.empty")}</div>}

      {staleCount > 0 && (
        <div className="section">
          <h3 style={{ color: "var(--tamago)" }}>
            {t("review.stale")} <span>{staleCount}</span>
          </h3>
          <div className="list">
            {data.stale.connections.map((c) => (
              <button key={c.id} className={`list-row ${sel?.id === c.id ? "selected" : ""}`} onClick={() => wb.openConnection(c.id)}>
                <span className="badge">{c.kind === "http" ? "HTTP" : t("map.event")}</span>
                <span className="code grow ellipsis">{c.contract}</span>
                <span className="mute small">
                  {c.fromRepo} → {c.toRepo}
                </span>
                <span className="code tiny" style={{ color: "var(--tamago)" }}>
                  {c.staleReason}
                </span>
                <StatusBadge status={c.status} freshness={c.freshness} />
              </button>
            ))}
            {data.stale.concepts.map((c) => (
              <button key={c.id} className={`list-row ${sel?.id === c.id ? "selected" : ""}`} onClick={() => wb.select({ type: "concept", id: c.id })} onDoubleClick={() => wb.openConcept(c.id)}>
                <KindChip kind={c.kind} />
                <span className="title grow ellipsis">{c.name}</span>
                <StatusBadge status={c.status} freshness={c.freshness} />
              </button>
            ))}
            {data.stale.relations.map((r) => (
              <button key={r.id} className={`list-row ${sel?.id === r.id ? "selected" : ""}`} onClick={() => wb.select({ type: "relation", id: r.id })}>
                <span className="word">{r.from.label}</span>
                <span className="code" style={{ color: "var(--otoro)" }}>
                  {r.type}
                </span>
                <span className="word grow ellipsis">{r.to.label}</span>
                <StatusBadge status={r.status} freshness={r.freshness} />
              </button>
            ))}
          </div>
        </div>
      )}

      {data.connectionCandidates.length > 0 && (
        <div className="section">
          <h3>
            {t("review.connections")} <span className="mute">{data.connectionCandidates.length}</span>
          </h3>
          <div className="list">
            {data.connectionCandidates.map((c) => (
              <div key={c.id} className={`list-row ${sel?.id === c.id ? "selected" : ""}`} role="button" tabIndex={0} onClick={() => wb.select({ type: "connection", id: c.id })} onDoubleClick={() => wb.openConnection(c.id)}>
                <span className="badge">{c.kind === "http" ? "HTTP" : t("map.event")}</span>
                <span className="code grow ellipsis">{c.contract}</span>
                <span className="mute small code">
                  {c.fromRepo}:{c.fromSymbol} → {c.toRepo}:{c.toSymbol}
                </span>
                <button className="btn accept small" onClick={(e) => (e.stopPropagation(), run(() => api.post(`/api/connections/${c.id}/accept`, { revision: c.revision }), `${c.contract}: ${t("status.accepted")}`))}>
                  <Check size={12} /> {t("act.accept")}
                </button>
                <button className="btn reject small" aria-label={t("act.reject")} onClick={(e) => (e.stopPropagation(), run(() => api.post(`/api/connections/${c.id}/reject`, { revision: c.revision })))}>
                  <X size={12} />
                </button>
              </div>
            ))}
          </div>
        </div>
      )}

      {high.length > 0 && (
        <div className="section">
          <h3>
            {t("review.concepts")} <span className="mute">{high.length}</span>
          </h3>
          <ConceptRows items={high} onAccept={acceptConcept} onReject={rejectConcept} />
        </div>
      )}

      {data.relationCandidates.length > 0 && (
        <div className="section">
          <h3>
            {t("review.relations")} <span className="mute">{data.relationCandidates.length}</span>
          </h3>
          <div className="list">
            {data.relationCandidates.slice(0, 60).map((r) => (
              <div key={r.id} className={`list-row ${sel?.id === r.id ? "selected" : ""}`} role="button" tabIndex={0} onClick={() => wb.select({ type: "relation", id: r.id })}>
                <KindChip kind={r.from.kind} />
                <span className={`ellipsis ${r.from.kind === "Symbol" ? "code small" : "word"}`} style={{ maxWidth: 220 }}>
                  {r.from.label}
                </span>
                <span className="code" style={{ color: "var(--otoro)" }}>
                  {r.type}
                </span>
                <KindChip kind={r.to.kind} />
                <span className="word grow ellipsis">{r.to.label}</span>
                <button className="btn accept small" title={t("act.acceptBoth")} onClick={(e) => (e.stopPropagation(), run(() => api.post(`/api/relations/${r.id}/accept`, { revision: r.revision, acceptEndpoints: true }), t("status.accepted")))}>
                  <Check size={12} />
                </button>
                <button className="btn reject small" aria-label={t("act.reject")} onClick={(e) => (e.stopPropagation(), run(() => api.post(`/api/relations/${r.id}/reject`, { revision: r.revision })))}>
                  <X size={12} />
                </button>
              </div>
            ))}
          </div>
        </div>
      )}

      {low.length > 0 && (
        <div className="section">
          <h3>
            <button className="btn ghost small" style={{ paddingLeft: 0 }} onClick={() => wb.dispatch({ type: "tabState", id: tab.id, state: { showLow: !showLow } })}>
              {showLow ? "▾" : "▸"} {t("review.lowScore")} <span className="mute">{low.length}</span>
            </button>
          </h3>
          {showLow && <ConceptRows items={low} onAccept={acceptConcept} onReject={rejectConcept} />}
        </div>
      )}
    </div>
  );
}

function ConceptRows({ items, onAccept, onReject }: { items: ReviewData["candidates"]; onAccept: (id: string, rev: number, name: string) => void; onReject: (id: string, rev: number) => void }) {
  const t = useT();
  const wb = useWorkbench();
  const sel = wb.state.selection;
  return (
    <div className="list">
      {items.map((c) => (
        <div
          key={c.id}
          className={`list-row ${sel?.id === c.id ? "selected" : ""}`}
          role="button"
          tabIndex={0}
          onClick={() => wb.select({ type: "concept", id: c.id })}
          onDoubleClick={() => wb.openConcept(c.id)}
          onKeyDown={(e) => {
            if (e.key === "Enter") wb.openConcept(c.id);
            if (e.key === "a") onAccept(c.id, c.revision, c.name);
            if (e.key === "r") onReject(c.id, c.revision);
          }}
        >
          <KindChip kind={c.kind} />
          <span className="title ellipsis" style={{ maxWidth: 260 }}>
            {c.name}
          </span>
          <span className="mute small grow ellipsis">{c.proposalReason}</span>
          {c.reproposed && <span className="badge stale">{t("review.reproposed")}</span>}
          <span className="tiny mute" title="score" style={{ width: 30, textAlign: "right" }}>
            {Math.round(c.score * 100)}
          </span>
          <button className="btn accept small" onClick={(e) => (e.stopPropagation(), onAccept(c.id, c.revision, c.name))} title={`${t("act.accept")} (a)`}>
            <Check size={12} />
          </button>
          <button className="btn reject small" onClick={(e) => (e.stopPropagation(), onReject(c.id, c.revision))} title={`${t("act.reject")} (r)`}>
            <X size={12} />
          </button>
        </div>
      ))}
    </div>
  );
}
