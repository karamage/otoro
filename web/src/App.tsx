import { useContext, useEffect, useState } from "react";
import { ArrowLeft, ArrowRight, Columns2, Download, Languages, PanelRight, Play, Plus, Search, Square, X } from "lucide-react";
import { api, useApi, useServerEvents } from "./api";
import { LocaleContext, useT } from "./i18n";
import { useWorkbench, type Tab } from "./store";
import type { Info, RepoWithServices, Progress, AnalysisResult, ReviewData } from "./types";
import { Sidebar } from "./components/Sidebar";
import { Inspector } from "./components/Inspector";
import { BottomPanel } from "./components/BottomPanel";
import { Palette } from "./components/Palette";
import { AddRepoDialog } from "./components/AddRepoDialog";
import { useAction } from "./components/common";
import { RepoMapView } from "./views/RepoMapView";
import { DomainModelView } from "./views/DomainModelView";
import { ConceptView } from "./views/ConceptView";
import { CodeView } from "./views/CodeView";
import { ImpactView } from "./views/ImpactView";
import { ReviewView } from "./views/ReviewView";
import { ConnectionView } from "./views/ConnectionView";
import { RepoView } from "./views/RepoView";
import { UnresolvedView } from "./views/UnresolvedView";
import { HistoryView } from "./views/HistoryView";
import { WelcomeView } from "./views/WelcomeView";

export function Logo({ size }: { size?: number }) {
  return (
    <svg className="brand-mark" viewBox="0 0 64 64" aria-hidden style={size ? { width: size, height: size } : undefined}>
      <path d="M8 38c6-15 40-19 46-6 2 5-3 10-12 12-11 2-28 3-34-6z" fill="#F2A0A6" />
      <path d="M15 36c8-4 20-6 31-5M17 41c9-2 18-3 28-3" stroke="#FBE3E5" strokeWidth="2.6" fill="none" strokeLinecap="round" />
      <rect x="10" y="45" width="44" height="9" rx="4.5" fill="#ECE7DE" />
    </svg>
  );
}

export function App() {
  const t = useT();
  const { locale, setLocale } = useContext(LocaleContext);
  const wb = useWorkbench();
  const { state, dispatch } = wb;
  const run = useAction();
  const { data: info } = useApi<Info>("/api/info");
  const { data: repos } = useApi<RepoWithServices[]>("/api/repos");
  const { data: review } = useApi<ReviewData>("/api/review");
  const [palette, setPalette] = useState(false);
  const [addRepo, setAddRepo] = useState(false);
  const [running, setRunning] = useState(false);
  const [progress, setProgress] = useState<Record<string, Progress>>({});
  const [results, setResults] = useState<AnalysisResult[]>([]);

  useEffect(() => {
    api.get<{ running: boolean; progress: Record<string, Progress>; results: AnalysisResult[] }>("/api/analysis").then((a) => {
      setRunning(a.running);
      setProgress(a.progress);
      setResults(a.results);
    });
  }, []);

  useServerEvents((event, data) => {
    if (event === "progress") setProgress((p) => ({ ...p, [data.repoId]: data }));
    if (event === "analysis") {
      setRunning(data.running);
      if (data.running) {
        setProgress({});
        dispatch({ type: "panel", open: true });
      }
      if (data.results) setResults(data.results);
    }
  });

  useEffect(() => {
    if (info?.name) document.title = `${info.name} — 大トロ`;
  }, [info?.name]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const mod = e.metaKey || e.ctrlKey;
      if (mod && e.key.toLowerCase() === "k") {
        e.preventDefault();
        setPalette(true);
      } else if (mod && e.key === "\\") {
        e.preventDefault();
        dispatch({ type: "toggleSplit" });
      } else if (e.altKey && e.key === "ArrowLeft") {
        dispatch({ type: "back" });
      } else if (e.altKey && e.key === "ArrowRight") {
        dispatch({ type: "forward" });
      } else if (mod && e.key.toLowerCase() === "j") {
        e.preventDefault();
        dispatch({ type: "panel" });
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [dispatch]);

  const analyze = (repoIds?: string[]) => run(() => api.post("/api/analyze", { repoIds }));
  const hasRepos = (repos?.length ?? 0) > 0;

  return (
    <div className="shell">
      <header className="topbar">
        <div className="brand">
          <Logo />
          <span className="brand-name">大トロ</span>
          <span className="brand-ws ellipsis" title={info?.dir}>
            {info?.name}
          </span>
        </div>
        <div className="nav-buttons">
          <button className="btn ghost icon" title={`${t("app.back")} (Alt+←)`} disabled={state.cursor <= 0} onClick={() => dispatch({ type: "back" })}>
            <ArrowLeft size={16} />
          </button>
          <button className="btn ghost icon" title={`${t("app.forward")} (Alt+→)`} disabled={state.cursor >= state.history.length - 1} onClick={() => dispatch({ type: "forward" })}>
            <ArrowRight size={16} />
          </button>
        </div>
        <button className="searchbox" onClick={() => setPalette(true)} aria-label={t("app.search")}>
          <Search size={15} />
          <span className="grow ellipsis" style={{ textAlign: "left" }}>
            {t("app.search")}
          </span>
          <span className="kbd">⌘K</span>
        </button>
        <div className="row">
          {running ? (
            <button className="btn" onClick={() => run(() => api.post("/api/analyze/cancel"))}>
              <Square size={13} /> {t("app.cancel")}
            </button>
          ) : (
            <button className="btn primary" disabled={!hasRepos} onClick={() => analyze(state.repoFilter.length ? state.repoFilter : undefined)}>
              <Play size={13} /> {state.repoFilter.length ? t("app.analyze") : t("app.analyzeAll")}
            </button>
          )}
          <button className="btn icon" title={t("app.addRepo")} onClick={() => setAddRepo(true)}>
            <Plus size={16} />
          </button>
          <a className="btn icon" title={t("app.export")} href="/api/export" download>
            <Download size={15} />
          </a>
          <button className="btn ghost icon" title={t("app.lang")} onClick={() => setLocale(locale === "ja" ? "en" : "ja")}>
            <Languages size={16} />
          </button>
          <button className="btn ghost icon" title={t("app.split")} onClick={() => dispatch({ type: "toggleSplit" })}>
            <Columns2 size={16} />
          </button>
          <button className="btn ghost icon" title="Inspector" onClick={() => dispatch({ type: "inspector" })}>
            <PanelRight size={16} />
          </button>
        </div>
      </header>

      <div className="main">
        <Sidebar repos={repos ?? []} review={review} onAddRepo={() => setAddRepo(true)} onAnalyze={analyze} />
        <div className="workbench">
          {!hasRepos && repos ? (
            <div className="group">
              <div className="tab-body">
                <WelcomeView onAdd={() => setAddRepo(true)} />
              </div>
            </div>
          ) : (
            state.groups.map((g, gi) => (
              <div key={gi} className={`group ${state.focus === gi && state.groups.length > 1 ? "focused" : ""}`} onMouseDown={() => state.focus !== gi && dispatch({ type: "focusGroup", group: gi })}>
                <div className="tabbar" role="tablist">
                  {g.tabIds.map((id) => (
                    <TabButton key={id} tab={state.tabs[id]} active={g.active === id} />
                  ))}
                  {state.groups.length > 1 && (
                    <div className="tab-actions">
                      <button className="btn ghost icon" title={t("app.unsplit")} onClick={() => dispatch({ type: "toggleSplit" })}>
                        <X size={14} />
                      </button>
                    </div>
                  )}
                </div>
                <div className="tab-body">{g.active && state.tabs[g.active] ? <TabContent key={g.active} tab={state.tabs[g.active]} /> : <WelcomeView compact onAdd={() => setAddRepo(true)} />}</div>
              </div>
            ))
          )}
        </div>
        <Inspector />
      </div>

      <BottomPanel running={running} progress={progress} results={results} repos={repos ?? []} onRetry={(ids) => analyze(ids)} />
      {palette && <Palette onClose={() => setPalette(false)} />}
      {addRepo && <AddRepoDialog onClose={() => setAddRepo(false)} />}
    </div>
  );
}

function tabTitle(tab: Tab, t: (k: string) => string): string {
  switch (tab.type) {
    case "map":
      return t("tab.map");
    case "model":
      return t("tab.model");
    case "review":
      return t("tab.review");
    case "unresolved":
      return t("tab.unresolved");
    case "history":
      return t("tab.history");
    case "welcome":
      return "大トロ";
    case "impact":
      return `${t("tab.impact")}: ${tab.params.name ?? ""}`;
    case "code":
      return tab.params.path?.split("/").pop() ?? "code";
    default:
      return tab.state.title ?? tab.params.title ?? tab.type;
  }
}

function TabButton({ tab, active }: { tab: Tab; active: boolean }) {
  const t = useT();
  const { dispatch } = useWorkbench();
  const title = tabTitle(tab, t);
  return (
    <div
      className={`tab ${active ? "active" : ""}`}
      role="tab"
      aria-selected={active}
      tabIndex={0}
      title={tab.type === "code" ? `${tab.params.path}${tab.params.commit ? "@" + String(tab.params.commit).slice(0, 7) : ""}` : title}
      onClick={() => dispatch({ type: "activate", id: tab.id })}
      onKeyDown={(e) => e.key === "Enter" && dispatch({ type: "activate", id: tab.id })}
      onAuxClick={(e) => e.button === 1 && dispatch({ type: "close", id: tab.id })}
    >
      <span className={`ellipsis ${tab.type === "concept" || tab.type === "impact" ? "word" : ""}`}>{title}</span>
      <button
        className="x"
        aria-label="close"
        onClick={(e) => {
          e.stopPropagation();
          dispatch({ type: "close", id: tab.id });
        }}
      >
        <X size={13} />
      </button>
    </div>
  );
}

function TabContent({ tab }: { tab: Tab }) {
  switch (tab.type) {
    case "map":
      return <RepoMapView tab={tab} />;
    case "model":
      return <DomainModelView tab={tab} />;
    case "concept":
      return <ConceptView tab={tab} />;
    case "code":
      return <CodeView tab={tab} />;
    case "impact":
      return <ImpactView tab={tab} />;
    case "review":
      return <ReviewView tab={tab} />;
    case "connection":
      return <ConnectionView tab={tab} />;
    case "repo":
      return <RepoView tab={tab} />;
    case "unresolved":
      return <UnresolvedView tab={tab} />;
    case "history":
      return <HistoryView />;
    default:
      return <WelcomeView compact onAdd={() => {}} />;
  }
}
