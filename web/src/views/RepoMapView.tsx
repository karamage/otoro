import { useEffect, useMemo, useState } from "react";
import { Background, Controls, Handle, MarkerType, Position, ReactFlow, type Edge, type Node, type NodeProps } from "@xyflow/react";
import { useApi } from "../api";
import { useT } from "../i18n";
import { useWorkbench, type Tab } from "../store";
import type { RepoMapData } from "../types";
import { layout } from "../layout";
import { Dot, shortSha } from "../components/common";
import { AutoFit, useFlowNodes } from "../components/flow";

type RepoNodeData = { repo: RepoMapData["repos"][number]; selected: boolean; t: (k: string) => string };

function RepoNode({ data }: NodeProps<Node<RepoNodeData>>) {
  const r = data.repo;
  const t = data.t;
  return (
    <div className={`repo-node ${data.selected ? "selected" : ""}`}>
      <Handle type="target" position={Position.Left} />
      <div className="repo-head">
        <Dot status={r.status} title={t(`status.${r.status}`)} />
        <span className="repo-name">{r.name}</span>
        <span className="repo-sha">{shortSha(r.publishedCommit)}</span>
      </div>
      <div className="repo-meta">
        <span>
          {t("map.files")} {r.counts.files}
        </span>
        <span>
          {t("map.symbols")} {r.counts.symbols}
        </span>
        <span>
          {t("map.rules")} {r.counts.rules}
        </span>
        {r.counts.unresolved > 0 && (
          <span className="repo-warn">
            {t("map.unresolved")} {r.counts.unresolved}
          </span>
        )}
        {r.status !== "ready" && <span className="repo-warn">{t(`status.${r.status}`)}</span>}
      </div>
      {r.services.map((s) => (
        <div key={s.id} className="repo-svc ellipsis" title={s.hosts.join(", ")}>
          {s.hosts[0]?.replace(/^https?:\/\//, "") ?? s.name}
          {s.bus ? `  ⇢ ${s.bus}` : ""}
        </div>
      ))}
      <Handle type="source" position={Position.Right} />
    </div>
  );
}

const nodeTypes = { repo: RepoNode };

export function RepoMapView({ tab }: { tab: Tab }) {
  const t = useT();
  const wb = useWorkbench();
  const filter = wb.state.repoFilter;
  const { data } = useApi<RepoMapData>(`/api/map${filter.length ? `?repos=${filter.join(",")}` : ""}`);
  const [positions, setPositions] = useState<Record<string, { x: number; y: number }>>({});
  const sel = wb.state.selection;

  useEffect(() => {
    if (!data) return;
    layout({
      nodes: data.repos.map((r) => ({ id: r.id, width: 240, height: 92 + r.services.length * 26 })),
      edges: data.edges.map((e) => ({ id: e.id, source: e.from, target: e.to })),
    }).then((l) => setPositions(l.positions));
  }, [data]);

  const computedNodes: Node[] = useMemo(
    () =>
      (data?.repos ?? []).filter((r) => positions[r.id]).map((r) => ({
        id: r.id,
        type: "repo",
        position: positions[r.id] ?? { x: 0, y: 0 },
        data: { repo: r, selected: sel?.type === "repo" && sel.id === r.id, t },
      })),
    [data, positions, sel, t],
  );
  const { nodes, onNodesChange } = useFlowNodes(computedNodes);

  const edges: Edge[] = useMemo(() => {
    if (!data) return [];
    const name = (id: string) => data.repos.find((r) => r.id === id)?.name ?? id;
    const comm = data.edges.map((e) => {
      const onlyStale = e.stale > 0 && e.accepted === 0 && e.candidate === 0;
      const onlyCandidates = e.accepted === 0 && e.stale === 0;
      const parts = [e.http ? `${t("map.http")} ${e.http}` : null, e.event ? `${t("map.event")} ${e.event}` : null, e.manual ? `${t("map.manual")} ${e.manual}` : null].filter(Boolean);
      const color = onlyStale ? "var(--tamago)" : onlyCandidates ? "var(--sora)" : "var(--shari-2)";
      const selected = sel?.type === "edge" && sel.id === e.id;
      return {
        id: e.id,
        source: e.from,
        target: e.to,
        label: parts.join("   ") + (e.stale ? `   ⚠ ${e.stale}` : ""),
        labelBgPadding: [6, 3] as [number, number],
        labelBgBorderRadius: 4,
        style: { stroke: selected ? "var(--otoro)" : color, strokeWidth: selected ? 2.6 : 1.8, strokeDasharray: onlyStale ? "2 4" : onlyCandidates ? "6 5" : undefined },
        markerEnd: { type: MarkerType.ArrowClosed, color: selected ? "#f2a0a6" : onlyStale ? "#e8b84e" : onlyCandidates ? "#7db2e8" : "#c9c4bb", width: 18, height: 18 },
        data: { ...e, fromName: name(e.from), toName: name(e.to) },
      } satisfies Edge;
    });
    // Shared concepts have no direction: draw them left to right so they never loop around a node.
    const leftFirst = (a: string, b: string) => ((positions[a]?.x ?? 0) <= (positions[b]?.x ?? 0) ? [a, b] : [b, a]);
    const shared = data.shared.map((s) => ({
      id: s.id,
      source: leftFirst(s.a, s.b)[0],
      target: leftFirst(s.a, s.b)[1],
      label: s.concepts.map((c) => c.name).slice(0, 3).join("、") + (s.concepts.length > 3 ? ` +${s.concepts.length - 3}` : ""),
      labelStyle: { fontFamily: "var(--f-word)", fill: "#f2a0a6" },
      labelBgPadding: [6, 3] as [number, number],
      style: { stroke: "var(--otoro)", strokeWidth: 1.4, strokeDasharray: "1 5", strokeLinecap: "round" as const, opacity: 0.8 },
      selectable: false,
      data: { shared: true },
    }));
    return [...comm, ...shared];
  }, [data, sel, t, positions]);

  if (data && data.repos.length === 0) return <div className="view empty">{t("map.empty")}</div>;

  return (
    <div className="canvas">
      {nodes.length > 0 && (
      <ReactFlow
        nodes={nodes}
        edges={edges}
        onNodesChange={onNodesChange}
        nodeTypes={nodeTypes}
        minZoom={0.2}
        nodesConnectable={false}
        onNodeClick={(_, n) => wb.select({ type: "repo", id: n.id })}
        onNodeDoubleClick={(_, n) => wb.open("repo", { id: n.id }, { state: { title: (n.data as RepoNodeData).repo.name } })}
        onEdgeClick={(_, e) => !(e.data as any)?.shared && wb.select({ type: "edge", id: e.id, data: e.data })}
        proOptions={{ hideAttribution: true }}
      >
        <Background color="#253047" gap={22} size={1.2} />
        <Controls showInteractive={false} position="bottom-right" />
        <AutoFit layoutKey={positions} padding="56px" maxZoom={1.3} />
      </ReactFlow>
      )}
      <div className="legend">
        <span>
          <span className="sw" />
          {t("status.accepted")}
        </span>
        <span>
          <span className="sw dash" />
          {t("status.candidate")}
        </span>
        <span>
          <span className="sw stale" />
          {t("status.stale")}
        </span>
        <span>
          <span className="sw shared" />
          {t("map.shared")}
        </span>
      </div>
      {void tab}
    </div>
  );
}
