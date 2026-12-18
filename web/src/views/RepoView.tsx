import { useEffect, useState } from "react";
import { FolderOpen, FolderSearch, Play, Plus, Trash2 } from "lucide-react";
import { api, useApi } from "../api";
import { isDesktop, pickDirectory } from "../desktop";
import { useT } from "../i18n";
import { useWorkbench, type Tab } from "../store";
import type { RepoWithServices, Service } from "../types";
import { Dot, shortSha, useAction } from "../components/common";

const splitList = (s: string) => s.split(/[\s,]+/).map((x) => x.trim()).filter(Boolean);

export function RepoView({ tab }: { tab: Tab }) {
  const t = useT();
  const wb = useWorkbench();
  const run = useAction();
  const id = tab.params.id as string;
  const { data: repos } = useApi<RepoWithServices[]>("/api/repos");
  const { data: snapshots } = useApi<any[]>(`/api/repos/${id}/snapshots`);
  const { data: excluded } = useApi<{ path: string; reason: string }[]>(`/api/repos/${id}/excluded`);
  const { data: files } = useApi<{ path: string }[]>(`/api/repos/${id}/files`);
  const repo = repos?.find((r) => r.id === id);
  const [form, setForm] = useState<{ name: string; ref: string; include: string; exclude: string } | null>(null);
  const [relocate, setRelocate] = useState("");
  const [removal, setRemoval] = useState<any>(null);
  const [fileQ, setFileQ] = useState("");

  useEffect(() => {
    if (repo) setForm({ name: repo.name, ref: repo.ref ?? "", include: repo.include.join(", "), exclude: repo.exclude.join(", ") });
  }, [repo?.id, repo?.analyzedAt, repo?.name]); // eslint-disable-line react-hooks/exhaustive-deps

  if (!repos) return <div className="view mute">{t("common.loading")}</div>;
  if (!repo) return <div className="view empty">{t("common.none")}</div>;

  const excludedByReason = new Map<string, string[]>();
  for (const e of excluded ?? []) excludedByReason.set(e.reason, [...(excludedByReason.get(e.reason) ?? []), e.path]);

  return (
    <div className="view">
      <div className="view-head">
        <Dot status={repo.status} />
        <h2 className="view-title">{repo.name}</h2>
        <span className="badge">{t(`status.${repo.status}`)}</span>
        <span className="code mute small">
          {repo.ref} @ {shortSha(repo.publishedCommit)}
        </span>
        <div className="row" style={{ marginLeft: "auto" }}>
          <button className="btn primary" onClick={() => run(() => api.post("/api/analyze", { repoIds: [id] }))}>
            <Play size={13} /> {t("app.analyze")}
          </button>
          <button className="btn" onClick={() => run(() => api.post("/api/analyze", { repoIds: [id], full: true }))}>
            {t("repo.full")}
          </button>
        </div>
      </div>
      <div className="code small mute">{repo.path}</div>
      {repo.lastError && <div className="notice error" style={{ marginTop: 10 }}>{repo.lastError}</div>}
      {repo.status === "unreachable" && (
        <div className="notice warn" style={{ marginTop: 10 }}>
          {t("repo.unreachable")}
          <div className="row" style={{ marginTop: 6 }}>
            <input className="input code grow" placeholder="/new/path" value={relocate} onChange={(e) => setRelocate(e.target.value)} />
            {isDesktop() && (
              <button
                type="button"
                className="btn"
                onClick={async () => {
                  const dir = await pickDirectory(t("act.relocate"));
                  if (dir) setRelocate(dir);
                }}
              >
                <FolderOpen size={14} /> {t("desktop.browse")}
              </button>
            )}
            <button className="btn" disabled={!relocate} onClick={() => run(() => api.post(`/api/repos/${id}/relocate`, { path: relocate }), "✓")}>
              {t("act.relocate")}
            </button>
          </div>
        </div>
      )}

      <div className="section">
        <h3>{t("repo.services")}</h3>
        {repo.services.map((s) => (
          <ServiceRow key={s.id} s={s} />
        ))}
        <button className="btn small" onClick={() => run(() => api.post(`/api/repos/${id}/services`, { name: `service-${repo.services.length + 1}`, rootDir: "", hosts: [], bus: null }))}>
          <Plus size={13} /> {t("repo.addService")}
        </button>
      </div>

      {form && (
        <form
          className="section"
          onSubmit={(e) => {
            e.preventDefault();
            run(() => api.patch(`/api/repos/${id}`, { name: form.name, ref: form.ref, include: splitList(form.include), exclude: splitList(form.exclude) }), t("act.save"));
          }}
        >
          <h3>{t("repo.settings")}</h3>
          <div className="row" style={{ alignItems: "flex-start" }}>
            <label className="field grow">
              <span>{t("repo.name")}</span>
              <input className="input" value={form.name} onChange={(e) => setForm({ ...form, name: e.target.value })} />
            </label>
            <label className="field grow">
              <span>{t("repo.ref")}</span>
              <input className="input code" value={form.ref} onChange={(e) => setForm({ ...form, ref: e.target.value })} />
            </label>
          </div>
          <div className="row" style={{ alignItems: "flex-start" }}>
            <label className="field grow">
              <span>{t("repo.include")}</span>
              <input className="input code" value={form.include} onChange={(e) => setForm({ ...form, include: e.target.value })} />
            </label>
            <label className="field grow">
              <span>{t("repo.exclude")}</span>
              <input className="input code" value={form.exclude} onChange={(e) => setForm({ ...form, exclude: e.target.value })} />
            </label>
          </div>
          <button className="btn" type="submit">
            {t("act.save")}
          </button>
        </form>
      )}

      <div className="section">
        <h3>{t("repo.runs")}</h3>
        <table className="grid">
          <thead>
            <tr>
              <th />
              <th>commit</th>
              <th>mode</th>
              <th>files</th>
              <th>started</th>
              <th />
            </tr>
          </thead>
          <tbody>
            {(snapshots ?? []).map((s) => (
              <tr key={s.id}>
                <td>
                  <Dot status={s.status === "success" ? "ready" : s.status === "cancelled" ? "outdated" : "failed"} title={s.status} />
                </td>
                <td className="code">{shortSha(s.commit)}</td>
                <td className="mute">{s.mode}</td>
                <td className="mute small">
                  {s.stats?.files ?? "—"} {s.stats?.reused !== undefined ? `(${s.stats.reused} cached)` : ""}
                </td>
                <td className="mute small">{new Date(s.startedAt).toLocaleString()}</td>
                <td className="small" style={{ color: "#ffc9ce" }}>
                  {s.errors?.slice(0, 2).map((e: any, i: number) => (
                    <div key={i} className="code">
                      {e.path}
                      {e.line ? `:${e.line}` : ""} {e.message}
                    </div>
                  ))}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>

      <div className="section">
        <h3>
          <FolderSearch size={14} /> {t("repo.files")} <span className="mute">{files?.length ?? 0}</span>
        </h3>
        <input className="input code" placeholder="filter…" value={fileQ} onChange={(e) => setFileQ(e.target.value)} style={{ marginBottom: 6 }} />
        <div className="list" style={{ maxHeight: 260, overflow: "auto" }}>
          {(files ?? [])
            .filter((f) => !fileQ || f.path.includes(fileQ))
            .slice(0, 300)
            .map((f) => (
              <button key={f.path} className="list-row code small" style={{ padding: "4px 12px" }} onClick={() => wb.openCode(id, f.path)}>
                {f.path}
              </button>
            ))}
        </div>
      </div>

      <div className="section">
        <h3>
          {t("repo.excluded")} <span className="mute">{excluded?.length ?? 0}</span>
        </h3>
        {[...excludedByReason].map(([reason, paths]) => (
          <details key={reason} style={{ marginBottom: 4 }}>
            <summary className="small">
              <span className="code">{reason}</span> <span className="mute">{paths.length}</span>
            </summary>
            <div className="code tiny mute" style={{ paddingLeft: 16 }}>
              {paths.slice(0, 200).map((p) => (
                <div key={p}>{p}</div>
              ))}
            </div>
          </details>
        ))}
      </div>

      <div className="section">
        <h3 style={{ color: "#ffb3ba" }}>{t("act.remove")}</h3>
        {!removal ? (
          <button className="btn reject" onClick={async () => setRemoval(await api.get(`/api/repos/${id}/removal-impact`))}>
            <Trash2 size={14} /> {t("act.remove")}
          </button>
        ) : (
          <div className="notice error">
            <div>{t("repo.removeConfirm")}</div>
            <ul className="small" style={{ margin: "6px 0" }}>
              <li>
                {t("repo.impactConnections")}: {removal.connections} ({removal.acceptedConnections} {t("status.accepted")})
              </li>
              <li>
                {t("repo.impactRealizations")}: {removal.acceptedRealizations}
              </li>
              <li>
                {t("repo.impactEvidence")}: {removal.evidence}
              </li>
            </ul>
            <div className="actions">
              <button className="btn" onClick={() => setRemoval(null)}>
                {t("common.close")}
              </button>
              <button
                className="btn reject"
                onClick={async () => {
                  const r = await run(() => api.del(`/api/repos/${id}`), `${repo.name} ✓`);
                  if (r) wb.dispatch({ type: "close", id: tab.id });
                }}
              >
                <Trash2 size={14} /> {t("act.remove")}
              </button>
            </div>
          </div>
        )}
      </div>
    </div>
  );
}

function ServiceRow({ s }: { s: Service }) {
  const t = useT();
  const run = useAction();
  const [f, setF] = useState({ name: s.name, root: s.rootDir, hosts: s.hosts.join(", "), bus: s.bus ?? "" });
  const dirty = f.name !== s.name || f.root !== s.rootDir || f.hosts !== s.hosts.join(", ") || f.bus !== (s.bus ?? "");
  return (
    <div className="row" style={{ alignItems: "flex-end", marginBottom: 8, flexWrap: "wrap" }}>
      <label className="field" style={{ width: 150, marginBottom: 0 }}>
        <span>{t("repo.name")}</span>
        <input className="input" value={f.name} onChange={(e) => setF({ ...f, name: e.target.value })} />
      </label>
      <label className="field" style={{ width: 120, marginBottom: 0 }}>
        <span>root</span>
        <input className="input code" value={f.root} placeholder="(repo)" onChange={(e) => setF({ ...f, root: e.target.value })} />
      </label>
      <label className="field grow" style={{ marginBottom: 0 }}>
        <span>{t("repo.hosts")}</span>
        <input className="input code" value={f.hosts} onChange={(e) => setF({ ...f, hosts: e.target.value })} />
      </label>
      <label className="field" style={{ width: 140, marginBottom: 0 }}>
        <span>{t("repo.bus")}</span>
        <input className="input code" value={f.bus} onChange={(e) => setF({ ...f, bus: e.target.value })} />
      </label>
      <button className="btn" disabled={!dirty} onClick={() => run(() => api.patch(`/api/services/${s.id}`, { name: f.name, rootDir: f.root, hosts: splitList(f.hosts), bus: f.bus.trim() || null }), t("act.save"))}>
        {t("act.save")}
      </button>
    </div>
  );
}
