import { useState } from "react";
import { FolderOpen } from "lucide-react";
import { api } from "../api";
import { isDesktop, pickDirectory } from "../desktop";
import { pickLang, useLocale, useT } from "../i18n";
import { useWorkbench } from "../store";
import type { Repo } from "../types";
import { useToast } from "./common";

const split = (s: string) => s.split(/[\s,]+/).map((x) => x.trim()).filter(Boolean);

export function AddRepoDialog({ onClose }: { onClose: () => void }) {
  const t = useT();
  const locale = useLocale();
  const toast = useToast();
  const wb = useWorkbench();
  const [form, setForm] = useState({ path: "", name: "", ref: "", hosts: "", bus: "", include: "", exclude: "" });
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const set = (k: keyof typeof form) => (e: React.ChangeEvent<HTMLInputElement>) => setForm({ ...form, [k]: e.target.value });

  const submit = async (e: React.FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setError(null);
    try {
      const r = await api.post<{ repo: Repo; existing: boolean; reconnectCandidate?: Repo }>("/api/repos", {
        path: form.path.trim(),
        name: form.name.trim() || undefined,
        ref: form.ref.trim() || undefined,
        hosts: split(form.hosts),
        bus: form.bus.trim() || null,
        include: split(form.include),
        exclude: split(form.exclude),
      });
      if (r.existing) toast("info", `${r.repo.name}: already registered`);
      else toast("ok", `${r.repo.name} ✓`);
      if (r.reconnectCandidate) toast("info", `${r.reconnectCandidate.name} → ${t("act.relocate")}?`);
      wb.open("repo", { id: r.repo.id }, { state: { title: r.repo.name } });
      onClose();
    } catch (err) {
      setError(pickLang((err as Error).message, locale));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="overlay" onMouseDown={(e) => e.target === e.currentTarget && onClose()} onKeyDown={(e) => e.key === "Escape" && onClose()}>
      <form className="dialog" onSubmit={submit}>
        <h2>{t("app.addRepo")}</h2>
        <p className="mute small" style={{ marginTop: -6 }}>
          {t("repo.readonly")}
        </p>
        <label className="field">
          <span>
            {t("repo.path")} <span className="mute">({t("common.required")})</span>
          </span>
          <div className="row">
            <input className="input code grow" autoFocus required value={form.path} onChange={set("path")} placeholder="/Users/you/src/orders" />
            {isDesktop() && (
              <button
                type="button"
                className="btn"
                onClick={async () => {
                  const dir = await pickDirectory(t("app.addRepo"));
                  if (dir) setForm((f) => ({ ...f, path: dir }));
                }}
              >
                <FolderOpen size={14} /> {t("desktop.browse")}
              </button>
            )}
          </div>
        </label>
        <div className="row" style={{ alignItems: "flex-start" }}>
          <label className="field grow">
            <span>{t("repo.name")}</span>
            <input className="input" value={form.name} onChange={set("name")} />
          </label>
          <label className="field grow">
            <span>{t("repo.ref")}</span>
            <input className="input code" value={form.ref} onChange={set("ref")} placeholder="main" />
          </label>
        </div>
        <label className="field">
          <span>{t("repo.hosts")}</span>
          <input className="input code" value={form.hosts} onChange={set("hosts")} placeholder="https://orders.example.test" />
        </label>
        <label className="field">
          <span>{t("repo.bus")}</span>
          <input className="input code" value={form.bus} onChange={set("bus")} placeholder="commerce" />
        </label>
        <div className="row" style={{ alignItems: "flex-start" }}>
          <label className="field grow">
            <span>{t("repo.include")}</span>
            <input className="input code" value={form.include} onChange={set("include")} placeholder="src" />
          </label>
          <label className="field grow">
            <span>{t("repo.exclude")}</span>
            <input className="input code" value={form.exclude} onChange={set("exclude")} placeholder="**/legacy/**" />
          </label>
        </div>
        {error && <div className="notice error">{error}</div>}
        <div className="actions" style={{ justifyContent: "flex-end" }}>
          <button type="button" className="btn" onClick={onClose}>
            {t("common.close")}
          </button>
          <button type="submit" className="btn primary" disabled={busy || !form.path.trim()}>
            {t("repo.add")}
          </button>
        </div>
      </form>
    </div>
  );
}
