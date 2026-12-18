import { ChevronDown, ChevronUp, RotateCw } from "lucide-react";
import { useT } from "../i18n";
import { useWorkbench } from "../store";
import type { AnalysisResult, Progress, RepoWithServices } from "../types";
import { Dot, shortSha } from "./common";

export function BottomPanel({ running, progress, results, repos, onRetry }: { running: boolean; progress: Record<string, Progress>; results: AnalysisResult[]; repos: RepoWithServices[]; onRetry: (ids: string[]) => void }) {
  const t = useT();
  const wb = useWorkbench();
  const { state, dispatch } = wb;
  const items = Object.values(progress);
  const total = items.reduce((a, p) => a + (p.total || 0), 0);
  const done = items.reduce((a, p) => a + (p.done || 0), 0);
  const failed = results.filter((r) => !r.ok);
  const last = results.length ? results : null;

  return (
    <section className="panel" aria-label={t("panel.progress")}>
      <div className="panel-bar" onClick={() => dispatch({ type: "panel" })} role="button" aria-expanded={state.panelOpen}>
        {state.panelOpen ? <ChevronDown size={13} /> : <ChevronUp size={13} />}
        <span>{t("panel.progress")}</span>
        {running ? (
          <>
            <Dot status="analyzing" />
            <span>{t("app.analyzing")}</span>
            <div className="progress">
              <div style={{ width: `${total ? Math.round((done / total) * 100) : 10}%` }} />
            </div>
            <span className="code">{items.map((p) => `${p.repoName}:${p.phase}`).join("  ")}</span>
          </>
        ) : last ? (
          <span>
            {last.filter((r) => r.ok).length}/{last.length} ok
            {failed.length > 0 && <span style={{ color: "var(--akami)" }}> · {failed.length} failed</span>}
          </span>
        ) : (
          <span>{t("panel.idle")}</span>
        )}
        <span style={{ marginLeft: "auto" }} className="mute">
          {repos.filter((r) => r.status === "outdated").length > 0 && <span style={{ color: "var(--tamago)" }}>{t("status.outdated")}: {repos.filter((r) => r.status === "outdated").map((r) => r.name).join(", ")}</span>}
        </span>
      </div>
      {state.panelOpen && (
        <div className="panel-body">
          {running && items.length === 0 && <div className="mute">{t("app.analyzing")}</div>}
          {running &&
            items.map((p) => (
              <div key={p.repoId} className="run">
                <Dot status="analyzing" />
                <span>{p.repoName}</span>
                <span className="code mute">{p.phase}</span>
                <span className="code mute">
                  {p.total ? `${p.done}/${p.total}` : ""} {p.message ?? ""}
                </span>
              </div>
            ))}
          {!running && !last && <div className="mute">{t("panel.idle")}</div>}
          {!running &&
            last?.map((r) => (
              <div key={r.repoId + r.status} style={{ marginBottom: 4 }}>
                <div className="run">
                  <Dot status={r.ok ? "ready" : r.status === "cancelled" ? "outdated" : "failed"} />
                  <span>{r.repoName}</span>
                  <span className="sha">{shortSha(r.commit)}</span>
                  <span className="mute">
                    {r.stats ? (
                      <>
                        {r.stats.files} files (<span style={{ color: "var(--wasabi)" }}>+{r.stats.added}</span> <span style={{ color: "var(--tamago)" }}>~{r.stats.changed}</span>{" "}
                        <span style={{ color: "var(--akami)" }}>−{r.stats.deleted}</span>, {r.stats.reused} cached, {r.stats.excluded} excluded) · {r.stats.symbols} symbols · {r.stats.endpoints} contracts · {r.stats.guards} rules
                        {r.reconcile?.connectionsStale ? <span style={{ color: "var(--tamago)" }}> · {r.reconcile.connectionsStale} {t("status.stale")}</span> : null}
                        <span> · {r.durationMs} ms</span>
                      </>
                    ) : (
                      <>
                        {r.status}
                        {!r.ok && r.status !== "cancelled" && (
                          <button className="btn ghost small" onClick={() => onRetry([r.repoId])} style={{ marginLeft: 8 }}>
                            <RotateCw size={12} /> {t("act.retry")}
                          </button>
                        )}
                      </>
                    )}
                  </span>
                </div>
                {r.errors.slice(0, 8).map((e, i) => (
                  <div key={i} className="run" style={{ color: "#ffc9ce" }}>
                    <span />
                    <button className="btn ghost small code" style={{ justifyContent: "flex-start", padding: 0 }} onClick={() => e.path && wb.openCode(r.repoId, e.path, { line: e.line, commit: r.commit })}>
                      {e.path}
                      {e.line ? `:${e.line}` : ""}
                    </button>
                    <span />
                    <span>{e.message}</span>
                  </div>
                ))}
              </div>
            ))}
        </div>
      )}
    </section>
  );
}
