import { useEffect, useMemo, useState } from "react";
import { Check, GitMerge, Link2, Plus, Radar, Save, X } from "lucide-react";
import { api, useApi } from "../api";
import { pickLang, useLocale, useT } from "../i18n";
import { useWorkbench, type Tab } from "../store";
import type { ConceptDetail, Info, ModelData, SearchHit } from "../types";
import { EvidenceItem, Fuda, KindChip, StatusBadge, useAction } from "../components/common";
import { History, StaleResolver, useNavigate, useRepoNames } from "../components/Inspector";

const KINDS = ["Context", "Entity", "ValueObject", "UseCase", "BusinessRule", "DomainEvent", "Unclassified"];
const BUSINESS = ["Entity", "ValueObject", "UseCase", "BusinessRule", "DomainEvent"];

export function ConceptView({ tab }: { tab: Tab }) {
  const t = useT();
  const locale = useLocale();
  const id = tab.params.id as string;
  const { dispatch } = useWorkbench();
  const { data, error } = useApi<ConceptDetail>(`/api/concepts/${id}`);
  useEffect(() => {
    if (data && tab.state.title !== data.concept.name) dispatch({ type: "tabState", id: tab.id, state: { title: data.concept.name } });
  }, [data, tab.id, tab.state.title, dispatch]);
  if (error) return <div className="view notice error">{error.message}</div>;
  if (!data) return <div className="view mute">{t("common.loading")}</div>;
  return <ConceptEditor key={`${id}:${data.concept.revision}`} detail={data} />;
}

function ConceptEditor({ detail }: { detail: ConceptDetail }) {
  const t = useT();
  const locale = useLocale();
  const wb = useWorkbench();
  const run = useAction();
  const nav = useNavigate();
  const repoName = useRepoNames();
  const c = detail.concept;
  const { data: model } = useApi<ModelData>("/api/model");
  const { data: info } = useApi<Info>("/api/info");
  const [form, setForm] = useState({ name: c.name, kind: c.kind, contextId: c.contextId ?? "", definition: c.definition, aliases: c.aliases });
  const [alias, setAlias] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [warnings, setWarnings] = useState<string[]>([]);
  const dirty = form.name !== c.name || form.kind !== c.kind || (form.contextId || null) !== c.contextId || form.definition !== c.definition || form.aliases.join("\u0000") !== c.aliases.join("\u0000");
  const contexts = (model?.concepts ?? []).filter((x) => x.kind === "Context" && x.status !== "rejected");
  const proposal = detail.proposals.find((p) => p.active)?.payload ?? detail.proposals[0]?.payload;

  const patch = () => ({ name: form.name, kind: form.kind, definition: form.definition, aliases: form.aliases, contextId: form.kind === "Context" ? null : form.contextId || null });
  const submit = async (accept: boolean) => {
    setError(null);
    try {
      const res = await api.post<{ warnings?: string[] }>(accept ? `/api/concepts/${c.id}/accept` : `/api/concepts/${c.id}`, { patch: patch(), revision: c.revision }).catch(async (e) => {
        if (!accept && e.code === "not-found") return api.patch<{ warnings?: string[] }>(`/api/concepts/${c.id}`, { patch: patch(), revision: c.revision });
        throw e;
      });
      setWarnings(res?.warnings ?? []);
    } catch (e) {
      setError(pickLang((e as Error).message, locale));
    }
  };
  const save = async () => {
    setError(null);
    try {
      const res = await api.patch<{ warnings?: string[] }>(`/api/concepts/${c.id}`, { patch: patch(), revision: c.revision });
      setWarnings(res.warnings ?? []);
    } catch (e) {
      setError(pickLang((e as Error).message, locale));
    }
  };

  const addAlias = () => {
    const v = alias.trim();
    if (v && !form.aliases.includes(v)) setForm({ ...form, aliases: [...form.aliases, v] });
    setAlias("");
  };

  const rels = detail.relations.filter((r) => r.status !== "rejected");
  return (
    <div className="view" style={{ maxWidth: 1180 }}>
      <div className="view-head">
        <Fuda kind={c.kind} name={c.name} sub={c.aliases.filter((a) => a !== c.name).slice(0, 2).join(", ") || null} status={c.status} freshness={c.freshness} />
        <div className="col" style={{ gap: 4 }}>
          <div className="row">
            <StatusBadge status={c.status} freshness={c.freshness} />
            <span className="badge inferred">{t(`origin.${c.origin}`)}</span>
            <span className="mute tiny">rev {c.revision}</span>
          </div>
        </div>
        <div className="row" style={{ marginLeft: "auto" }}>
          {c.kind !== "Context" && (
            <button className="btn" onClick={() => wb.openImpact(c.id, c.name)}>
              <Radar size={14} /> {t("act.openImpact")}
            </button>
          )}
        </div>
      </div>

      {c.freshness === "stale" && <StaleResolver ownerType="concept" ownerId={c.id} />}
      {detail.history.some((h) => h.op === "reproposed") && c.status === "candidate" && <div className="notice warn" style={{ marginTop: 10 }}>{t("concept.reproposed")}</div>}

      <div style={{ display: "grid", gridTemplateColumns: "minmax(0, 1.25fr) minmax(0, 1fr)", gap: 28, marginTop: 18 }}>
        {/* ── The definition, as a person writes it ── */}
        <form
          onSubmit={(e) => {
            e.preventDefault();
            save();
          }}
        >
          <label className="field">
            <span>{t("concept.name")}</span>
            <input className="input word" value={form.name} onChange={(e) => setForm({ ...form, name: e.target.value })} />
          </label>
          <div className="row" style={{ alignItems: "flex-start" }}>
            <label className="field grow">
              <span>{t("concept.kind")}</span>
              <select className="select" value={form.kind} onChange={(e) => setForm({ ...form, kind: e.target.value as typeof form.kind })}>
                {KINDS.map((k) => (
                  <option key={k} value={k}>
                    {t(`kind.${k}`)}
                  </option>
                ))}
              </select>
            </label>
            {form.kind !== "Context" && (
              <label className="field grow">
                <span>{t("concept.context")}</span>
                <select className="select" value={form.contextId} onChange={(e) => setForm({ ...form, contextId: e.target.value })}>
                  <option value="">{t("concept.chooseContext")}</option>
                  {contexts.map((x) => (
                    <option key={x.id} value={x.id}>
                      {x.name}
                      {x.status !== "accepted" ? ` (${t("status.candidate")})` : ""}
                    </option>
                  ))}
                </select>
              </label>
            )}
          </div>
          <label className="field">
            <span>{t("concept.definition")}</span>
            <textarea className="textarea word" value={form.definition} onChange={(e) => setForm({ ...form, definition: e.target.value })} placeholder={c.draftDefinition ?? ""} />
          </label>
          <div className="field">
            <span>{t("concept.aliases")}</span>
            <div>
              {form.aliases.map((a) => (
                <span key={a} className="alias code">
                  {a}
                  <button type="button" aria-label={`remove ${a}`} onClick={() => setForm({ ...form, aliases: form.aliases.filter((x) => x !== a) })}>
                    <X size={12} />
                  </button>
                </span>
              ))}
            </div>
            <input
              className="input"
              value={alias}
              placeholder={t("concept.addAlias")}
              onChange={(e) => setAlias(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter") {
                  e.preventDefault();
                  addAlias();
                }
              }}
              onBlur={addAlias}
            />
          </div>
          {error && <div className="notice error">{error}</div>}
          {warnings.map((w) => (
            <div key={w} className="notice warn" style={{ marginTop: 6 }}>
              {w}
            </div>
          ))}
          <div className="actions">
            {c.status !== "accepted" && (
              <button type="button" className="btn accept" onClick={() => submit(true)}>
                <Check size={14} /> {dirty ? t("act.saveAccept") : t("act.accept")}
              </button>
            )}
            <button type="submit" className="btn" disabled={!dirty}>
              <Save size={14} /> {t("act.save")}
            </button>
            {c.status !== "rejected" && (
              <button type="button" className="btn reject" onClick={() => run(() => api.post(`/api/concepts/${c.id}/reject`, { revision: c.revision }), t("status.rejected"))}>
                <X size={14} /> {t("act.reject")}
              </button>
            )}
          </div>
          {c.status !== "accepted" && <MergeBox conceptId={c.id} kind={c.kind} candidates={(model?.concepts ?? []).filter((x) => x.id !== c.id && x.status === "accepted" && x.kind !== "Context")} />}
        </form>

        {/* ── What the analyzer proposed, side by side ── */}
        <div>
          {proposal && (
            <div className="section" style={{ marginTop: 0 }}>
              <h3>{t("concept.reason")}</h3>
              <div className="notice info">
                <div className="row">
                  <KindChip kind={proposal.conceptKind} />
                  <span className="word" style={{ fontSize: 15 }}>
                    {proposal.name}
                  </span>
                </div>
                {proposal.definition && <div className="word" style={{ marginTop: 6 }}>{proposal.definition}</div>}
                <div className="mute small" style={{ marginTop: 6 }}>
                  {proposal.reason}
                </div>
              </div>
              {detail.proposals.find((p) => p.previous) && (
                <div className="reason" style={{ marginTop: 8 }}>
                  <div className="tiny mute">{t("concept.previous")}</div>
                  <div className="word">{detail.proposals.find((p) => p.previous)!.previous.name}</div>
                  <div className="small">{detail.proposals.find((p) => p.previous)!.previous.definition}</div>
                </div>
              )}
            </div>
          )}
          <div className="section">
            <h3>{t("concept.evidence")}</h3>
            {detail.evidence.length ? detail.evidence.map((e) => <EvidenceItem key={e.id} ev={e} repoName={repoName(e.repoId)} onOpen={() => nav.toEvidence(e)} />) : <div className="mute small">—</div>}
          </div>
        </div>
      </div>

      <div className="section">
        <h3>
          {t("concept.relations")} <span className="mute">{rels.length}</span>
        </h3>
        <div className="list">
          {rels.map((r) => (
            <div key={r.id} className={`list-row ${wb.state.selection?.id === r.id ? "selected" : ""}`} onClick={() => wb.select({ type: "relation", id: r.id })} role="button" tabIndex={0}>
              <span className="code" style={{ color: "var(--otoro)", width: 120 }}>
                {r.outgoing ? "→" : "←"} {r.type}
              </span>
              <KindChip kind={r.other.kind} />
              <span className={`grow ellipsis ${BUSINESS.includes(r.other.kind) || r.other.kind === "Context" ? "title" : "code"}`}>{r.other.label}</span>
              <span className="mute tiny ellipsis" style={{ maxWidth: 260 }}>
                {r.other.sublabel}
              </span>
              <StatusBadge status={r.status} freshness={r.freshness} />
              {r.status === "candidate" && (
                <button className="btn accept small" onClick={(e) => (e.stopPropagation(), run(() => api.post(`/api/relations/${r.id}/accept`, { revision: r.revision, acceptEndpoints: true }), t("status.accepted")))}>
                  <Check size={12} />
                </button>
              )}
              {r.status !== "rejected" && (
                <button className="btn reject small" title={r.status === "accepted" ? t("act.unlink") : t("act.reject")} onClick={(e) => (e.stopPropagation(), run(() => api.post(`/api/relations/${r.id}/reject`, { revision: r.revision })))}>
                  <X size={12} />
                </button>
              )}
            </div>
          ))}
          {!rels.length && <div className="list-row mute">{t("common.none")}</div>}
        </div>
        {info && model && c.kind !== "Unclassified" && <AddRelation concept={c} info={info} model={model} />}
      </div>

      <div className="section">
        <h3>{t("concept.history")}</h3>
        <History items={detail.history} />
      </div>
    </div>
  );
}

function MergeBox({ conceptId, kind, candidates }: { conceptId: string; kind: string; candidates: ModelData["concepts"] }) {
  const t = useT();
  const locale = useLocale();
  const run = useAction();
  const wb = useWorkbench();
  const [target, setTarget] = useState("");
  const options = useMemo(() => [...candidates].sort((a, b) => Number(b.kind === kind) - Number(a.kind === kind) || a.name.localeCompare(b.name, "ja")), [candidates, kind]);
  return (
    <div className="section">
      <h3>
        <GitMerge size={14} /> {t("act.merge")}
      </h3>
      <div className="row">
        <select className="select grow" value={target} onChange={(e) => setTarget(e.target.value)}>
          <option value="">—</option>
          {options.map((o) => (
            <option key={o.id} value={o.id}>
              {o.name} ({t(`kind.${o.kind}`)})
            </option>
          ))}
        </select>
        <button
          className="btn"
          disabled={!target}
          onClick={async () => {
            const r = await run(() => api.post(`/api/concepts/${conceptId}/merge`, { into: target }), "✓");
            if (r) wb.openConcept(target);
          }}
        >
          <Link2 size={14} />
        </button>
      </div>
    </div>
  );
}

function AddRelation({ concept, info, model }: { concept: ConceptDetail["concept"]; info: Info; model: ModelData }) {
  const t = useT();
  const locale = useLocale();
  const run = useAction();
  const rules = info.schema.relationRules;
  const [type, setType] = useState("");
  const [dir, setDir] = useState<"out" | "in">("out");
  const [target, setTarget] = useState("");
  const [reason, setReason] = useState("");
  const [symQ, setSymQ] = useState("");
  const [symHits, setSymHits] = useState<SearchHit[]>([]);
  const [error, setError] = useState<string | null>(null);

  // Offer every type (the server enforces constraints and explains violations).
  const types = info.schema.relationTypes.filter((x) => x !== "dependsOn");
  const rule = type ? rules[type] : null;
  const realizes = type === "realizes";
  useEffect(() => {
    if (!realizes || !symQ.trim()) return setSymHits([]);
    const h = setTimeout(() => api.get<SearchHit[]>(`/api/search?types=symbol&q=${encodeURIComponent(symQ)}`).then(setSymHits), 120);
    return () => clearTimeout(h);
  }, [symQ, realizes]);

  const others = model.concepts.filter((x) => x.id !== concept.id && x.status !== "rejected" && x.kind !== "Unclassified");
  const submit = async () => {
    setError(null);
    const body = realizes ? { fromId: target, type, toId: concept.id, reason } : dir === "out" ? { fromId: concept.id, type, toId: target, reason } : { fromId: target, type, toId: concept.id, reason };
    try {
      await api.post("/api/relations", body);
      setTarget("");
      setReason("");
      setSymQ("");
    } catch (e) {
      setError(pickLang((e as Error).message, locale));
    }
  };
  void run;
  return (
    <div className="notice" style={{ marginTop: 10 }}>
      <div className="row" style={{ flexWrap: "wrap" }}>
        <Plus size={14} />
        <span>{t("act.addRelation")}</span>
        {!realizes && (
          <select className="select" style={{ width: 110 }} value={dir} onChange={(e) => setDir(e.target.value as "out" | "in")}>
            <option value="out">→ ({concept.name} …)</option>
            <option value="in">← (… {concept.name})</option>
          </select>
        )}
        <select className="select" style={{ width: 160 }} value={type} onChange={(e) => (setType(e.target.value), setTarget(""))}>
          <option value="">type</option>
          {types.map((x) => (
            <option key={x} value={x}>
              {x}
            </option>
          ))}
        </select>
        {type && !realizes && (
          <select className="select grow" value={target} onChange={(e) => setTarget(e.target.value)}>
            <option value="">—</option>
            {others.map((o) => (
              <option key={o.id} value={o.id}>
                {o.name} ({t(`kind.${o.kind}`)})
              </option>
            ))}
          </select>
        )}
        {realizes && <input className="input code grow" placeholder="symbol…" value={symQ} onChange={(e) => (setSymQ(e.target.value), setTarget(""))} />}
      </div>
      {realizes && symHits.length > 0 && !target && (
        <div className="list" style={{ marginTop: 6 }}>
          {symHits.slice(0, 8).map((h) => (
            <button key={h.id} className="list-row code small" onClick={() => (setTarget(h.id), setSymQ(h.title))}>
              {h.title} <span className="mute">{h.repoName}/{h.subtitle}</span>
            </button>
          ))}
        </div>
      )}
      {rule && (
        <div className="mute tiny" style={{ marginTop: 6 }}>
          {rule.from.join(" | ")} → {rule.to.join(" | ")}
          {rule.reasonRequired ? ` · ${t("concept.reason")} (${t("common.required")})` : ""}
        </div>
      )}
      {type && (
        <div className="row" style={{ marginTop: 6 }}>
          <input className="input grow" placeholder={t("common.reason")} value={reason} onChange={(e) => setReason(e.target.value)} />
          <button className="btn" disabled={!target} onClick={submit}>
            {t("act.save")}
          </button>
        </div>
      )}
      {error && <div className="notice error" style={{ marginTop: 8 }}>{error}</div>}
    </div>
  );
}
