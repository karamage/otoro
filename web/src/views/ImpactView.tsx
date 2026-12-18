import { useState } from "react";
import { AlertTriangle, Radar } from "lucide-react";
import { api, useApi } from "../api";
import { pickLang, useLocale, useT } from "../i18n";
import { useWorkbench, type Tab } from "../store";
import type { ImpactData, ImpactNode, ImpactStep, SearchHit } from "../types";
import { Fuda, KindChip, StatusBadge } from "../components/common";
import { useRepoNames } from "../components/Inspector";

const DIRS = ["caller", "downstream", "dependent"] as const;

export function ImpactView({ tab }: { tab: Tab }) {
  const t = useT();
  const locale = useLocale();
  const wb = useWorkbench();
  const start = tab.params.start as string | undefined;
  const depth: number = tab.state.depth ?? 3;
  const candidates: boolean = tab.state.candidates ?? false;
  const setState = (s: Record<string, unknown>) => wb.dispatch({ type: "tabState", id: tab.id, state: s });
  const { data, error } = useApi<ImpactData>(start ? `/api/impact?start=${encodeURIComponent(start)}&depth=${depth}&candidates=${candidates ? 1 : 0}` : null);

  if (!start) return <ImpactPicker />;
  return (
    <div className="view" style={{ maxWidth: 1280 }}>
      <div className="view-head">
        {data && <Fuda kind={data.start.kind} name={data.start.name} sub={t("impact.origin")} marbled />}
        <div className="col" style={{ gap: 6 }}>
          <div className="row">
            <label className="check">
              {t("impact.depth")}
              <select className="select" style={{ width: 64 }} value={depth} onChange={(e) => setState({ depth: Number(e.target.value) })}>
                {[1, 2, 3, 4, 5, 6].map((d) => (
                  <option key={d}>{d}</option>
                ))}
              </select>
            </label>
            <label className="check">
              <input type="checkbox" checked={candidates} onChange={(e) => setState({ candidates: e.target.checked })} /> {t("impact.candidates")}
            </label>
          </div>
          {data && (
            <div className="mute small">
              {t("impact.summary").replace("{n}", String(data.hits.length)).replace("{r}", String(new Set(data.hits.map((h) => h.node.repoId).filter(Boolean)).size))}
            </div>
          )}
        </div>
      </div>
      {error && <div className="notice error">{error.message}</div>}
      {data && (
        <>
          {data.warnings.length > 0 && (
            <div className="notice warn">
              <div className="row" style={{ marginBottom: 4 }}>
                <AlertTriangle size={14} /> <strong>{data.complete ? t("impact.notes") : t("impact.incomplete")}</strong>
              </div>
              <ul style={{ margin: 0, paddingLeft: 20 }}>
                {data.warnings.map((w, i) => (
                  <li key={i}>{pickLang(w.message, locale)}</li>
                ))}
              </ul>
            </div>
          )}
          <div className="section">
            <h3>{t("impact.origins")}</h3>
            <div className="row" style={{ flexWrap: "wrap" }}>
              {data.origins.map((o) => (
                <NodeButton key={o.key} node={o} />
              ))}
              {!data.origins.length && <span className="mute small">{t("impact.noImpl")}</span>}
            </div>
          </div>
          <div className="impact-columns">
            {DIRS.slice(0, 1).map((d) => (
              <Column key={d} dir={d} data={data} />
            ))}
            <div className="impact-center" aria-hidden>
              <div style={{ width: 1, height: 40, background: "var(--line)" }} />
              <Radar size={18} color="var(--otoro)" />
              <div style={{ width: 1, height: 40, background: "var(--line)" }} />
            </div>
            <div>
              <Column dir="downstream" data={data} />
              <Column dir="dependent" data={data} hideEmpty />
            </div>
          </div>
          {(data.stale.connections.length > 0 || data.stale.relations.length > 0) && (
            <div className="section">
              <h3 style={{ color: "var(--tamago)" }}>
                <AlertTriangle size={14} /> {t("impact.stale")}
              </h3>
              <div className="list">
                {data.stale.connections.map((c) => (
                  <button key={c.id} className="list-row" onClick={() => wb.openConnection(c.id)}>
                    <span className="badge">{c.kind === "http" ? "HTTP" : t("map.event")}</span>
                    <span className="code grow">{c.contract}</span>
                    <span className="mute small code">{c.staleReason}</span>
                    <StatusBadge status={c.status} freshness={c.freshness} />
                  </button>
                ))}
                {data.stale.relations.map((r) => (
                  <button key={r.id} className="list-row" onClick={() => wb.select({ type: "relation", id: r.id })}>
                    <span className="code" style={{ color: "var(--otoro)" }}>
                      {r.type}
                    </span>
                    <span className="grow mute small">{r.reason}</span>
                    <StatusBadge status={r.status} freshness={r.freshness} />
                  </button>
                ))}
              </div>
            </div>
          )}
        </>
      )}
    </div>
  );
}

function Column({ dir, data, hideEmpty }: { dir: string; data: ImpactData; hideEmpty?: boolean }) {
  const t = useT();
  const hits = data.hits.filter((h) => h.direction === dir).sort((a, b) => a.depth - b.depth);
  if (hideEmpty && !hits.length) return null;
  return (
    <div className="impact-col" style={{ marginBottom: 16 }}>
      <h3>
        {t(`impact.${dir}`)} <span className="mute">{hits.length}</span>
      </h3>
      {!hits.length && <div className="mute small">{t("impact.none")}</div>}
      {hits.map((h) => (
        <div key={h.node.key} className={`hit ${h.inferred ? "inferred" : ""}`}>
          <div className="hit-head">
            {h.concepts[0] ? <KindChip kind={h.concepts[0].kind} /> : <KindChip kind={h.node.type === "service" ? "Service" : "Symbol"} />}
            <span className="grow" style={{ minWidth: 0 }}>
              {h.concepts.length > 0 && <div className="hit-concept ellipsis">{h.concepts.map((c) => c.name).join("、")}</div>}
              <NodeButton node={h.node} plain />
            </span>
            {h.inferred && <span className="badge inferred">{t("impact.inferred")}</span>}
            <span className="depth-pip">
              {"●".repeat(h.depth)}
              {"○".repeat(Math.max(0, data.options.maxDepth - h.depth))}
            </span>
          </div>
          <Steps steps={h.path} nodes={data.nodes} />
        </div>
      ))}
    </div>
  );
}

function NodeButton({ node, plain }: { node: ImpactNode; plain?: boolean }) {
  const wb = useWorkbench();
  const open = () => {
    if (node.type === "concept") wb.openConcept(node.id);
    else if (node.type === "symbol" && node.repoId && node.path) {
      wb.openCode(node.repoId, node.path, { line: node.line ?? undefined });
      wb.select({ type: "symbol", id: node.id });
    } else if (node.repoId) wb.open("repo", { id: node.repoId });
  };
  return (
    <button className={plain ? "hit-target" : "btn small"} style={plain ? { border: 0, background: "none", padding: 0, cursor: "pointer", textAlign: "left" } : undefined} onClick={open}>
      <span className="mute">{node.repoName ? `${node.repoName}:` : ""}</span>
      <span className="code">{node.label}</span>
    </button>
  );
}

function Steps({ steps, nodes }: { steps: ImpactStep[]; nodes: Record<string, ImpactNode> }) {
  const wb = useWorkbench();
  const repoName = useRepoNames();
  // realizes/service hops only connect a concept to its code: the reader cares about the calls.
  const shown = steps.filter((s) => s.via !== "service" && s.via !== "realizes");
  return (
    <ol className="steps">
      {shown.map((s, i) => (
        <li key={i} className="step">
          <span className={`via ${s.via}`}>{s.via}</span>
          <span style={{ minWidth: 0 }}>
            <span className="small">
              <span className="code">{nodes[s.from]?.label ?? s.from}</span>
              <span className="mute"> {s.direction === "caller" ? "←" : "→"} </span>
              <span className="code">{nodes[s.to]?.label ?? s.to}</span>
              {s.label && s.label !== s.via && <span className="mute"> ({s.label})</span>}
              {s.basis === "candidate" && <span className="badge candidate" style={{ marginLeft: 6 }}>?</span>}
            </span>
            {s.evidence.length > 0 && (
              <span className="ev-links">
                {s.evidence.slice(0, 3).map((e, j) => (
                  <button key={j} onClick={() => wb.openCode(e.repoId, e.path, { line: e.line, endLine: e.endLine, commit: e.commit })}>
                    {repoName(e.repoId)}/{e.path}:{e.line}
                  </button>
                ))}
              </span>
            )}
          </span>
        </li>
      ))}
    </ol>
  );
}

function ImpactPicker() {
  const t = useT();
  const wb = useWorkbench();
  const [q, setQ] = useState("");
  const [hits, setHits] = useState<SearchHit[]>([]);
  return (
    <div className="view">
      <h2 className="view-title">{t("impact.pick")}</h2>
      <input
        className="input"
        autoFocus
        value={q}
        onChange={async (e) => {
          setQ(e.target.value);
          setHits(e.target.value.trim() ? await api.get<SearchHit[]>(`/api/search?types=concept,symbol&q=${encodeURIComponent(e.target.value)}`) : []);
        }}
      />
      <div className="list" style={{ marginTop: 10 }}>
        {hits.map((h) => (
          <button key={h.id} className="list-row" onClick={() => wb.openImpact(h.id, h.title)}>
            <KindChip kind={h.kind} />
            <span className={h.type === "concept" ? "title" : "code"}>{h.title}</span>
            <span className="mute small">{h.subtitle}</span>
          </button>
        ))}
      </div>
    </div>
  );
}
