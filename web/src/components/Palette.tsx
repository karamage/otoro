import { useEffect, useMemo, useRef, useState } from "react";
import { api } from "../api";
import { useT } from "../i18n";
import { useWorkbench } from "../store";
import type { SearchHit } from "../types";
import { KindChip, StatusBadge } from "./common";

const GROUP_ORDER: SearchHit["type"][] = ["concept", "symbol", "http", "event", "repo", "file"];
const GROUP_LABEL: Record<string, { ja: string; en: string }> = {
  concept: { ja: "業務概念", en: "Concepts" },
  symbol: { ja: "シンボル", en: "Symbols" },
  http: { ja: "HTTP", en: "HTTP" },
  event: { ja: "イベント", en: "Events" },
  repo: { ja: "リポジトリ", en: "Repositories" },
  file: { ja: "ファイル", en: "Files" },
};

export function Palette({ onClose }: { onClose: () => void }) {
  const t = useT();
  const wb = useWorkbench();
  const [q, setQ] = useState("");
  const [hits, setHits] = useState<SearchHit[]>([]);
  const [cursor, setCursor] = useState(0);
  const inputRef = useRef<HTMLInputElement>(null);
  const lang = t("app.lang") === "English" ? "ja" : "en";
  const filter = wb.state.repoFilter;

  useEffect(() => inputRef.current?.focus(), []);
  useEffect(() => {
    if (!q.trim()) {
      setHits([]);
      return;
    }
    const h = setTimeout(() => {
      api.get<SearchHit[]>(`/api/search?q=${encodeURIComponent(q)}${filter.length ? `&repos=${filter.join(",")}` : ""}`).then((r) => {
        setHits(r);
        setCursor(0);
      });
    }, 90);
    return () => clearTimeout(h);
  }, [q, filter]);

  const ordered = useMemo(() => {
    const groups = GROUP_ORDER.map((g) => ({ g, items: hits.filter((h) => h.type === g) })).filter((x) => x.items.length);
    return groups;
  }, [hits]);
  const flat = ordered.flatMap((g) => g.items);

  const choose = (h: SearchHit) => {
    onClose();
    if (h.type === "concept") wb.openConcept(h.id);
    else if (h.type === "repo") wb.open("repo", { id: h.id }, { state: { title: h.title } });
    else if (h.repoId && h.path) {
      wb.openCode(h.repoId, h.path, { line: h.line ?? undefined, commit: h.commit });
      if (h.type === "symbol") wb.select({ type: "symbol", id: h.id });
    }
  };

  return (
    <div className="overlay" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <div className="palette" role="dialog" aria-label={t("app.search")}>
        <input
          ref={inputRef}
          value={q}
          placeholder={t("app.search")}
          onChange={(e) => setQ(e.target.value)}
          role="combobox"
          aria-expanded
          aria-controls="palette-results"
          onKeyDown={(e) => {
            if (e.key === "Escape") onClose();
            else if (e.key === "ArrowDown") {
              e.preventDefault();
              setCursor((c) => Math.min(c + 1, flat.length - 1));
            } else if (e.key === "ArrowUp") {
              e.preventDefault();
              setCursor((c) => Math.max(c - 1, 0));
            } else if (e.key === "Enter" && flat[cursor]) choose(flat[cursor]);
          }}
        />
        <div className="palette-results" id="palette-results" role="listbox">
          {q && !hits.length && <div className="palette-item mute">{t("common.none")}</div>}
          {ordered.map(({ g, items }) => (
            <div key={g}>
              <div className="palette-group">{GROUP_LABEL[g][lang]}</div>
              {items.map((h) => {
                const idx = flat.indexOf(h);
                return (
                  <div key={h.type + h.id} role="option" aria-selected={idx === cursor} className={`palette-item ${idx === cursor ? "on" : ""}`} onMouseEnter={() => setCursor(idx)} onClick={() => choose(h)}>
                    {h.type === "concept" ? <KindChip kind={h.kind} /> : <span className="mute tiny code" style={{ width: 56 }}>{h.kind}</span>}
                    <div className="grow" style={{ minWidth: 0 }}>
                      <div className={`pi-title ellipsis ${h.type === "concept" ? "word" : "code"}`}>{h.title}</div>
                      <div className="pi-sub ellipsis">
                        {h.type === "concept" ? [h.context, h.matched !== h.title ? `≈ ${h.matched}` : null, h.subtitle].filter(Boolean).join("  ") : `${h.repoName ?? ""}  ${h.subtitle}`}
                      </div>
                    </div>
                    {h.type === "concept" ? <StatusBadge status={h.status} /> : h.status && <span className="badge">{h.status}</span>}
                  </div>
                );
              })}
            </div>
          ))}
        </div>
      </div>
    </div>
  );
}
