// Generated from the TypeScript demo sources; edit here from now on.

pub const FILES: &[(&str, &[(&str, &str)])] = &[
    (
        "storefront",
        &[
            (
                "lib/api.ts",
                r#"/** Base URL of the order service. */
export const ORDERS = "https://orders.example.test";

export async function fetchOrder(id: string) {
  const res = await fetch(`${ORDERS}/orders/${id}`);
  return res.json();
}
"#,
            ),
            (
                "app/checkout/actions.ts",
                r#"import { ORDERS } from "../../lib/api";

/** 購入手続き: カートの内容で注文を確定する */
export async function checkout(cartId: string) {
  if (!cartId) throw new Error("cart is empty");
  await fetch("https://orders.example.test/orders/confirm", { method: "POST", body: JSON.stringify({ cartId }) });
}

export async function cancel(orderId: string) {
  await fetch(`${ORDERS}/orders/${orderId}/cancel`, { method: "POST" });
}
"#,
            ),
            (
                "app/api/cart/route.ts",
                r#"export async function GET() {
  return Response.json({ items: [] });
}
"#,
            ),
        ],
    ),
    (
        "orders",
        &[
            (
                "src/domain/order.ts",
                r#"/** 注文。顧客が確定させるまで変更できる */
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
"#,
            ),
            (
                "src/usecases/confirm-order.ts",
                r#"import { Order } from "../domain/order";
import { authorizePayment } from "../clients/payments";

/** 受け付けた注文を確定する */
export async function confirmOrder(order: Order) {
  if (!order.paid) throw new Error("payment required");
  if (order.items.length === 0) throw new Error("order has no items");
  await authorizePayment(order);
  bus.publish("orders.confirmed.v1", order);
}
"#,
            ),
            (
                "src/usecases/cancel-order.ts",
                r#"import { Order, OrderStatus } from "../domain/order";

export function cancelOrder(order: Order) {
  if (order.status === OrderStatus.Shipped) throw new Error("already shipped");
  bus.publish("orders.cancelled.v1", { id: order.id });
}
"#,
            ),
            (
                "src/clients/payments.ts",
                r#"export async function authorizePayment(order: { id: string }) {
  await fetch("https://payments.example.test/payments/authorize", { method: "POST", body: JSON.stringify(order) });
}
"#,
            ),
            (
                "src/http/routes.ts",
                r#"import { confirmOrder } from "../usecases/confirm-order";
import { cancelOrder } from "../usecases/cancel-order";

router.post("/orders/confirm", confirmOrder);
router.post("/orders/:id/cancel", cancelOrder);
router.get("/orders/:id", async (req, res) => {
  res.json(await loadOrder(req.params.id));
});
"#,
            ),
        ],
    ),
    (
        "payments",
        &[
            (
                "src/payments.controller.ts",
                r#"@Controller("payments")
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
"#,
            ),
            (
                "src/money.ts",
                r#"/** 決済で扱う金額。通貨ごとの最小単位で保持する */
export class Money {
  constructor(readonly amount: number, readonly currency: string) {}
}
"#,
            ),
        ],
    ),
    (
        "warehouse",
        &[(
            "src/stock.ts",
            r#"/** 在庫引当: 確定した注文の在庫を確保する */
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
"#,
        )],
    ),
    (
        "notifications",
        &[(
            "src/handlers.ts",
            r#"export function sendConfirmationMail(event: { id: string }) {
  mailer.send("order-confirmed", event.id);
}

export function notifyShipping(event: { orderId: string }) {
  mailer.send("ready-to-ship", event.orderId);
}

bus.subscribe("orders.confirmed.v1", sendConfirmationMail);
bus.subscribe("stock.reserved.v1", notifyShipping);
bus.subscribe("orders.*", (e) => audit.log(e));
"#,
        )],
    ),
];

pub const SPEC_FILES: &[(&str, &str)] = &[
    (
        "storefront",
        r#"export async function checkout() {
  await fetch("https://orders.example.test/orders/confirm", {method: "POST"});
}
"#,
    ),
    (
        "orders",
        r#"export class Order {
  constructor(public paid: boolean) {}
}
export function confirmOrder(order: Order) {
  if (!order.paid) throw new Error("payment required");
  bus.publish("orders.confirmed.v1", order);
}
router.post("/orders/confirm", confirmOrder);
"#,
    ),
    (
        "warehouse",
        r#"export function reserveStock(event: unknown) {
  inventory.reserve(event);
}
bus.subscribe("orders.confirmed.v1", reserveStock);
"#,
    ),
];
