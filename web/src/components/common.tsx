import { createContext, useCallback, useContext, useState, type ReactNode } from "react";
import { pickLang, useLocale, useT } from "../i18n";
import type { Evidence } from "../types";

export function StatusBadge({ status, freshness }: { status?: string | null; freshness?: string | null }) {
  const t = useT();
  return (
    <>
      {status && <span className={`badge ${status}`}>{t(`status.${status}`)}</span>}
      {freshness === "stale" && <span className="badge stale">{t("status.stale")}</span>}
    </>
  );
}

export function KindChip({ kind }: { kind: string }) {
  const t = useT();
  return (
    <span className="kind-chip" data-kind={kind}>
      {t(`kind.${kind}`)}
    </span>
  );
}

export function Dot({ status, title }: { status: string; title?: string }) {
  return <span className={`dot ${status}`} title={title} aria-hidden={!title} />;
}

export function Fuda({
  kind,
  name,
  sub,
  status,
  freshness,
  selected,
  marbled,
  dim,
  onClick,
}: {
  kind: string;
  name: string;
  sub?: string | null;
  status?: string;
  freshness?: string;
  selected?: boolean;
  marbled?: boolean;
  dim?: boolean;
  onClick?: () => void;
}) {
  const cls = ["fuda", status === "candidate" ? "candidate" : "", freshness === "stale" ? "stale" : "", selected ? "selected" : "", marbled ? "marbled" : "", dim ? "dim" : ""].join(" ");
  return (
    <div className={cls} data-kind={kind} onClick={onClick}>
      {freshness === "stale" && <span className="fuda-flag">⚠</span>}
      <span className="fuda-name">{name}</span>
      {sub && <span className="fuda-sub ellipsis">{sub}</span>}
    </div>
  );
}

export function shortSha(sha: string | null | undefined) {
  return sha ? sha.slice(0, 7) : "—";
}

export function EvidenceItem({ ev, repoName, onOpen }: { ev: Evidence; repoName?: string; onOpen: () => void }) {
  const t = useT();
  return (
    <button className={`ev ${ev.state === "stale" ? "stale" : ""}`} onClick={onOpen}>
      <div className="row">
        <span className="ev-loc grow ellipsis">
          {repoName ? `${repoName}/` : ""}
          {ev.path}:{ev.startLine}
          {ev.endLine !== ev.startLine ? `–${ev.endLine}` : ""}
        </span>
        <span className="tiny mute">@{shortSha(ev.commit)}</span>
      </div>
      <div className="ev-meta row" style={{ gap: 10 }}>
        <span>{ev.symbol ?? ""}</span>
        {ev.role && ev.role !== "declaration" && <span>{ev.role}</span>}
        <span style={{ marginLeft: "auto" }}>{ev.method}</span>
      </div>
      {ev.note && <div className="ev-note">{ev.note}</div>}
      {ev.state === "stale" && (
        <div className="tiny" style={{ color: "var(--tamago)", marginTop: 4 }}>
          {ev.staleReason === "missing" ? t("evidence.missing") : t("evidence.stale")}
          {ev.current && (
            <span className="code">
              {" "}
              → {t("evidence.now")}: {ev.current.path}:{ev.current.startLine} {ev.current.text ? `「${ev.current.text}」` : ""}
            </span>
          )}
        </div>
      )}
    </button>
  );
}

// ── Toasts ───────────────────────────────────────────────────────────────

interface Toast {
  id: number;
  kind: "ok" | "error" | "info";
  text: string;
}
const ToastCtx = createContext<(kind: Toast["kind"], text: string) => void>(() => {});

export function ToastProvider({ children }: { children: ReactNode }) {
  const [toasts, setToasts] = useState<Toast[]>([]);
  const push = useCallback((kind: Toast["kind"], text: string) => {
    const id = Date.now() + Math.random();
    setToasts((ts) => [...ts.slice(-3), { id, kind, text }]);
    setTimeout(() => setToasts((ts) => ts.filter((x) => x.id !== id)), kind === "error" ? 7000 : 3500);
  }, []);
  return (
    <ToastCtx.Provider value={push}>
      {children}
      <div className="toast-stack" role="status" aria-live="polite">
        {toasts.map((t) => (
          <div key={t.id} className={`toast ${t.kind}`}>
            {t.text}
          </div>
        ))}
      </div>
    </ToastCtx.Provider>
  );
}

export function useToast() {
  return useContext(ToastCtx);
}

/** Run a mutation, toast its error, and return whether it succeeded. */
export function useAction() {
  const toast = useToast();
  const locale = useLocale();
  return async <T,>(fn: () => Promise<T>, ok?: string): Promise<T | null> => {
    try {
      const r = await fn();
      if (ok) toast("ok", ok);
      return r;
    } catch (e) {
      toast("error", pickLang((e as Error).message, locale));
      return null;
    }
  };
}

// ── Syntax highlighting (TypeScript, read-only, no dependencies) ─────────

const KEYWORDS = new Set(
  "abstract as async await break case catch class const constructor continue debugger declare default delete do else enum export extends false finally for from function get if implements import in instanceof interface is keyof let module namespace new null of private protected public readonly return satisfies set static super switch this throw true try type typeof undefined var void while with yield".split(
    " ",
  ),
);
const TOKEN = /(\/\/.*$|\/\*.*?\*\/|"(?:[^"\\]|\\.)*"|'(?:[^'\\]|\\.)*'|`(?:[^`\\]|\\.)*`|\b\d[\d_.]*\b|@?[A-Za-z_$][\w$]*)/g;

export function highlight(line: string): ReactNode[] {
  const out: ReactNode[] = [];
  let last = 0;
  let m: RegExpExecArray | null;
  TOKEN.lastIndex = 0;
  let i = 0;
  while ((m = TOKEN.exec(line))) {
    if (m.index > last) out.push(line.slice(last, m.index));
    const tok = m[0];
    let cls = "";
    if (tok.startsWith("//") || tok.startsWith("/*")) cls = "tok-c";
    else if (/^["'`]/.test(tok)) cls = "tok-s";
    else if (/^\d/.test(tok)) cls = "tok-n";
    else if (tok.startsWith("@")) cls = "tok-f";
    else if (KEYWORDS.has(tok)) cls = "tok-k";
    else if (/^[A-Z]/.test(tok)) cls = "tok-t";
    else if (line[m.index + tok.length] === "(") cls = "tok-f";
    out.push(cls ? <span key={i++} className={cls}>{tok}</span> : tok);
    last = m.index + tok.length;
  }
  if (last < line.length) out.push(line.slice(last));
  return out;
}

export function Modal({ children, onClose }: { children: ReactNode; onClose: () => void }) {
  return (
    <div className="overlay" onMouseDown={(e) => e.target === e.currentTarget && onClose()} onKeyDown={(e) => e.key === "Escape" && onClose()}>
      {children}
    </div>
  );
}
