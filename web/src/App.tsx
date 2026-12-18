import { useContext, useEffect, useId, useRef, useState } from "react";
import { ArrowLeft, ArrowRight, ChevronDown, Columns2, Download, FolderOpen, FolderPlus, Languages, PanelRight, Play, Plus, Search, Sparkles, Square, X } from "lucide-react";
import { api, useApi, useServerEvents } from "./api";
import { isDesktop, isMacDesktop, openWorkspace, saveDownload, startWindowDrag, toggleWindowZoom } from "./desktop";
import { LocaleContext, useT } from "./i18n";
import { useWorkbench, type Tab } from "./store";
import type { Info, RepoWithServices, Progress, AnalysisResult, ReviewData } from "./types";
import { Sidebar } from "./components/Sidebar";
import { Inspector } from "./components/Inspector";
import { BottomPanel } from "./components/BottomPanel";
import { Palette } from "./components/Palette";
import { AddRepoDialog } from "./components/AddRepoDialog";
import { useAction, useToast } from "./components/common";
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
  const uid = useId().replace(/:/g, "");
  const id = (name: string) => `${uid}-${name}`;
  return (
    <svg className="brand-mark" viewBox="0 0 128 128" fill="none" aria-hidden style={size ? { width: size, height: size } : undefined}>
      <defs>
        <linearGradient id={id("bg")} x1="14" y1="4" x2="114" y2="124" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#24304B" />
          <stop offset="48%" stopColor="#151C2D" />
          <stop offset="100%" stopColor="#0B0F19" />
        </linearGradient>
        <radialGradient id={id("glow")} cx="50%" cy="46%" r="50%">
          <stop offset="0%" stopColor="#F2A0A6" stopOpacity="0.26" />
          <stop offset="58%" stopColor="#F2A0A6" stopOpacity="0.05" />
          <stop offset="100%" stopColor="#F2A0A6" stopOpacity="0" />
        </radialGradient>
        <linearGradient id={id("bevel")} x1="6" y1="4" x2="122" y2="124" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#FDE5E7" stopOpacity="0.38" />
          <stop offset="42%" stopColor="#7DB2E8" stopOpacity="0.16" />
          <stop offset="100%" stopColor="#FFFFFF" stopOpacity="0.06" />
        </linearGradient>
        <linearGradient id={id("shari")} x1="56" y1="64" x2="68" y2="96" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#FAF6EF" />
          <stop offset="56%" stopColor="#EDE7DB" />
          <stop offset="86%" stopColor="#D5CCBE" />
          <stop offset="100%" stopColor="#C2B8A8" />
        </linearGradient>
        <linearGradient id={id("base")} x1="20" y1="30" x2="108" y2="82" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#FFD6DA" />
          <stop offset="32%" stopColor="#F7A2AA" />
          <stop offset="72%" stopColor="#E47784" />
          <stop offset="100%" stopColor="#C45160" />
        </linearGradient>
        <linearGradient id={id("sashi")} x1="64" y1="32" x2="64" y2="82" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#FFF9FA" stopOpacity="0.96" />
          <stop offset="62%" stopColor="#FEE6E9" stopOpacity="0.92" />
          <stop offset="100%" stopColor="#F7CBD0" stopOpacity="0.80" />
        </linearGradient>
        <linearGradient id={id("side")} x1="64" y1="64" x2="64" y2="82" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#8C2334" stopOpacity="0.24" />
          <stop offset="100%" stopColor="#6B1624" stopOpacity="0.40" />
        </linearGradient>
        <linearGradient id={id("sheen")} x1="28" y1="36" x2="92" y2="54" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#FFFFFF" stopOpacity="0.44" />
          <stop offset="55%" stopColor="#FFFFFF" stopOpacity="0.10" />
          <stop offset="100%" stopColor="#FFFFFF" stopOpacity="0" />
        </linearGradient>
        <clipPath id={id("shari-clip")}>
          <path d="M33 72 C33 67, 42 65, 65 65 C88 65, 96 67, 96 72 L94 84 C92.5 91, 82 94.5, 65 94.5 C48 94.5, 37 91, 35 84 Z" />
        </clipPath>
        <clipPath id={id("neta-clip")}>
          <path d="M16 74 C15 62, 22 49, 36 42 C52 34, 72 32, 91 38 C105 42, 114 53, 114 66 C114 74, 108 80, 99 80 C90 80, 82 77, 74 76 C60 74, 48 75, 36 79 C26 82, 17 81, 16 74 Z" />
        </clipPath>
      </defs>
      <rect x="2" y="2" width="124" height="124" rx="28" fill={`url(#${id("bg")})`} />
      <rect x="2" y="2" width="124" height="124" rx="28" fill={`url(#${id("glow")})`} />
      <g fill="#7DB2E8" opacity="0.10">
        <circle cx="24" cy="22" r="1.15" /><circle cx="44" cy="22" r="1.15" /><circle cx="64" cy="22" r="1.15" /><circle cx="84" cy="22" r="1.15" /><circle cx="104" cy="22" r="1.15" />
        <circle cx="24" cy="106" r="1.15" /><circle cx="44" cy="106" r="1.15" /><circle cx="64" cy="106" r="1.15" /><circle cx="84" cy="106" r="1.15" /><circle cx="104" cy="106" r="1.15" />
      </g>
      <g transform="rotate(-9 64 64) translate(0 4)">
        <ellipse cx="64" cy="95.5" rx="43" ry="6.8" fill="#04070E" opacity="0.78" />
        <g clipPath={`url(#${id("shari-clip")})`}>
          <path d="M33 72 C33 67, 42 65, 65 65 C88 65, 96 67, 96 72 L94 84 C92.5 91, 82 94.5, 65 94.5 C48 94.5, 37 91, 35 84 Z" fill={`url(#${id("shari")})`} />
          <path d="M28 71 C40 76.5, 53 78, 65 78 C77 78, 90 76.5, 100 71 L100 80 C88 85, 76 86.5, 65 86.5 C53 86.5, 41 85, 28 80 Z" fill="#5D484B" opacity="0.30" />
          <path d="M43 90.5 C53 92.6, 76 92.6, 86 90.2" stroke="#FFFFFF" strokeWidth="1.5" strokeLinecap="round" opacity="0.42" />
        </g>
        <g clipPath={`url(#${id("neta-clip")})`}>
          <path d="M16 74 C15 62, 22 49, 36 42 C52 34, 72 32, 91 38 C105 42, 114 53, 114 66 C114 74, 108 80, 99 80 C90 80, 82 77, 74 76 C60 74, 48 75, 36 79 C26 82, 17 81, 16 74 Z" fill={`url(#${id("base")})`} />
          <path d="M24.5 83 C28.5 66, 35 52, 45.5 37 L50.2 36.5 C40.2 51.5, 34.5 65.5, 30.8 83 Z" fill={`url(#${id("sashi")})`} />
          <path d="M43.5 81 C48.5 63, 56 48, 67.5 33 L72.8 33.5 C61.8 48.5, 55 63.5, 50.2 81 Z" fill={`url(#${id("sashi")})`} />
          <path d="M63.5 79.5 C69 63, 77 49, 87.5 35.5 L92.5 37.5 C82.5 50.5, 75.5 64, 70 80 Z" fill={`url(#${id("sashi")})`} />
          <path d="M84 82 C89.5 68, 96.5 56, 104.5 45 L108.8 48.5 C101 59, 95 70.5, 90 82.5 Z" fill={`url(#${id("sashi")})`} opacity="0.88" />
          <path d="M12 70 C20 74, 28 74, 37 71 C49 67, 61 66, 74 67.8 C82 69, 90 71.8, 98.5 71.8 C106.5 71.8, 113 68, 116 62 L116 86 L12 86 Z" fill={`url(#${id("side")})`} />
          <path d="M29 48 C46 36, 69 33, 93 40 C77 40.5, 55 43, 34 53 Z" fill={`url(#${id("sheen")})`} />
          <path d="M27 72.5 C42 68.5, 57 66.5, 74 68 C86 69.2, 96 72, 104 71.5" stroke="#FFF4F5" strokeWidth="1.1" strokeLinecap="round" opacity="0.28" />
          <path d="M28 48 C43 37, 65 34, 88 38.5" stroke="#FFF9FA" strokeWidth="1.5" strokeLinecap="round" opacity="0.58" />
          <path d="M35 77.5 C53 74.5, 73 74.8, 92 78.2" stroke="#F8BEC4" strokeWidth="1.1" strokeLinecap="round" opacity="0.34" />
        </g>
      </g>
      <rect x="2.75" y="2.75" width="122.5" height="122.5" rx="27.25" stroke={`url(#${id("bevel")})`} strokeWidth="1.5" />
    </svg>
  );
}

export function App() {
  const t = useT();
  const { locale, setLocale } = useContext(LocaleContext);
  const wb = useWorkbench();
  const { state, dispatch } = wb;
  const run = useAction();
  const toast = useToast();
  const { data: info } = useApi<Info>("/api/info");
  const { data: repos } = useApi<RepoWithServices[]>("/api/repos");
  const { data: review } = useApi<ReviewData>("/api/review");
  const [palette, setPalette] = useState(false);
  const [addRepo, setAddRepo] = useState(false);
  const [wsMenu, setWsMenu] = useState(false);
  const wsMenuRef = useRef<HTMLDivElement>(null);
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

  const exportFile = async (urlPath: string, filename: string) => {
    if (!isDesktop()) return;
    const saved = await saveDownload(urlPath, filename);
    if (saved) toast("ok", t("desktop.saved"));
  };

  useEffect(() => {
    if (!wsMenu) return;
    const onDown = (e: MouseEvent) => {
      if (wsMenuRef.current && !wsMenuRef.current.contains(e.target as Node)) setWsMenu(false);
    };
    window.addEventListener("mousedown", onDown);
    return () => window.removeEventListener("mousedown", onDown);
  }, [wsMenu]);

  const analyze = (repoIds?: string[]) => run(() => api.post("/api/analyze", { repoIds }));
  const hasRepos = (repos?.length ?? 0) > 0;

  useEffect(() => {
    if (!isDesktop()) return;
    const onMenu = (e: Event) => {
      const action = (e as CustomEvent<{ action?: string }>).detail?.action;
      if (action === "add-repo") setAddRepo(true);
      else if (action === "palette") setPalette(true);
      else if (action === "export") void exportFile("/api/export", "otoro-ontology.json");
      else if (action === "backup") void exportFile("/api/backup", "otoro-backup.db");
      else if (action === "analyze") void api.post("/api/analyze", {});
      else if (action === "toggle-split") dispatch({ type: "toggleSplit" });
      else if (action === "toggle-inspector") dispatch({ type: "inspector" });
      else if (action === "toggle-panel") dispatch({ type: "panel" });
    };
    window.addEventListener("otoro:menu", onMenu);
    return () => window.removeEventListener("otoro:menu", onMenu);
  }, [dispatch]); // eslint-disable-line react-hooks/exhaustive-deps

  const onTopbarMouseDown = (e: React.MouseEvent<HTMLElement>) => {
    if (!isMacDesktop() || e.button !== 0) return;
    const target = e.target as HTMLElement;
    if (target.closest("button, a, input, select, textarea, .ws-menu")) return;
    if (e.detail === 2) toggleWindowZoom();
    else startWindowDrag();
  };

  return (
    <div className="shell">
      <header className="topbar" onMouseDown={onTopbarMouseDown}>
        <div className="brand">
          <Logo />
          <span className="brand-name">大トロ</span>
          {isDesktop() ? (
            <div className="ws-switcher" ref={wsMenuRef}>
              <button type="button" className="brand-ws-btn" title={info?.dir ?? t("desktop.switchWorkspace")} onClick={() => setWsMenu((v) => !v)}>
                <span className="ellipsis">{info?.name ?? "…"}</span>
                <ChevronDown size={13} />
              </button>
              {wsMenu && (
                <div className="ws-menu" role="menu">
                  <div className="ws-menu-path code ellipsis" title={info?.dir}>
                    {info?.dir}
                  </div>
                  <button type="button" className="ws-menu-item" onClick={() => { setWsMenu(false); void openWorkspace("open"); }}>
                    <FolderOpen size={14} /> {t("desktop.openWorkspace")}
                  </button>
                  <button type="button" className="ws-menu-item" onClick={() => { setWsMenu(false); void openWorkspace("create"); }}>
                    <FolderPlus size={14} /> {t("desktop.newWorkspace")}
                  </button>
                  <button type="button" className="ws-menu-item" onClick={() => { setWsMenu(false); void openWorkspace("demo"); }}>
                    <Sparkles size={14} /> {t("desktop.openDemo")}
                  </button>
                </div>
              )}
            </div>
          ) : (
            <span className="brand-ws ellipsis" title={info?.dir}>
              {info?.name}
            </span>
          )}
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
          {isDesktop() ? (
            <button type="button" className="btn icon" title={t("app.export")} onClick={() => void exportFile("/api/export", "otoro-ontology.json")}>
              <Download size={15} />
            </button>
          ) : (
            <a className="btn icon" title={t("app.export")} href="/api/export" download>
              <Download size={15} />
            </a>
          )}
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
