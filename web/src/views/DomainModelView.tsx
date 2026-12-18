import { useEffect, useMemo, useState } from "react";
import { Background, Controls, Handle, MarkerType, Position, ReactFlow, type Edge, type Node, type NodeProps } from "@xyflow/react";
import { useApi } from "../api";
import { useT } from "../i18n";
import { useWorkbench, type Tab } from "../store";
import type { ModelData } from "../types";
import { layout } from "../layout";
import { Fuda, KindChip, StatusBadge } from "../components/common";
import { AutoFit, useFlowNodes } from "../components/flow";

type ConceptNodeData = { c: ModelData["concepts"][number]; selected: boolean; dim: boolean };

function ConceptNode({ data }: NodeProps<Node<ConceptNodeData>>) {
  const c = data.c;
  const alias = c.aliases.find((a) => a !== c.name);
  return (
    <>
      <Handle type="target" position={Position.Left} />
      <Fuda kind={c.kind} name={c.name} sub={alias ?? (c.implementations ? `${c.implementations} impl` : null)} status={c.status} freshness={c.freshness} selected={data.selected} dim={data.dim} />
      <Handle type="source" position={Position.Right} />
    </>
  );
}

function ContextNode({ data }: NodeProps<Node<{ name: string; status: string; width: number; height: number }>>) {
  return (
    <div className="context-group" style={{ width: data.width, height: data.height, position: "relative" }}>
      <span className={`context-label ${data.status === "candidate" ? "candidate" : ""}`}>{data.name}</span>
    </div>
  );
}

const nodeTypes = { concept: ConceptNode, context: ContextNode };
const EDGE_TYPES = new Set(["actsOn", "guards", "emits", "handles", "correspondsTo"]);

export function DomainModelView({ tab }: { tab: Tab }) {
  const t = useT();
  const wb = useWorkbench();
  const { dispatch } = wb;
  const mode: "graph" | "list" = tab.state.mode ?? "graph";
  const { data } = useApi<ModelData>("/api/model?candidates=1");
  // A fresh workspace has nothing accepted yet: show candidates until a model takes shape.
  const acceptedCount = data?.concepts.filter((c) => c.status === "accepted" && c.kind !== "Context").length ?? 0;
  const showCandidates: boolean = tab.state.candidates ?? acceptedCount < 5;
  const focus: boolean = tab.state.focus ?? false;
  const expandedKey = JSON.stringify(tab.state.expanded ?? []);
  const expanded: string[] = useMemo(() => JSON.parse(expandedKey), [expandedKey]);
  const setState = (s: Record<string, unknown>) => dispatch({ type: "tabState", id: tab.id, state: s });
  const filter = wb.state.repoFilter;
  const sel = wb.state.selection;
  const selectedId = sel?.type === "concept" ? sel.id : null;

  const visible = useMemo(() => {
    if (!data) return null;
    let concepts = data.concepts.filter((c) => c.status === "accepted" || (showCandidates && c.status === "candidate"));
    if (filter.length) concepts = concepts.filter((c) => c.kind === "Context" || c.repoIds.some((r) => filter.includes(r)));
    const ids = new Set(concepts.map((c) => c.id));
    let relations = data.relations.filter((r) => EDGE_TYPES.has(r.type) && ids.has(r.fromId) && ids.has(r.toId) && r.status !== "rejected");
    if (focus && selectedId) {
      const core = new Set([selectedId, ...expanded]);
      const keep = new Set(core);
      for (const r of relations) {
        if (core.has(r.fromId)) keep.add(r.toId);
        if (core.has(r.toId)) keep.add(r.fromId);
      }
      concepts = concepts.filter((c) => keep.has(c.id) || (c.kind === "Context" && [...keep].some((k) => data.concepts.find((x) => x.id === k)?.contextId === c.id)));
      relations = relations.filter((r) => keep.has(r.fromId) && keep.has(r.toId));
    }
    return { concepts, relations };
  }, [data, filter, focus, selectedId, expanded, showCandidates]);

  const [positions, setPositions] = useState<Record<string, { x: number; y: number; width: number; height: number }>>({});
  useEffect(() => {
    if (!visible || mode !== "graph") return;
    const ctxIds = new Set(visible.concepts.filter((c) => c.kind === "Context").map((c) => c.id));
    const items = visible.concepts.filter((c) => c.kind !== "Context");
    layout({
      groups: [...ctxIds].map((id) => ({ id })),
      nodes: items.map((c) => ({ id: c.id, width: Math.min(220, Math.max(128, c.name.length * 15 + 40)), height: 54, parent: c.contextId && ctxIds.has(c.contextId) ? c.contextId : null })),
      edges: visible.relations.map((r) => ({ id: r.id, source: r.fromId, target: r.toId })),
    }).then((l) => setPositions(l.positions));
  }, [visible, mode]);

  const computedNodes: Node[] = useMemo(() => {
    if (!visible) return [];
    const out: Node[] = [];
    const neighbours = new Set<string>();
    if (selectedId) {
      neighbours.add(selectedId);
      for (const r of visible.relations) {
        if (r.fromId === selectedId) neighbours.add(r.toId);
        if (r.toId === selectedId) neighbours.add(r.fromId);
      }
    }
    for (const c of visible.concepts) {
      const p = positions[c.id];
      if (!p) continue;
      if (c.kind === "Context") {
        out.push({ id: c.id, type: "context", position: { x: p.x, y: p.y }, data: { name: c.name, status: c.status, width: p.width, height: p.height }, style: { width: p.width, height: p.height }, selectable: false, zIndex: -1 });
      }
    }
    for (const c of visible.concepts) {
      const p = positions[c.id];
      if (!p || c.kind === "Context") continue;
      const parent = c.contextId && positions[c.contextId] && visible.concepts.some((x) => x.id === c.contextId) ? c.contextId : undefined;
      out.push({
        id: c.id,
        type: "concept",
        parentId: parent,
        extent: parent ? "parent" : undefined,
        position: { x: p.x, y: p.y },
        data: { c, selected: c.id === selectedId, dim: !!selectedId && !focus && !neighbours.has(c.id) },
      });
    }
    return out;
  }, [visible, positions, selectedId, focus]);
  const { nodes, onNodesChange } = useFlowNodes(computedNodes);

  const edges: Edge[] = useMemo(
    () =>
      (visible?.relations ?? []).map((r) => {
        const stale = r.freshness === "stale";
        const cand = r.status === "candidate";
        const touching = selectedId && (r.fromId === selectedId || r.toId === selectedId);
        const color = stale ? "#e8b84e" : touching ? "#f2a0a6" : cand ? "#7db2e8" : "#c9c4bb";
        return {
          id: r.id,
          source: r.fromId,
          target: r.toId,
          label: r.type,
          labelStyle: { fontFamily: "var(--f-code)", fontSize: 10.5 },
          labelBgPadding: [5, 2] as [number, number],
          style: { stroke: color, strokeWidth: touching ? 2.2 : 1.5, strokeDasharray: stale ? "2 4" : cand ? "6 5" : undefined, opacity: selectedId && !touching && !focus ? 0.35 : 1 },
          markerEnd: r.type === "correspondsTo" ? undefined : { type: MarkerType.ArrowClosed, color, width: 16, height: 16 },
        };
      }),
    [visible, selectedId, focus],
  );

  return (
    <div style={{ display: "flex", flexDirection: "column", height: "100%" }}>
      <div className="toolbar">
        <div className="seg" role="group">
          <button className={mode === "graph" ? "on" : ""} onClick={() => setState({ mode: "graph" })}>
            {t("model.graph")}
          </button>
          <button className={mode === "list" ? "on" : ""} onClick={() => setState({ mode: "list" })}>
            {t("model.list")}
          </button>
        </div>
        <label className="check">
          <input type="checkbox" checked={showCandidates} onChange={(e) => setState({ candidates: e.target.checked })} /> {t("model.showCandidates")}
        </label>
        <label className="check">
          <input type="checkbox" checked={focus} onChange={(e) => setState({ focus: e.target.checked, expanded: [] })} /> {t("model.focus")}
        </label>
        {focus && expanded.length > 0 && (
          <button className="btn ghost small" onClick={() => setState({ expanded: [] })}>
            ↺ {expanded.length}
          </button>
        )}
        <span className="mute small" style={{ marginLeft: "auto" }}>
          {visible?.concepts.filter((c) => c.kind !== "Context").length ?? 0} concepts · {visible?.relations.length ?? 0} relations
        </span>
      </div>
      {mode === "graph" ? (
        <div style={{ position: "relative", flex: 1 }}>
          {nodes.length > 0 && (
          <ReactFlow
            nodes={nodes}
            edges={edges}
            onNodesChange={onNodesChange}
            nodeTypes={nodeTypes}
            minZoom={0.15}
            nodesConnectable={false}
            key={String(focus)}
            onNodeClick={(_, n) => n.type === "concept" && wb.select({ type: "concept", id: n.id })}
            onNodeDoubleClick={(_, n) => {
              if (n.type !== "concept") return;
              if (focus) setState({ expanded: [...new Set([...expanded, n.id])] });
              else wb.openConcept(n.id);
            }}
            onEdgeClick={(_, e) => wb.select({ type: "relation", id: e.id })}
            onPaneClick={() => wb.select(null)}
            proOptions={{ hideAttribution: true }}
          >
            <Background color="#253047" gap={22} size={1.2} />
            <Controls showInteractive={false} position="bottom-right" />
            <AutoFit layoutKey={positions} padding="28px" />
          </ReactFlow>
          )}
          <div className="legend">
            {["Entity", "ValueObject", "UseCase", "BusinessRule", "DomainEvent", "Unclassified"].map((k) => (
              <KindChip key={k} kind={k} />
            ))}
            <span>
              <span className="sw dash" />
              {t("status.candidate")}
            </span>
            <span>
              <span className="sw stale" />
              {t("status.stale")}
            </span>
          </div>
        </div>
      ) : (
        <div className="view" style={{ maxWidth: "none" }}>
          <table className="grid">
            <thead>
              <tr>
                <th>{t("concept.name")}</th>
                <th>{t("concept.kind")}</th>
                <th>{t("concept.context")}</th>
                <th>{t("concept.aliases")}</th>
                <th>{t("concept.implementations")}</th>
                <th />
              </tr>
            </thead>
            <tbody>
              {(visible?.concepts ?? [])
                .filter((c) => c.kind !== "Context")
                .sort((a, b) => Number(b.status === "accepted") - Number(a.status === "accepted") || b.score - a.score || a.name.localeCompare(b.name, "ja"))
                .map((c) => (
                  <tr
                    key={c.id}
                    className="clickable"
                    tabIndex={0}
                    aria-selected={c.id === selectedId}
                    onClick={() => wb.select({ type: "concept", id: c.id })}
                    onDoubleClick={() => wb.openConcept(c.id)}
                    onKeyDown={(e) => {
                      if (e.key === "Enter") wb.openConcept(c.id);
                      if (e.key === " ") {
                        e.preventDefault();
                        wb.select({ type: "concept", id: c.id });
                      }
                    }}
                  >
                    <td className="word" style={{ fontSize: 14 }}>
                      {c.name}
                    </td>
                    <td>
                      <KindChip kind={c.kind} />
                    </td>
                    <td className="word">{data?.concepts.find((x) => x.id === c.contextId)?.name ?? "—"}</td>
                    <td className="code small mute">{c.aliases.join(", ")}</td>
                    <td className="mute">{c.implementations}</td>
                    <td>
                      <StatusBadge status={c.status} freshness={c.freshness} />
                    </td>
                  </tr>
                ))}
            </tbody>
          </table>
        </div>
      )}
    </div>
  );
}
