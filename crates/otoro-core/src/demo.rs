//! `otoro demo`: five small fictional services that extend the order → stock scenario from
//! the spec. The demo registers them, analyzes them, accepts a few definitions the way a
//! person would, and leaves the rest as candidates, including one contract that drifted.

use crate::demo_files::{FILES, SPEC_FILES};
use crate::proposals::Locale;
use crate::util::{OtoroError, Result};
use crate::workspace::{AddRepoOptions, ConceptPatch, RelationInput, Workspace};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Run git in `dir` with a fixed identity and date, so demo commits are reproducible.
pub fn git(dir: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("git")
        .args(["-c", "core.hooksPath=/dev/null", "-c", "commit.gpgsign=false", "-C"])
        .arg(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "Otoro Demo")
        .env("GIT_AUTHOR_EMAIL", "demo@otoro.invalid")
        .env("GIT_COMMITTER_NAME", "Otoro Demo")
        .env("GIT_COMMITTER_EMAIL", "demo@otoro.invalid")
        .env("GIT_AUTHOR_DATE", "2026-12-17T09:00:00+09:00")
        .env("GIT_COMMITTER_DATE", "2026-12-17T09:00:00+09:00")
        .output()?;
    if !out.status.success() {
        return Err(OtoroError::new("git-failed", format!("git {} failed: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim())));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Create (or update) a Git repository with the given files and commit them. `None` deletes a file.
pub fn commit_files(dir: &Path, files: &[(&str, Option<&str>)], message: &str) -> Result<String> {
    std::fs::create_dir_all(dir)?;
    // Check this exact directory: never commit into an enclosing repository.
    if !dir.join(".git").exists() {
        git(dir, &["init", "-q", "-b", "main"])?;
    }
    for (path, content) in files {
        match content {
            None => {
                git(dir, &["rm", "-q", "--", path])?;
            }
            Some(text) => {
                let full = dir.join(path);
                if let Some(parent) = full.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::write(&full, text)?;
                git(dir, &["add", "--", path])?;
            }
        }
    }
    git(dir, &["commit", "-q", "--allow-empty", "-m", message])?;
    git(dir, &["rev-parse", "HEAD"])
}

fn settings(repo: &str) -> (Option<Vec<String>>, Option<String>) {
    let hosts = |h: &str| Some(vec![h.to_string()]);
    match repo {
        "orders" => (hosts("https://orders.example.test"), Some("commerce".into())),
        "payments" => (hosts("https://payments.example.test"), Some("commerce".into())),
        "warehouse" | "notifications" => (None, Some("commerce".into())),
        _ => (None, None),
    }
}

fn context_def(repo: &str) -> &'static str {
    match repo {
        "orders" => "注文の受付から確定・取消までを扱う",
        "storefront" => "顧客がカートから購入手続きを行う",
        "warehouse" => "在庫の引当と出荷準備を扱う",
        "payments" => "与信と返金を扱う",
        _ => "顧客や倉庫への通知を扱う",
    }
}

fn patch(name: &str, definition: Option<&str>, aliases: &[&str], context_id: Option<&String>) -> ConceptPatch {
    ConceptPatch {
        name: Some(name.into()),
        definition: definition.map(String::from),
        aliases: if aliases.is_empty() { None } else { Some(aliases.iter().map(|a| a.to_string()).collect()) },
        context_id: Some(context_id.cloned()),
        ..Default::default()
    }
}

pub fn create_demo(dir: &Path, reset: bool, locale: Option<Locale>, log: &mut dyn FnMut(&str)) -> Result<Workspace> {
    let ws_dir = dir.join("workspace");
    if reset && dir.exists() {
        std::fs::remove_dir_all(dir)?;
    }
    if ws_dir.join("otoro.db").exists() {
        log(&format!("Using the existing demo at {} (use --reset to recreate it)", dir.display()));
        return Workspace::open(&ws_dir.to_string_lossy(), false);
    }
    log(&format!("Creating 5 demo repositories in {} …", dir.join("repos").display()));
    let ws = Workspace::open(&ws_dir.to_string_lossy(), true)?;
    ws.set_name("Otoro demo — commerce")?;
    // The demo's business vocabulary is Japanese, so generated drafts follow it unless asked otherwise.
    ws.set_locale(locale.unwrap_or(Locale::Ja))?;
    let mut ids: HashMap<&str, String> = HashMap::new();
    for (name, files) in FILES.iter() {
        let path: PathBuf = dir.join("repos").join(name);
        let list: Vec<(&str, Option<&str>)> = files.iter().map(|(p, t)| (*p, Some(*t))).collect();
        commit_files(&path, &list, &format!("{name}: initial"))?;
        let (hosts, bus) = settings(name);
        let added = ws.add_repo(&AddRepoOptions { path: path.to_string_lossy().into_owned(), hosts, bus, ..Default::default() })?;
        ids.insert(name, added.repo.id);
    }
    log("Analyzing …");
    ws.analyze(&[], false, &mut |_| {})?;

    // Review the main path the way a person would.
    let ctx_names = [("orders", "受注"), ("storefront", "購買"), ("warehouse", "物流"), ("payments", "決済"), ("notifications", "通知")];
    let mut ctx: HashMap<&str, String> = HashMap::new();
    for (repo, name) in ctx_names {
        let svc = ws.list_services(Some(&ids[repo]))?.into_iter().next();
        let Some(svc) = svc else { continue };
        let found = ws.concepts(None, Some(&["Context".to_string()]), None, false)?.into_iter().find(|x| x.name == svc.name);
        if let Some(c) = found {
            let p = ConceptPatch { name: Some(name.into()), definition: Some(context_def(repo).into()), ..Default::default() };
            ctx.insert(repo, ws.accept_concept(&c.id, &p, None)?.concept.id);
        }
    }
    let find = |ws: &Workspace, name: &str, kind: &str| -> Result<Option<crate::model::Concept>> {
        Ok(ws.all_concepts()?.into_iter().find(|c| c.name == name && c.kind == kind))
    };
    let accept = |ws: &Workspace, name: &str, kind: &str, p: ConceptPatch| -> Result<()> {
        if let Some(c) = find(ws, name, kind)? {
            ws.accept_concept(&c.id, &p, None)?;
        }
        Ok(())
    };
    accept(
        &ws,
        "confirmOrder",
        "UseCase",
        patch("注文確定", Some("受け付けた注文を確定し、在庫引当と通知を開始する"), &["confirmOrder", "注文の確定"], ctx.get("orders")),
    )?;
    accept(&ws, "checkout", "UseCase", patch("購入手続き", None, &["checkout"], ctx.get("storefront")))?;
    accept(&ws, "reserveStock", "UseCase", patch("在庫引当", None, &["reserveStock", "引当"], ctx.get("warehouse")))?;
    accept(&ws, "cancelOrder", "UseCase", patch("注文取消", None, &["cancelOrder"], ctx.get("orders")))?;
    accept(&ws, "releaseStock", "UseCase", patch("引当解除", None, &["releaseStock"], ctx.get("warehouse")))?;
    accept(&ws, "Order", "Entity", patch("注文", Some("顧客が購入を確定させる単位。確定後は変更できない"), &["Order"], ctx.get("orders")))?;
    accept(&ws, "Money", "ValueObject", patch("金額", None, &["Money"], ctx.get("orders")))?;
    accept(&ws, "orders.confirmed", "DomainEvent", patch("注文確定済み", Some("注文が確定したことを知らせる"), &["orders.confirmed.v1"], ctx.get("orders")))?;
    accept(&ws, "orders.cancelled", "DomainEvent", patch("注文取消済み", None, &["orders.cancelled.v1"], ctx.get("orders")))?;
    let rules = ws.concepts(None, Some(&["BusinessRule".to_string()]), None, false)?;
    if let Some(paid) = rules.iter().find(|r| r.name.contains("!order.paid")) {
        ws.accept_concept(&paid.id, &patch("支払条件", Some("注文確定には支払済みであることが必要"), &[], ctx.get("orders")), None)?;
    }
    if let Some(shipped) = rules.iter().find(|r| r.name.contains("Shipped")) {
        ws.accept_concept(&shipped.id, &patch("出荷後は取消不可", Some("出荷済みの注文は取り消せない"), &[], ctx.get("orders")), None)?;
    }

    // Accept every relation whose both ends are accepted now, and the main connections.
    let accepted: HashSet<String> = ws.concepts(Some(&["accepted".to_string()]), None, None, false)?.into_iter().map(|c| c.id).collect();
    for r in ws.relations(None, None, Some(&["candidate".to_string()]), false)? {
        let from_ok = r.from_kind == "Symbol" || r.from_kind == "EventChannel" || accepted.contains(&r.from_id);
        if from_ok && accepted.contains(&r.to_id) {
            ws.accept_relation(&r.id, false, None, None)?;
        }
    }
    for c in ws.connections(None, false, false, Some(&["candidate".to_string()]))? {
        if ["POST /orders/confirm", "orders.confirmed.v1", "orders.cancelled.v1", "POST /orders/{}/cancel"].contains(&c.contract.as_str()) {
            ws.accept_connection(&c.id, None, None)?;
        }
    }

    // The payments team keeps its own Money type: a person links it to the same business term,
    // which the repository map shows as a shared concept between orders and payments.
    let money = find(&ws, "金額", "ValueObject")?;
    let payments_money = ws.symbols_in(Some(&ids["payments"]), None)?.into_iter().find(|s| s.name == "Money");
    if let (Some(money), Some(pm)) = (money, payments_money) {
        let existing = ws.relations(Some(&pm.id), None, None, false)?.into_iter().find(|r| r.type_ == "realizes" && r.to_id == money.id);
        match existing {
            Some(r) => {
                ws.accept_relation(&r.id, false, Some("決済側の金額表現".into()), None)?;
            }
            None => {
                ws.create_relation(&RelationInput {
                    from_id: pm.id.clone(),
                    type_: "realizes".into(),
                    to_id: money.id.clone(),
                    reason: Some("決済側の金額表現".into()),
                    status: Some("accepted".into()),
                    accept_endpoints: false,
                })?;
            }
        }
    }

    // Then the orders team renames a topic: the accepted connection must be re-reviewed (要再確認).
    let cancel = FILES
        .iter()
        .find(|(n, _)| *n == "orders")
        .and_then(|(_, f)| f.iter().find(|(p, _)| *p == "src/usecases/cancel-order.ts"))
        .map(|(_, t)| t.replacen("orders.cancelled.v1", "orders.cancelled.v2", 1))
        .unwrap_or_default();
    commit_files(&dir.join("repos").join("orders"), &[("src/usecases/cancel-order.ts", Some(&cancel))], "orders: cancelled event v2")?;
    ws.analyze(&[ids["orders"].clone()], false, &mut |_| {})?;
    log("Demo ready.");
    Ok(ws)
}

/// The three fictional repositories from the investigation memo, used by the acceptance tests.
pub fn create_spec_sample(root: &Path) -> Result<HashMap<&'static str, PathBuf>> {
    let mut paths = HashMap::new();
    for (name, text) in SPEC_FILES.iter() {
        let p = root.join(name);
        commit_files(&p, &[("index.ts", Some(text))], name)?;
        paths.insert(*name, p);
    }
    Ok(paths)
}

/// Hosts and bus per spec-sample repository.
pub fn spec_settings(name: &str) -> (Vec<String>, Option<String>) {
    match name {
        "orders" => (vec!["https://orders.example.test".into()], Some("commerce".into())),
        "warehouse" => (vec![], Some("commerce".into())),
        _ => (vec![], None),
    }
}

/// The `index.ts` content of a spec-sample repository.
pub fn spec_file(name: &str) -> &'static str {
    SPEC_FILES.iter().find(|(n, _)| *n == name).map(|(_, t)| *t).unwrap_or("")
}
