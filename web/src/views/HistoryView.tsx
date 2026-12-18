import { useApi } from "../api";
import { useT } from "../i18n";
import { useWorkbench } from "../store";
import type { RevisionRecord } from "../types";

function describe(h: RevisionRecord): string {
  const pick = (v: unknown) => (v && typeof v === "object" ? ((v as any).name ?? (v as any).contract ?? (v as any).type ?? "") : "");
  return pick(h.after) || pick(h.before) || h.targetId.slice(0, 10);
}

export function HistoryView() {
  const t = useT();
  const wb = useWorkbench();
  const { data } = useApi<RevisionRecord[]>("/api/history/recent?limit=200");
  const open = (h: RevisionRecord) => {
    if (h.targetType === "concept") wb.openConcept(h.targetId);
    else if (h.targetType === "connection") wb.openConnection(h.targetId);
    else if (h.targetType === "relation") wb.select({ type: "relation", id: h.targetId });
    else if (h.targetType === "repo") wb.open("repo", { id: h.targetId });
  };
  return (
    <div className="view">
      <div className="view-head">
        <h2 className="view-title">{t("tab.history")}</h2>
        <span className="mute">{t("history.lead")}</span>
      </div>
      <table className="grid">
        <thead>
          <tr>
            <th>{t("history.when")}</th>
            <th>{t("history.target")}</th>
            <th>{t("history.op")}</th>
            <th>{t("history.actor")}</th>
            <th>{t("common.reason")}</th>
          </tr>
        </thead>
        <tbody>
          {(data ?? []).map((h) => (
            <tr key={h.id} className="clickable" tabIndex={0} onClick={() => open(h)} onKeyDown={(e) => e.key === "Enter" && open(h)}>
              <td className="mute small" style={{ whiteSpace: "nowrap" }}>
                {new Date(h.at).toLocaleString()}
              </td>
              <td>
                <span className="mute tiny">{h.targetType}</span> <span className={h.targetType === "concept" ? "word" : "code small"}>{describe(h)}</span>
              </td>
              <td className="code small" style={{ color: h.op === "accept" ? "var(--wasabi)" : h.op === "reject" || h.op === "unlink" ? "#ffb3ba" : h.op.includes("stale") || h.op === "reproposed" ? "var(--tamago)" : undefined }}>
                {h.op}
              </td>
              <td className="mute small">{h.actor}</td>
              <td className="mute small">{h.reason}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}
