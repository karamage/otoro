/**
 * `otoro demo`: five small fictional services that extend the order → stock scenario from
 * the spec. The demo registers them, analyzes them, accepts a few definitions the way a
 * person would, and leaves the rest as candidates, including one contract that drifted.
 */
import { existsSync, rmSync } from "node:fs";
import { join } from "node:path";
import { Workspace } from "../core/workspace.ts";
import { commitFiles } from "./gitfixture.ts";

const FILES = {
  storefront: {
    "lib/api.ts": `/** Base URL of the order service. */
export const ORDERS = "https://orders.example.test";

export async function fetchOrder(id: string) {
  const res = await fetch(\`\${ORDERS}/orders/\${id}\`);
  return res.json();
}
`,
    "app/checkout/actions.ts": `import { ORDERS } from "../../lib/api";

/** 購入手続き: カートの内容で注文を確定する */
export async function checkout(cartId: string) {
  if (!cartId) throw new Error("cart is empty");
  await fetch("https://orders.example.test/orders/confirm", { method: "POST", body: JSON.stringify({ cartId }) });
}

export async function cancel(orderId: string) {
  await fetch(\`\${ORDERS}/orders/\${orderId}/cancel\`, { method: "POST" });
}
`,
    "app/api/cart/route.ts": `export async function GET() {
  return Response.json({ items: [] });
}
`,
  },
  orders: {
    "src/domain/order.ts": `/** 注文。顧客が確定させるまで変更できる */
export class Order {
  constructor(
    public readonly id: string,
    public status: OrderStatus,
    public paid: boolean,
    public items: LineItem[],
  ) {}
}

/** 金額。通貨と組で扱う */
export class Money {
  constructor(public readonly amount: number, public readonly currency: string) {}
}

export interface LineItem {
  readonly sku: string;
  readonly quantity: number;
}

export enum OrderStatus {
  Draft = "draft",
  Confirmed = "confirmed",
  Shipped = "shipped",
  Cancelled = "cancelled",
}
`,
    "src/usecases/confirm-order.ts": `import { Order } from "../domain/order";
import { authorizePayment } from "../clients/payments";

/** 受け付けた注文を確定する */
export async function confirmOrder(order: Order) {
  if (!order.paid) throw new Error("payment required");
  if (order.items.length === 0) throw new Error("order has no items");
  await authorizePayment(order);
  bus.publish("orders.confirmed.v1", order);
}
`,
    "src/usecases/cancel-order.ts": `import { Order, OrderStatus } from "../domain/order";

export function cancelOrder(order: Order) {
  if (order.status === OrderStatus.Shipped) throw new Error("already shipped");
  bus.publish("orders.cancelled.v1", { id: order.id });
}
`,
    "src/clients/payments.ts": `export async function authorizePayment(order: { id: string }) {
  await fetch("https://payments.example.test/payments/authorize", { method: "POST", body: JSON.stringify(order) });
}
`,
    "src/http/routes.ts": `import { confirmOrder } from "../usecases/confirm-order";
import { cancelOrder } from "../usecases/cancel-order";

router.post("/orders/confirm", confirmOrder);
router.post("/orders/:id/cancel", cancelOrder);
router.get("/orders/:id", async (req, res) => {
  res.json(await loadOrder(req.params.id));
});
`,
  },
  payments: {
    "src/payments.controller.ts": `@Controller("payments")
export class PaymentsController {
  /** 与信を確保する */
  @Post("authorize")
  authorize(body: { id: string; amount: number }) {
    if (body.amount <= 0) throw new Error("amount must be positive");
    this.bus.publish("payments.authorized.v1", body);
  }

  @Post("refund")
  refund(body: { id: string }) {
    this.bus.publish("payments.refunded.v1", body);
  }
}
`,
    "src/money.ts": `/** 決済で扱う金額。通貨ごとの最小単位で保持する */
export class Money {
  constructor(readonly amount: number, readonly currency: string) {}
}
`,
  },
  warehouse: {
    "src/stock.ts": `/** 在庫引当: 確定した注文の在庫を確保する */
export function reserveStock(event: { id: string; items: { sku: string; quantity: number }[] }) {
  for (const item of event.items) {
    if (inventory.available(item.sku) < item.quantity) throw new Error("insufficient stock");
  }
  inventory.reserve(event);
  bus.publish("stock.reserved.v1", { orderId: event.id });
}

export function releaseStock(event: { id: string }) {
  inventory.release(event.id);
}

bus.subscribe("orders.confirmed.v1", reserveStock);
bus.subscribe("orders.cancelled.v1", releaseStock);
`,
  },
  notifications: {
    "src/handlers.ts": `export function sendConfirmationMail(event: { id: string }) {
  mailer.send("order-confirmed", event.id);
}

export function notifyShipping(event: { orderId: string }) {
  mailer.send("ready-to-ship", event.orderId);
}

bus.subscribe("orders.confirmed.v1", sendConfirmationMail);
bus.subscribe("stock.reserved.v1", notifyShipping);
bus.subscribe("orders.*", (e) => audit.log(e));
`,
  },
};

const SETTINGS: Record<keyof typeof FILES, { hosts?: string[]; bus?: string }> = {
  storefront: {},
  orders: { hosts: ["https://orders.example.test"], bus: "commerce" },
  payments: { hosts: ["https://payments.example.test"], bus: "commerce" },
  warehouse: { bus: "commerce" },
  notifications: { bus: "commerce" },
};

export async function createDemo(dir: string, opts: { reset?: boolean; locale?: "ja" | "en"; log?: (m: string) => void } = {}): Promise<Workspace> {
  const log = opts.log ?? (() => {});
  const wsDir = join(dir, "workspace");
  if (opts.reset) rmSync(dir, { recursive: true, force: true });
  if (existsSync(join(wsDir, "otoro.db"))) {
    log(`Using the existing demo at ${dir} (use --reset to recreate it)`);
    return Workspace.open(wsDir);
  }
  log(`Creating 5 demo repositories in ${join(dir, "repos")} …`);
  const ws = Workspace.open(wsDir, { create: true });
  ws.setName("Otoro demo — commerce");
  // The demo's business vocabulary is Japanese, so generated drafts follow it unless asked otherwise.
  ws.setLocale(opts.locale ?? "ja");
  const ids: Record<string, string> = {};
  for (const [name, files] of Object.entries(FILES)) {
    const path = join(dir, "repos", name);
    commitFiles(path, files, `${name}: initial`);
    const s = SETTINGS[name as keyof typeof FILES];
    ids[name] = (await ws.addRepo({ path, hosts: s.hosts, bus: s.bus })).repo.id;
  }
  log("Analyzing …");
  await ws.analyze();

  // Review the main path the way a person would.
  const ctxNames: Record<string, string> = { orders: "受注", storefront: "購買", warehouse: "物流", payments: "決済", notifications: "通知" };
  const ctx: Record<string, string> = {};
  for (const [repo, name] of Object.entries(ctxNames)) {
    const svc = ws.listServices(ids[repo])[0];
    const c = ws.concepts({ kind: ["Context"] }).find((x) => x.name === svc.name);
    if (c) ctx[repo] = ws.acceptConcept(c.id, { name, definition: CONTEXT_DEFS[repo] }).id;
  }
  const find = (name: string, kind: string) => ws.concepts().find((c) => c.name === name && c.kind === kind);
  const accept = (name: string, kind: string, patch: Parameters<Workspace["acceptConcept"]>[1]) => {
    const c = find(name, kind);
    return c ? ws.acceptConcept(c.id, patch) : null;
  };
  const confirm = accept("confirmOrder", "UseCase", { name: "注文確定", definition: "受け付けた注文を確定し、在庫引当と通知を開始する", aliases: ["confirmOrder", "注文の確定"], contextId: ctx.orders });
  accept("checkout", "UseCase", { name: "購入手続き", aliases: ["checkout"], contextId: ctx.storefront });
  accept("reserveStock", "UseCase", { name: "在庫引当", aliases: ["reserveStock", "引当"], contextId: ctx.warehouse });
  accept("cancelOrder", "UseCase", { name: "注文取消", aliases: ["cancelOrder"], contextId: ctx.orders });
  accept("releaseStock", "UseCase", { name: "引当解除", aliases: ["releaseStock"], contextId: ctx.warehouse });
  accept("Order", "Entity", { name: "注文", aliases: ["Order"], definition: "顧客が購入を確定させる単位。確定後は変更できない", contextId: ctx.orders });
  accept("Money", "ValueObject", { name: "金額", aliases: ["Money"], contextId: ctx.orders });
  accept("orders.confirmed", "DomainEvent", { name: "注文確定済み", aliases: ["orders.confirmed.v1"], definition: "注文が確定したことを知らせる", contextId: ctx.orders });
  accept("orders.cancelled", "DomainEvent", { name: "注文取消済み", aliases: ["orders.cancelled.v1"], contextId: ctx.orders });
  const rules = ws.concepts({ kind: ["BusinessRule"] });
  const paid = rules.find((r) => r.name.includes("!order.paid"));
  if (paid) ws.acceptConcept(paid.id, { name: "支払条件", definition: "注文確定には支払済みであることが必要", contextId: ctx.orders });
  const shipped = rules.find((r) => r.name.includes("Shipped"));
  if (shipped) ws.acceptConcept(shipped.id, { name: "出荷後は取消不可", definition: "出荷済みの注文は取り消せない", contextId: ctx.orders });

  // Accept every relation whose both ends are accepted now, and the main connections.
  const accepted = new Set(ws.concepts({ status: ["accepted"] }).map((c) => c.id));
  for (const r of ws.relations({ status: ["candidate"] })) {
    const fromOk = r.fromKind === "Symbol" || r.fromKind === "EventChannel" || accepted.has(r.fromId);
    if (fromOk && accepted.has(r.toId)) ws.acceptRelation(r.id);
  }
  for (const c of ws.connections({ status: ["candidate"] })) {
    if (["POST /orders/confirm", "orders.confirmed.v1", "orders.cancelled.v1", "POST /orders/{}/cancel"].includes(c.contract)) ws.acceptConnection(c.id);
  }

  // The payments team keeps its own Money type: a person links it to the same business term,
  // which the repository map shows as a shared concept between orders and payments.
  const money = find("金額", "ValueObject");
  const paymentsMoney = ws.symbols({ repoId: ids.payments }).find((s) => s.name === "Money");
  if (money && paymentsMoney) {
    const existing = ws.relations({ nodeId: paymentsMoney.id }).find((r) => r.type === "realizes" && r.toId === money.id);
    if (existing) ws.acceptRelation(existing.id, { reason: "決済側の金額表現" });
    else ws.createRelation({ fromId: paymentsMoney.id, type: "realizes", toId: money.id, status: "accepted", reason: "決済側の金額表現" });
  }

  // Then the orders team renames a topic: the accepted connection must be re-reviewed (要再確認).
  commitFiles(join(dir, "repos", "orders"), { "src/usecases/cancel-order.ts": FILES.orders["src/usecases/cancel-order.ts"].replace("orders.cancelled.v1", "orders.cancelled.v2") }, "orders: cancelled event v2");
  await ws.analyze([ids.orders]);
  void confirm;
  log("Demo ready.");
  return ws;
}

const CONTEXT_DEFS: Record<string, string> = {
  orders: "注文の受付から確定・取消までを扱う",
  storefront: "顧客がカートから購入手続きを行う",
  warehouse: "在庫の引当と出荷準備を扱う",
  payments: "与信と返金を扱う",
  notifications: "顧客や倉庫への通知を扱う",
};
