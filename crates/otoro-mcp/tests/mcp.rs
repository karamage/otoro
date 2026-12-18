//! The MCP server negotiates, lists its tools and answers with evidence from a real workspace.

use otoro_mcp::handle_message;
use serde_json::{json, Value};

fn call(dir: &str, name: &str, args: Value) -> Value {
    let r = handle_message(dir, &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": args } })).unwrap();
    r["result"].clone()
}

fn text(v: &Value) -> Value {
    serde_json::from_str(v["content"][0]["text"].as_str().unwrap()).unwrap_or(Value::Null)
}

#[test]
fn speaks_mcp_over_the_demo() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = otoro_core::demo::create_demo(tmp.path(), false, None, &mut |_| {}).unwrap();
    let dir = ws.dir.clone();
    drop(ws);

    let init = handle_message(&dir, &json!({ "jsonrpc": "2.0", "id": 0, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "t", "version": "1" } } })).unwrap();
    assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(init["result"]["serverInfo"]["name"], "otoro");
    assert!(handle_message(&dir, &json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })).is_none());

    let list = handle_message(&dir, &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" })).unwrap();
    assert_eq!(list["result"]["tools"].as_array().unwrap().len(), 9);

    let concept = text(&call(&dir, "get_concept", json!({ "term": "注文確定" })));
    assert_eq!(concept["kind"], "UseCase");
    assert!(concept["evidence"].as_array().unwrap().iter().any(|e| e["at"].as_str().unwrap().starts_with("orders/src/usecases/confirm-order.ts:")));

    let impact = text(&call(&dir, "impact", json!({ "term": "注文確定" })));
    assert!(impact["reaches"].as_array().unwrap().iter().any(|h| h["target"] == "storefront:checkout"));

    let bad = call(&dir, "search_domain", json!({ "query": "x", "limit": 500 }));
    assert_eq!(bad["isError"], true);

    assert_eq!(call(&dir, "propose_concept", json!({ "kind": "Policy", "name": "返品期限", "rationale": "test" }))["isError"], true);
    let proposed = text(&call(&dir, "propose_concept", json!({ "kind": "BusinessRule", "name": "返品期限", "rationale": "test" })));
    assert_eq!(proposed["status"], "candidate");

    let unknown = handle_message(&dir, &json!({ "jsonrpc": "2.0", "id": 9, "method": "resources/list" })).unwrap();
    assert_eq!(unknown["error"]["code"], -32601);
}
