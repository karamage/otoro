import { useEffect } from "react";
import { useNodesInitialized, useNodesState, useReactFlow, type Node } from "@xyflow/react";

/**
 * Controlled React Flow nodes that keep their measured size when the derived node list changes
 * (selection, filters, data reloads). Without this, every new node object is hidden until it is
 * measured again.
 */
export function useFlowNodes(computed: Node[]) {
  const [nodes, setNodes, onNodesChange] = useNodesState<Node>([]);
  useEffect(() => {
    setNodes((prev) => {
      const byId = new Map(prev.map((n) => [n.id, n]));
      return computed.map((n) => {
        const p = byId.get(n.id);
        return p?.measured ? { ...n, measured: p.measured } : n;
      });
    });
  }, [computed, setNodes]);
  return { nodes, onNodesChange };
}

/** Re-fit the viewport whenever a new layout arrives (place inside <ReactFlow>). */
export function AutoFit({ layoutKey, padding = "40px", maxZoom = 1.2 }: { layoutKey: unknown; padding?: `${number}px`; maxZoom?: number }) {
  const rf = useReactFlow();
  const initialized = useNodesInitialized();
  useEffect(() => {
    if (!initialized) return;
    const h = setTimeout(() => rf.fitView({ padding, maxZoom }), 30);
    return () => clearTimeout(h);
  }, [layoutKey, initialized, rf, padding, maxZoom]);
  return null;
}
