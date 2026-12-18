import { useApi } from "../api";
import { useT } from "../i18n";
import { useWorkbench, type Tab } from "../store";
import type { Endpoint } from "../types";
import { useRepoNames } from "../components/Inspector";

interface UnresolvedData {
  endpoints: Endpoint[];
  references: { repoId: string; path: string; line: number | null; kind: string; detail: string; reason: string }[];
}

export function UnresolvedView({ tab }: { tab: Tab }) {
  const t = useT();
  const wb = useWorkbench();
  const repoName = useRepoNames();
  const filter = wb.state.repoFilter;
  const { data } = useApi<UnresolvedData>("/api/unresolved");
  if (!data) return <div className="view mute">{t("common.loading")}</div>;
  const inFilter = (r: string) => !filter.length || filter.includes(r);
  const eps = data.endpoints.filter((e) => inFilter(e.repoId));
  const refs = data.references.filter((r) => inFilter(r.repoId));
  const groups = ["config-missing", "ambiguous", "no-match", "unresolved"] as const;
  return (
    <div className="view" style={{ maxWidth: 1180 }}>
      <div className="view-head">
        <h2 className="view-title">{t("tab.unresolved")}</h2>
        <span className="mute">{t("unresolved.lead")}</span>
      </div>
      {!eps.length && !refs.length && <div className="empty">{t("unresolved.empty")}</div>}
      {groups.map((g) => {
        const items = eps.filter((e) => e.status === g);
        if (!items.length) return null;
        return (
          <div key={g} className="section">
            <h3>
              {t(`unresolved.${g}`)} <span className="mute">{items.length}</span>
            </h3>
            <table className="grid">
              <tbody>
                {items.map((e) => {
                  const o = e.occurrences[0];
                  return (
                    <tr key={e.id} className="clickable" tabIndex={0} onClick={() => o && wb.openCode(e.repoId, o.path, { line: o.line, endLine: o.endLine, commit: o.commit })}>
                      <td style={{ width: 120 }}>{repoName(e.repoId)}</td>
                      <td className="code small" style={{ width: 120 }}>
                        {e.kind}
                      </td>
                      <td className="code">{e.key ?? e.url ?? e.topic ?? "?"}</td>
                      <td className="mute small">{e.reason}</td>
                      <td className="code tiny mute">{o ? `${o.path}:${o.line}` : ""}</td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        );
      })}
      {refs.length > 0 && (
        <div className="section">
          <h3>
            {t("unresolved.references")} <span className="mute">{refs.length}</span>
          </h3>
          <table className="grid">
            <tbody>
              {refs.map((r, i) => (
                <tr key={i} className="clickable" tabIndex={0} onClick={() => wb.openCode(r.repoId, r.path, { line: r.line ?? undefined })}>
                  <td style={{ width: 120 }}>{repoName(r.repoId)}</td>
                  <td className="code small" style={{ width: 120 }}>
                    {r.kind}
                  </td>
                  <td className="code">{r.detail}</td>
                  <td className="mute small">{r.reason}</td>
                  <td className="code tiny mute">
                    {r.path}:{r.line}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      {void tab}
    </div>
  );
}
