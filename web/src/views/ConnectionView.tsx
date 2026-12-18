import { useEffect } from "react";
import { useApi } from "../api";
import { useT } from "../i18n";
import { useWorkbench, type Tab } from "../store";
import type { CodeData, ConnectionDetail, Evidence } from "../types";
import { StatusBadge, highlight, shortSha } from "../components/common";
import { ConnectionActions, History, StaleResolver } from "../components/Inspector";

export function ConnectionView({ tab }: { tab: Tab }) {
  const t = useT();
  const wb = useWorkbench();
  const id = tab.params.id as string;
  const { data, error } = useApi<ConnectionDetail>(`/api/connections/${id}`);
  useEffect(() => {
    if (data && tab.state.title !== data.connection.contract) wb.dispatch({ type: "tabState", id: tab.id, state: { title: data.connection.contract } });
  }, [data, tab.id, tab.state.title, wb]);
  if (error) return <div className="view notice error">{error.message}</div>;
  if (!data) return <div className="view mute">{t("common.loading")}</div>;
  const c = data.connection;
  return (
    <div className="view" style={{ maxWidth: 1280 }}>
      <div className="view-head">
        <span className="badge">{c.kind === "http" ? "HTTP" : t("map.event")}</span>
        <h2 className="view-title code" style={{ fontFamily: "var(--f-code)" }}>
          {c.contract}
        </h2>
        <StatusBadge status={c.status} freshness={c.freshness} />
        <div style={{ marginLeft: "auto" }}>
          <ConnectionActions id={id} status={c.status} revision={c.revision} />
        </div>
      </div>
      <p className="mute" style={{ marginTop: -6 }}>
        {c.kind === "http" ? t("conn.httpLead") : t("conn.eventLead")}
      </p>
      {c.freshness === "stale" && (
        <>
          <div className="notice warn">
            {t("status.stale")}: <span className="code">{c.staleReason}</span> — {t(`conn.reason.${c.staleReason}`)}
          </div>
          <StaleResolver ownerType="connection" ownerId={id} />
        </>
      )}
      <div className="pair section">
        <Side title={t("conn.from")} repo={data.fromRepo} symbol={c.fromSymbol} endpoint={data.fromEndpoint} evidence={data.from} />
        <Side title={t("conn.to")} repo={data.toRepo} symbol={c.toSymbol} endpoint={data.toEndpoint} evidence={data.to} />
      </div>
      <div className="section">
        <h3>{t("concept.reason")}</h3>
        <table className="grid">
          <tbody>
            <tr>
              <td className="mute">rule</td>
              <td className="code">{c.ruleVersion}</td>
            </tr>
            {Object.entries(c.config ?? {}).map(([k, v]) => (
              <tr key={k}>
                <td className="mute">{k}</td>
                <td className="code">{typeof v === "string" ? v : JSON.stringify(v)}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      <div className="section">
        <h3>{t("concept.history")}</h3>
        <History items={data.history} />
      </div>
    </div>
  );
}

function Side({ title, repo, symbol, endpoint, evidence }: { title: string; repo: string; symbol: string; endpoint: ConnectionDetail["fromEndpoint"]; evidence: Evidence[] }) {
  const ev = evidence[0];
  return (
    <div className="col">
      <div className="small mute">{title}</div>
      <div>
        <span style={{ fontWeight: 700 }}>{repo}</span>
        <span className="code mute">:{symbol}</span>
      </div>
      {endpoint && (
        <div className="small code mute">
          {endpoint.kind} {endpoint.url ?? endpoint.bus ?? ""} <span className="badge">{endpoint.status}</span>
        </div>
      )}
      {ev ? <Snippet ev={ev} /> : <div className="notice warn">—</div>}
    </div>
  );
}

function Snippet({ ev }: { ev: Evidence }) {
  const t = useT();
  const wb = useWorkbench();
  const { data } = useApi<CodeData>(`/api/code?repo=${encodeURIComponent(ev.repoId)}&path=${encodeURIComponent(ev.path)}&commit=${ev.commit}`);
  const lines = (data?.content ?? "").split("\n");
  const from = Math.max(1, ev.startLine - 3);
  const to = Math.min(lines.length, ev.endLine + 3);
  return (
    <div className="snippet">
      <button className="snippet-head" style={{ width: "100%", border: 0, cursor: "pointer", color: "inherit", textAlign: "left" }} onClick={() => wb.openCode(ev.repoId, ev.path, { line: ev.startLine, endLine: ev.endLine, commit: ev.commit })}>
        <span className="code small grow ellipsis">
          {ev.path}:{ev.startLine}
        </span>
        <span className="tiny mute">@{shortSha(ev.commit)}</span>
        {ev.state === "stale" && <span className="badge stale">{t("status.stale")}</span>}
      </button>
      {data && !data.ok && <div className="notice error" style={{ margin: 8 }}>{t("code.unavailable")} ({data.reason})</div>}
      {data?.ok && (
        <div className="code-lines">
          {lines.slice(from - 1, to).map((src, i) => {
            const n = from + i;
            return (
              <div key={n} className={`code-line ${n >= ev.startLine && n <= ev.endLine ? "hl" : ""}`}>
                <span className="gut" />
                <span className="ln">{n}</span>
                <span className="src">{highlight(src)}</span>
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}
