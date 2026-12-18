/**
 * The three fictional repositories from the investigation memo (docs/graphify.md §4),
 * used by the acceptance tests and by `otoro demo`.
 */
import { join } from "node:path";
import { commitFiles } from "./gitfixture.ts";

export const SPEC_FILES = {
  storefront: `export async function checkout() {
  await fetch("https://orders.example.test/orders/confirm", {method: "POST"});
}
`,
  orders: `export class Order {
  constructor(public paid: boolean) {}
}
export function confirmOrder(order: Order) {
  if (!order.paid) throw new Error("payment required");
  bus.publish("orders.confirmed.v1", order);
}
router.post("/orders/confirm", confirmOrder);
`,
  warehouse: `export function reserveStock(event: unknown) {
  inventory.reserve(event);
}
bus.subscribe("orders.confirmed.v1", reserveStock);
`,
};

export function createSpecSample(root: string) {
  const paths = {
    storefront: join(root, "storefront"),
    orders: join(root, "orders"),
    warehouse: join(root, "warehouse"),
  };
  commitFiles(paths.storefront, { "index.ts": SPEC_FILES.storefront }, "storefront");
  commitFiles(paths.orders, { "index.ts": SPEC_FILES.orders }, "orders");
  commitFiles(paths.warehouse, { "index.ts": SPEC_FILES.warehouse }, "warehouse");
  return paths;
}

export const SPEC_SETTINGS = {
  storefront: { hosts: [] as string[], bus: null as string | null },
  orders: { hosts: ["https://orders.example.test"], bus: "commerce" },
  warehouse: { hosts: [] as string[], bus: "commerce" },
};
