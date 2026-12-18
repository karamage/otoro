import type { ElkNode, ElkExtendedEdge } from "elkjs/lib/elk.bundled.js";

// ELK is large: load it with the first graph rather than with the shell.
let elkPromise: Promise<{ layout: (g: ElkNode) => Promise<ElkNode> }> | null = null;
const getElk = () => (elkPromise ??= import("elkjs/lib/elk.bundled.js").then((m) => new m.default()));

export interface LayoutInput {
  nodes: { id: string; width: number; height: number; parent?: string | null }[];
  groups?: { id: string }[];
  edges: { id: string; source: string; target: string }[];
  direction?: "RIGHT" | "DOWN";
}

export interface LayoutResult {
  positions: Record<string, { x: number; y: number; width: number; height: number }>;
}

export async function layout(input: LayoutInput): Promise<LayoutResult> {
  const groups = new Map<string, ElkNode>();
  for (const g of input.groups ?? []) {
    groups.set(g.id, {
      id: g.id,
      children: [],
      layoutOptions: {
        "elk.algorithm": "layered",
        "elk.direction": input.direction ?? "RIGHT",
        "elk.padding": "[top=34,left=18,bottom=18,right=18]",
        "elk.spacing.nodeNode": "22",
        "elk.layered.spacing.nodeNodeBetweenLayers": "56",
      },
    });
  }
  const root: ElkNode = {
    id: "root",
    layoutOptions: {
      "elk.algorithm": "layered",
      "elk.direction": input.direction ?? "RIGHT",
      "elk.hierarchyHandling": "INCLUDE_CHILDREN",
      "elk.spacing.nodeNode": "48",
      "elk.layered.spacing.nodeNodeBetweenLayers": "110",
      "elk.layered.crossingMinimization.strategy": "LAYER_SWEEP",
      "elk.spacing.componentComponent": "70",
    },
    children: [],
    edges: [],
  };
  for (const n of input.nodes) {
    const node: ElkNode = { id: n.id, width: n.width, height: n.height };
    const parent = n.parent ? groups.get(n.parent) : undefined;
    if (parent) parent.children!.push(node);
    else root.children!.push(node);
  }
  for (const g of groups.values()) if (g.children!.length) root.children!.push(g);
  const known = new Set(input.nodes.map((n) => n.id));
  root.edges = input.edges.filter((e) => known.has(e.source) && known.has(e.target) && e.source !== e.target).map((e) => ({ id: e.id, sources: [e.source], targets: [e.target] }) as ElkExtendedEdge);
  const out = await (await getElk()).layout(root);
  const positions: LayoutResult["positions"] = {};
  const walk = (n: ElkNode) => {
    for (const c of n.children ?? []) {
      positions[c.id] = { x: c.x ?? 0, y: c.y ?? 0, width: c.width ?? 0, height: c.height ?? 0 };
      walk(c);
    }
  };
  walk(out);
  return { positions };
}
