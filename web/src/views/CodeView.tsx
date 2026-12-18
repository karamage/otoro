import { useEffect, useMemo, useRef } from "react";
import { History as HistoryIcon, Radar } from "lucide-react";
import { useApi } from "../api";
import { useT } from "../i18n";
import { useWorkbench, type Tab } from "../store";
import type { CodeData } from "../types";
import { KindChip, StatusBadge, highlight, shortSha } from "../components/common";

export function CodeView({ tab }: { tab: Tab }) {
  const t = useT();
  const wb = useWorkbench();
  const { repoId, path, commit, line, endLine } = tab.params as { repoId: string; path: string; commit?: string; line?: number; endLine?: number };
  const { data, error } = useApi<CodeData>(`/api/code?repo=${encodeURIComponent(repoId)}&path=${encodeURIComponent(path)}${commit ? `&commit=${commit}` : ""}`);
  const scroller = useRef<HTMLDivElement>(null);

  const lines = useMemo(() => (data?.content ?? "").replace(/\n$/, "").split("\n"), [data?.content]);
  const marks = useMemo(() => {
    const m = new Map<number, CodeData["annotations"]>();
    for (const a of data?.annotations ?? []) {
      const l = a.evidence.startLine;
      m.set(l, [...(m.get(l) ?? []), a]);
    }
    return m;
  }, [data]);

  useEffect(() => {
    if (!data?.ok || !line) return;
    const el = scroller.current?.querySelector(`[data-line="${line}"]`);
    el?.scrollIntoView({ block: "center" });
  }, [data, line]);

  if (error) return <div className="view notice error">{error.message}</div>;
  if (!data) return <div className="view mute">{t("common.loading")}</div>;

  const from = line ?? 0;
  const to = endLine ?? line ?? 0;
  const owners = [...new Map((data.annotations ?? []).map((a) => [a.owner.type + a.owner.id, a])).values()];

  return (
    <div className="codeview">
      <div ref={scroller} style={{ minWidth: 0 }}>
        <div className="code-head">
          <span className="code ellipsis grow">
            <span className="mute">{data.repoName}/</span>
            {data.path}
          </span>
          <span className="badge code" title={data.commit}>
            @{shortSha(data.commit)}
          </span>
          {!data.isPublished && (
            <span className="badge stale">
              <HistoryIcon size={11} /> {t("code.historical")}
            </span>
          )}
        </div>
        {!data.ok ? (
          <div className="view">
            <div className="notice error">
              <strong>{t("code.unavailable")}</strong>
              <div className="code small" style={{ marginTop: 4 }}>
                {data.reason}
              </div>
            </div>
            <p className="mute small">{t("code.unavailableHelp")}</p>
          </div>
        ) : (
          <div className="code-lines">
            {lines.map((src, i) => {
              const n = i + 1;
              const ann = marks.get(n);
              const hl = n >= from && n <= to;
              const stale = ann?.every((a) => a.evidence.state === "stale");
              return (
                <div key={n} data-line={n} className={`code-line ${hl ? "hl" : ""} ${ann ? "marked" : ""} ${stale ? "stale" : ""}`}>
                  <span
                    className="gut"
                    title={ann?.map((a) => `${a.owner.label} (${a.owner.kind})`).join("\n")}
                    onClick={() => {
                      const a = ann?.[0];
                      if (!a) return;
                      if (a.owner.type === "concept") wb.select({ type: "concept", id: a.owner.id });
                      else if (a.owner.type === "relation") wb.select({ type: "relation", id: a.owner.id });
                      else if (a.owner.type === "connection") wb.select({ type: "connection", id: a.owner.id });
                    }}
                  >
                    {ann ? "◆" : ""}
                  </span>
                  <span className="ln">{n}</span>
                  <span className="src">{highlight(src)}</span>
                </div>
              );
            })}
          </div>
        )}
      </div>
      <aside className="code-side">
        <h3 className="small mute" style={{ margin: "0 0 8px" }}>
          {t("code.linked")}
        </h3>
        {owners.length === 0 && <div className="mute small">{t("common.none")}</div>}
        {owners.map((a) => (
          <button
            key={a.owner.type + a.owner.id}
            className="ev"
            onClick={() => {
              if (a.owner.type === "concept") wb.select({ type: "concept", id: a.owner.id });
              else wb.select({ type: a.owner.type as "relation" | "connection", id: a.owner.id });
              const el = scroller.current?.querySelector(`[data-line="${a.evidence.startLine}"]`);
              el?.scrollIntoView({ block: "center", behavior: "smooth" });
            }}
          >
            <div className="row">
              {a.owner.type === "concept" ? (
                <KindChip kind={a.owner.kind} />
              ) : (
                <span className="badge">{a.owner.type === "connection" ? (a.owner.kind === "http" ? "HTTP" : t("map.event")) : a.owner.kind}</span>
              )}
              <span className={`grow ellipsis ${a.owner.type === "concept" ? "word" : "code small"}`} style={{ fontSize: a.owner.type === "concept" ? 14 : undefined }}>
                {a.owner.label}
              </span>
            </div>
            <div className="row" style={{ marginTop: 3 }}>
              <span className="ev-meta">
                L{a.evidence.startLine} {a.evidence.role}
              </span>
              <span style={{ marginLeft: "auto" }}>
                <StatusBadge status={a.owner.status} freshness={a.evidence.state === "stale" ? "stale" : undefined} />
              </span>
            </div>
          </button>
        ))}
        {(data.symbols?.length ?? 0) > 0 && (
          <>
            <h3 className="small mute" style={{ margin: "18px 0 8px" }}>
              {t("code.symbols")}
            </h3>
            {data.symbols
              .filter((s) => s.kind !== "module")
              .map((s) => (
                <div key={s.id} className="row small" style={{ padding: "2px 0" }}>
                  <button className="rel-other code grow ellipsis" style={{ border: 0, background: "none", color: "var(--shari-2)", cursor: "pointer", textAlign: "left", padding: 0 }} onClick={() => (wb.select({ type: "symbol", id: s.id }), scroller.current?.querySelector(`[data-line="${s.startLine}"]`)?.scrollIntoView({ block: "center", behavior: "smooth" }))}>
                    {s.qualifiedName}
                  </button>
                  {(s.kind === "function" || s.kind === "method" || s.kind === "handler") && (
                    <button className="btn ghost small" title={t("tab.impact")} onClick={() => wb.openImpact(s.id, s.qualifiedName)}>
                      <Radar size={12} />
                    </button>
                  )}
                </div>
              ))}
          </>
        )}
      </aside>
    </div>
  );
}
