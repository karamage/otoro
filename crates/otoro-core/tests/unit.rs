//! Unit checks for the extractor, file selection and search folding.

use otoro_core::analyzer::extract::{extract_file, ValueRef};
use otoro_core::filter::select_files;
use otoro_core::git::TreeEntry;
use otoro_core::util::{fold_for_search, normalize_code};

fn lit(v: &ValueRef) -> Option<&str> {
    match v {
        ValueRef::Literal { value, .. } => Some(value),
        _ => None,
    }
}

#[test]
fn reads_express_routes_fetch_calls_and_event_publishing() {
    let f = extract_file(
        "routes.ts",
        "import { confirm } from \"./confirm\";\nrouter.post(\"/orders/confirm\", confirm);\nexport async function checkout() {\n  await fetch(\"https://orders.example.test/orders/confirm\", { method: \"POST\" });\n  bus.publish(\"orders.confirmed.v1\", {});\n}",
    );
    assert!(f.parse_errors.is_empty());
    assert_eq!(f.routes.len(), 1);
    assert_eq!(f.routes[0].method, "POST");
    assert_eq!(lit(&f.routes[0].path), Some("/orders/confirm"));
    assert_eq!(f.http_requests[0].method.as_deref(), Some("POST"));
    assert_eq!(lit(&f.http_requests[0].url), Some("https://orders.example.test/orders/confirm"));
    assert_eq!(lit(&f.publishes[0].topic), Some("orders.confirmed.v1"));
}

#[test]
fn joins_nestjs_controller_and_method_decorators() {
    let f = extract_file("payments.controller.ts", "@Controller(\"payments\")\nexport class PaymentsController {\n  @Post(\"authorize\")\n  authorize() {}\n}");
    let routes: Vec<String> = f.routes.iter().map(|r| format!("{} {}", r.method, lit(&r.path).unwrap_or("?"))).collect();
    assert_eq!(routes, vec!["POST /payments/authorize"]);
}

#[test]
fn turns_guard_clauses_and_assertions_into_reject_conditions() {
    let f = extract_file(
        "order.ts",
        "export function confirmOrder(order: { paid: boolean; total: number }) {\n  if (!order.paid) throw new Error(\"unpaid\");\n  assert(order.total > 0);\n}",
    );
    let g: Vec<&str> = f.guards.iter().map(|g| g.reject_when.as_str()).collect();
    assert_eq!(g, vec!["!order.paid", "!(order.total > 0)"]);
    assert_eq!(f.guards[0].message.as_deref(), Some("unpaid"));
}

#[test]
fn a_guarded_branch_with_else_is_not_a_rule() {
    let f = extract_file("x.ts", "export function f(a: number) { if (a > 1) { throw new Error(\"x\"); } else { return a; } }");
    assert!(f.guards.is_empty());
}

#[test]
fn keeps_unknown_url_parts_as_named_holes() {
    let f = extract_file("x.ts", "export async function f(base: string) { await fetch(base + \"/x\"); }");
    match &f.http_requests[0].url {
        ValueRef::Literal { .. } => panic!("must not be a literal"),
        ValueRef::Template { holes, .. } => assert_eq!(holes[0].as_deref(), Some("base")),
        ValueRef::Dynamic { .. } => {}
    }
}

#[test]
fn reports_syntax_errors_with_a_position() {
    let f = extract_file("broken.ts", "export function (");
    assert!(!f.parse_errors.is_empty());
    assert_eq!(f.parse_errors[0].line, 1);
}

#[test]
fn hashes_code_by_meaning_not_whitespace() {
    assert_eq!(normalize_code("if ( a&&b )  throw x"), normalize_code("if(a && b) throw x"));
}

fn entry(path: &str, mode: &str, size: u64) -> TreeEntry {
    TreeEntry { mode: mode.into(), kind: "blob".into(), sha: path.into(), size, path: path.into() }
}

#[test]
fn excludes_secrets_dependencies_generated_symlinks_and_declarations() {
    let sel = select_files(
        &[
            entry("src/order.ts", "100644", 10),
            entry(".env", "100644", 10),
            entry("config/.env.production", "100644", 10),
            entry("node_modules/x/index.ts", "100644", 10),
            entry("dist/out.ts", "100644", 10),
            entry("types/global.d.ts", "100644", 10),
            entry("src/link.ts", "120000", 10),
            entry("src/big.ts", "100644", 5_000_000),
        ],
        &[],
        &[],
    );
    let files: Vec<&str> = sel.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(files, vec!["src/order.ts"]);
    let reason = |p: &str| sel.excluded.iter().find(|e| e.path == p).map(|e| e.reason);
    assert_eq!(reason(".env"), Some("secret"));
    assert_eq!(sel.summary.get("dependency"), Some(&1));
    assert_eq!(reason("dist/out.ts"), Some("generated"));
    assert_eq!(reason("src/link.ts"), Some("symlink"));
    assert_eq!(reason("src/big.ts"), Some("too-large"));
}

#[test]
fn applies_include_and_exclude_globs() {
    let sel = select_files(
        &[entry("src/a.ts", "100644", 10), entry("src/legacy/b.ts", "100644", 10), entry("scripts/c.ts", "100644", 10)],
        &["src".into()],
        &["**/legacy/**".into()],
    );
    let files: Vec<&str> = sel.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(files, vec!["src/a.ts"]);
}

#[test]
fn search_folding_matches_kana_and_splits_camel_case() {
    assert_eq!(fold_for_search("ヒキアテ"), fold_for_search("ひきあて"));
    assert!(fold_for_search("reserveStock").contains("reserve stock"));
}
