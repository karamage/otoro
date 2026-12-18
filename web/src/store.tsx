/**
 * Workbench state: tabs in up to two groups (split view), back/forward history,
 * the global selection shown in the inspector, and per-tab state restored on return.
 */
import { createContext, useContext, useEffect, useReducer, type ReactNode } from "react";

export type TabType = "map" | "model" | "review" | "unresolved" | "concept" | "code" | "impact" | "connection" | "repo" | "history" | "welcome";

export interface Tab {
  id: string;
  type: TabType;
  params: Record<string, any>;
  state: Record<string, any>;
}

export type Selection =
  | { type: "concept"; id: string }
  | { type: "relation"; id: string }
  | { type: "connection"; id: string }
  | { type: "symbol"; id: string }
  | { type: "repo"; id: string }
  | { type: "edge"; id: string; data: any };

interface State {
  tabs: Record<string, Tab>;
  groups: { tabIds: string[]; active: string | null }[];
  focus: number;
  history: string[];
  cursor: number;
  selection: Selection | null;
  repoFilter: string[];
  panelOpen: boolean;
  inspectorOpen: boolean;
}

type Action =
  | { type: "open"; tab: Omit<Tab, "id" | "state"> & { state?: Record<string, any> }; split?: boolean; noHistory?: boolean }
  | { type: "activate"; id: string; noHistory?: boolean }
  | { type: "close"; id: string }
  | { type: "back" }
  | { type: "forward" }
  | { type: "toggleSplit" }
  | { type: "focusGroup"; group: number }
  | { type: "select"; selection: Selection | null }
  | { type: "tabState"; id: string; state: Record<string, any> }
  | { type: "filter"; repoIds: string[] }
  | { type: "panel"; open?: boolean }
  | { type: "inspector"; open?: boolean };

export function tabId(type: TabType, params: Record<string, any>): string {
  const key = Object.keys(params)
    .sort()
    .filter((k) => params[k] !== undefined && k !== "line" && k !== "endLine")
    .map((k) => `${k}=${params[k]}`)
    .join("&");
  return `${type}${key ? "?" + key : ""}`;
}

const initial: State = {
  tabs: { "map": { id: "map", type: "map", params: {}, state: {} } },
  groups: [{ tabIds: ["map"], active: "map" }],
  focus: 0,
  history: ["map"],
  cursor: 0,
  selection: null,
  repoFilter: [],
  panelOpen: false,
  inspectorOpen: true,
};

function groupOf(s: State, id: string): number {
  return s.groups.findIndex((g) => g.tabIds.includes(id));
}

function activate(s: State, id: string, noHistory?: boolean): State {
  const gi = groupOf(s, id);
  if (gi < 0) return s;
  const groups = s.groups.map((g, i) => (i === gi ? { ...g, active: id } : g));
  const tab = s.tabs[id];
  let history = s.history;
  let cursor = s.cursor;
  if (!noHistory && history[cursor] !== id) {
    history = [...history.slice(0, cursor + 1), id].slice(-100);
    cursor = history.length - 1;
  }
  return { ...s, groups, focus: gi, history, cursor, selection: tab.state.selection ?? s.selection };
}

function reducer(s: State, a: Action): State {
  switch (a.type) {
    case "open": {
      const id = tabId(a.tab.type, a.tab.params);
      let next = s;
      if (!s.tabs[id]) {
        let target = s.focus;
        let groups = s.groups;
        if (a.split) {
          if (groups.length === 1) groups = [...groups, { tabIds: [], active: null }];
          target = 1;
        }
        groups = groups.map((g, i) => (i === target ? { ...g, tabIds: [...g.tabIds, id] } : g));
        next = { ...s, groups, tabs: { ...s.tabs, [id]: { id, type: a.tab.type, params: a.tab.params, state: a.tab.state ?? {} } } };
      } else {
        // Re-opening keeps the tab but updates params such as the target line.
        next = { ...s, tabs: { ...s.tabs, [id]: { ...s.tabs[id], params: { ...s.tabs[id].params, ...a.tab.params }, state: { ...s.tabs[id].state, ...(a.tab.state ?? {}) } } } };
      }
      return activate(next, id, a.noHistory);
    }
    case "activate":
      return activate(s, a.id, a.noHistory);
    case "close": {
      const gi = groupOf(s, a.id);
      if (gi < 0) return s;
      const tabs = { ...s.tabs };
      delete tabs[a.id];
      let groups = s.groups.map((g, i) => {
        if (i !== gi) return g;
        const idx = g.tabIds.indexOf(a.id);
        const tabIds = g.tabIds.filter((t) => t !== a.id);
        const active = g.active === a.id ? tabIds[Math.min(idx, tabIds.length - 1)] ?? null : g.active;
        return { tabIds, active };
      });
      if (groups.length > 1 && groups[1].tabIds.length === 0) groups = [groups[0]];
      if (groups.length > 1 && groups[0].tabIds.length === 0) groups = [groups[1]];
      const history = s.history.filter((h) => h !== a.id);
      return { ...s, tabs, groups, focus: Math.min(s.focus, groups.length - 1), history, cursor: Math.min(s.cursor, history.length - 1) };
    }
    case "back": {
      if (s.cursor <= 0) return s;
      const cursor = s.cursor - 1;
      return { ...activate({ ...s, cursor }, s.history[cursor], true), cursor };
    }
    case "forward": {
      if (s.cursor >= s.history.length - 1) return s;
      const cursor = s.cursor + 1;
      return { ...activate({ ...s, cursor }, s.history[cursor], true), cursor };
    }
    case "toggleSplit": {
      if (s.groups.length > 1) {
        const merged = { tabIds: [...s.groups[0].tabIds, ...s.groups[1].tabIds], active: s.groups[s.focus].active };
        return { ...s, groups: [merged], focus: 0 };
      }
      const active = s.groups[0].active;
      if (!active || s.groups[0].tabIds.length < 2) return { ...s, groups: [...s.groups, { tabIds: [], active: null }], focus: 1 };
      const rest = s.groups[0].tabIds.filter((t) => t !== active);
      return { ...s, groups: [{ tabIds: rest, active: rest[rest.length - 1] }, { tabIds: [active], active }], focus: 1 };
    }
    case "focusGroup":
      return { ...s, focus: a.group };
    case "select": {
      const active = s.groups[s.focus]?.active;
      const tabs = active ? { ...s.tabs, [active]: { ...s.tabs[active], state: { ...s.tabs[active].state, selection: a.selection } } } : s.tabs;
      return { ...s, tabs, selection: a.selection, inspectorOpen: a.selection ? true : s.inspectorOpen };
    }
    case "tabState":
      if (!s.tabs[a.id]) return s;
      return { ...s, tabs: { ...s.tabs, [a.id]: { ...s.tabs[a.id], state: { ...s.tabs[a.id].state, ...a.state } } } };
    case "filter":
      return { ...s, repoFilter: a.repoIds };
    case "panel":
      return { ...s, panelOpen: a.open ?? !s.panelOpen };
    case "inspector":
      return { ...s, inspectorOpen: a.open ?? !s.inspectorOpen };
  }
}

const Ctx = createContext<{ state: State; dispatch: (a: Action) => void } | null>(null);
const STORAGE_KEY = "otoro.workbench.v1";

function load(): State {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (!raw) return initial;
    const s = JSON.parse(raw) as State;
    if (!s.groups?.length) return initial;
    return { ...initial, ...s };
  } catch {
    return initial;
  }
}

export function WorkbenchProvider({ children }: { children: ReactNode }) {
  const [state, dispatch] = useReducer(reducer, undefined, load);
  useEffect(() => {
    const t = setTimeout(() => localStorage.setItem(STORAGE_KEY, JSON.stringify(state)), 200);
    return () => clearTimeout(t);
  }, [state]);
  return <Ctx.Provider value={{ state, dispatch }}>{children}</Ctx.Provider>;
}

export function useWorkbench() {
  const ctx = useContext(Ctx);
  if (!ctx) throw new Error("WorkbenchProvider missing");
  const { state, dispatch } = ctx;
  return {
    state,
    dispatch,
    open: (type: TabType, params: Record<string, any> = {}, opts: { split?: boolean; state?: Record<string, any> } = {}) => dispatch({ type: "open", tab: { type, params, state: opts.state }, split: opts.split }),
    select: (selection: Selection | null) => dispatch({ type: "select", selection }),
    openConcept: (id: string, opts: { split?: boolean } = {}) => {
      dispatch({ type: "open", tab: { type: "concept", params: { id } }, split: opts.split });
      dispatch({ type: "select", selection: { type: "concept", id } });
    },
    openCode: (repoId: string, path: string, opts: { line?: number; endLine?: number; commit?: string | null; split?: boolean } = {}) =>
      dispatch({ type: "open", tab: { type: "code", params: { repoId, path, commit: opts.commit ?? undefined, line: opts.line, endLine: opts.endLine } }, split: opts.split }),
    openImpact: (start: string, name?: string) => dispatch({ type: "open", tab: { type: "impact", params: { start, name } } }),
    openConnection: (id: string) => {
      dispatch({ type: "open", tab: { type: "connection", params: { id } } });
      dispatch({ type: "select", selection: { type: "connection", id } });
    },
  };
}
