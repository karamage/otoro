import { useState } from "react";
import { BookOpenText, ChevronDown, ChevronRight, ClipboardCheck, FolderGit2, GitBranch, History, Layers, Network, Plus, Unplug, Workflow } from "lucide-react";
import { useApi } from "../api";
import { useT } from "../i18n";
import { useWorkbench } from "../store";
import type { ModelData, RepoWithServices, ReviewData } from "../types";
import { Dot, KindChip } from "./common";

function Section({ title, icon, count, children, initiallyOpen = true, action }: { title: string; icon: React.ReactNode; count?: number; children: React.ReactNode; initiallyOpen?: boolean; action?: React.ReactNode }) {
  const [open, setOpen] = useState(initiallyOpen);
  return (
    <div className="side-section">
      <div className="row" style={{ paddingRight: 8 }}>
        <button className="side-head" aria-expanded={open} onClick={() => setOpen(!open)}>
          {open ? <ChevronDown size={13} /> : <ChevronRight size={13} />}
          {icon}
          {title}
          {count !== undefined && <span className="count">{count}</span>}
        </button>
        {action}
      </div>
      {open && children}
    </div>
  );
}

export function Sidebar({ repos, review, onAddRepo, onAnalyze }: { repos: RepoWithServices[]; review: ReviewData | null; onAddRepo: () => void; onAnalyze: (ids: string[]) => void }) {
  const t = useT();
  const wb = useWorkbench();
  const { state, dispatch } = wb;
  const { data: model } = useApi<ModelData>("/api/model");
  const { data: unresolved } = useApi<{ endpoints: unknown[]; references: unknown[] }>("/api/unresolved");
  const [openCtx, setOpenCtx] = useState<Record<string, boolean>>({});
  const filter = state.repoFilter;
  const activeTab = state.groups[state.focus]?.active;

  const inFilter = (repoIds: string[]) => !filter.length || repoIds.some((r) => filter.includes(r));
  const concepts = (model?.concepts ?? []).filter((c) => c.status !== "rejected");
  const contexts = concepts.filter((c) => c.kind === "Context" && (c.status === "accepted" || concepts.some((m) => m.contextId === c.id)));
  const glossary = concepts.filter((c) => c.kind !== "Context" && c.status === "accepted" && inFilter(c.repoIds)).sort((a, b) => a.name.localeCompare(b.name, "ja"));
  const toggleRepo = (id: string) => dispatch({ type: "filter", repoIds: filter.includes(id) ? filter.filter((x) => x !== id) : [...filter, id] });
  const reviewCount = review ? review.counts.candidates + review.counts.connections + review.counts.relations + review.counts.stale : 0;

  const viewItem = (type: "map" | "model" | "review" | "unresolved" | "history", label: string, icon: React.ReactNode, meta?: React.ReactNode) => (
    <button className={`side-item ${activeTab === type ? "active" : ""}`} onClick={() => wb.open(type)} style={{ paddingLeft: 14 }}>
      {icon}
      <span className="grow ellipsis">{label}</span>
      {meta !== undefined && <span className="meta">{meta}</span>}
    </button>
  );

  return (
    <nav className="sidebar" aria-label={t("side.workspace")}>
      <div className="side-section" style={{ paddingTop: 10 }}>
        {viewItem("map", t("tab.map"), <Network size={14} />)}
        {viewItem("model", t("tab.model"), <Workflow size={14} />)}
        {viewItem(
          "review",
          t("side.review"),
          <ClipboardCheck size={14} />,
          review?.counts.stale ? <span style={{ color: "var(--tamago)" }}>⚠ {review.counts.stale} · {reviewCount}</span> : reviewCount,
        )}
        {viewItem("unresolved", t("side.unresolved"), <Unplug size={14} />, unresolved ? unresolved.endpoints.length + unresolved.references.length : undefined)}
        {viewItem("history", t("tab.history"), <History size={14} />)}
      </div>

      <Section
        title={t("side.repos")}
        icon={<FolderGit2 size={13} />}
        count={repos.length}
        action={
          <button className="btn ghost icon small" title={t("app.addRepo")} onClick={onAddRepo}>
            <Plus size={14} />
          </button>
        }
      >
        {filter.length > 0 && (
          <div className="side-filter">
            <span className="grow">{t("side.filter")}</span>
            <button className="btn ghost small" onClick={() => dispatch({ type: "filter", repoIds: [] })}>
              {t("side.clearFilter")}
            </button>
          </div>
        )}
        {repos.map((r) => (
          <div key={r.id} className={`side-item ${activeTab === `repo?id=${r.id}` ? "active" : ""}`} style={{ paddingLeft: 14 }}>
            <input type="checkbox" aria-label={`filter ${r.name}`} checked={filter.includes(r.id)} onChange={() => toggleRepo(r.id)} />
            <Dot status={r.status} title={t(`status.${r.status}`)} />
            <button className="grow ellipsis" style={{ border: 0, background: "none", textAlign: "left", padding: 0, cursor: "pointer", color: "inherit" }} onClick={() => wb.open("repo", { id: r.id }, { state: { title: r.name } })}>
              {r.name}
            </button>
            {r.status === "outdated" || r.status === "failed" ? (
              <button className="btn ghost small" onClick={() => onAnalyze([r.id])} title={t("app.analyze")}>
                <GitBranch size={12} />
              </button>
            ) : (
              <span className="meta code">{r.publishedCommit?.slice(0, 7) ?? "—"}</span>
            )}
          </div>
        ))}
      </Section>

      <Section title={t("side.contexts")} icon={<Layers size={13} />} count={contexts.length}>
        {contexts.map((ctx) => {
          const members = concepts.filter((c) => c.contextId === ctx.id && inFilter(c.repoIds));
          const open = openCtx[ctx.id];
          return (
            <div key={ctx.id}>
              <button className={`side-item ${activeTab === `concept?id=${ctx.id}` ? "active" : ""}`} onClick={() => setOpenCtx({ ...openCtx, [ctx.id]: !open })} onDoubleClick={() => wb.openConcept(ctx.id)}>
                {open ? <ChevronDown size={12} /> : <ChevronRight size={12} />}
                <span className="word grow ellipsis" style={{ fontSize: 14, color: ctx.status === "candidate" ? "var(--sora)" : undefined }}>
                  {ctx.name}
                </span>
                <span className="meta">{members.length}</span>
              </button>
              {open &&
                members.map((m) => (
                  <button key={m.id} className={`side-item side-sub ${state.selection?.id === m.id ? "active" : ""}`} onClick={() => wb.openConcept(m.id)}>
                    <KindChip kind={m.kind} />
                    <span className="word grow ellipsis">{m.name}</span>
                    {m.freshness === "stale" ? <Dot status="stale" /> : <Dot status={m.status} />}
                  </button>
                ))}
            </div>
          );
        })}
      </Section>

      <Section title={t("side.glossary")} icon={<BookOpenText size={13} />} count={glossary.length}>
        {glossary.map((c) => (
          <button key={c.id} className={`side-item ${state.selection?.id === c.id ? "active" : ""}`} onClick={() => wb.openConcept(c.id)} title={c.aliases.join(", ")}>
            <span className="word grow ellipsis" style={{ fontSize: 14 }}>
              {c.name}
            </span>
            <span className="meta code ellipsis" style={{ maxWidth: 110 }}>
              {c.aliases.find((a) => /[a-z]/i.test(a)) ?? ""}
            </span>
          </button>
        ))}
        {!glossary.length && <div className="side-item mute small">{t("common.none")}</div>}
      </Section>
    </nav>
  );
}
