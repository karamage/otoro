//! Cross-repository contract matching. A pure, order-independent function of all
//! registered endpoints and service settings, so the result never depends on the order in
//! which repositories were registered or analyzed.

use crate::hash;
use crate::model::{Endpoint, Service};
use crate::util::{js_cmp, stable_json};
use indexmap::IndexMap;
use regex::Regex;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::LazyLock;

pub const MATCH_RULES_VERSION: &str = "match/2";

#[derive(Debug, Clone)]
pub struct ConnectionCandidate {
    pub id: String,
    pub kind: &'static str,
    pub contract: String,
    pub from: Endpoint,
    pub to: Endpoint,
    pub matched_by: &'static str,
    pub config: Value,
}

#[derive(Debug, Clone)]
pub struct EndpointStatus {
    pub status: String,
    pub reason: Option<String>,
    pub options: Option<Vec<String>>,
}

#[derive(Debug, Default)]
pub struct MatchResult {
    pub candidates: Vec<ConnectionCandidate>,
    pub status: IndexMap<String, EndpointStatus>,
}

static TRAILING_SLASH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"/+$").unwrap());
static SCHEME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^https?://").unwrap());

pub fn normalize_host(h: &str) -> String {
    TRAILING_SLASH.replace(&crate::util::js_trim(h).to_lowercase(), "").into_owned()
}

fn host_matches(configured: &str, origin: &str) -> bool {
    let c = normalize_host(configured);
    if SCHEME.is_match(&c) {
        return c == origin;
    }
    SCHEME.replace(origin, "") == c
}

fn template_match(serve_path: &str, req_path: &str) -> bool {
    let a: Vec<&str> = serve_path.split('/').collect();
    let b: Vec<&str> = req_path.split('/').collect();
    a.len() == b.len() && a.iter().zip(b.iter()).all(|(s, r)| s == r || (*s == "{}" && !r.is_empty()))
}

pub fn connection_id(kind: &str, from_endpoint: &str, to_endpoint: &str, contract: &str) -> String {
    format!("cn_{}", hash!(kind, from_endpoint, to_endpoint, contract))
}

fn set(status: &mut IndexMap<String, EndpointStatus>, id: &str, st: &str, reason: Option<String>) {
    status.insert(id.to_string(), EndpointStatus { status: st.to_string(), reason, options: None });
}

pub fn match_contracts(endpoints: &[Endpoint], services: &[Service]) -> MatchResult {
    let mut status: IndexMap<String, EndpointStatus> = IndexMap::new();
    let mut candidates: Vec<ConnectionCandidate> = Vec::new();
    let mut sorted: Vec<&Endpoint> = endpoints.iter().collect();
    sorted.sort_by(|a, b| js_cmp(&a.id, &b.id));

    for e in sorted.iter() {
        set(&mut status, &e.id, &e.status, e.reason.clone());
    }

    // ── HTTP ──
    let serves: Vec<&Endpoint> = sorted.iter().copied().filter(|e| e.kind == "http-serve" && e.key.is_some() && e.status != "unresolved").collect();
    let mut matched_serves: HashSet<String> = HashSet::new();
    for req in sorted.iter().filter(|e| e.kind == "http-request") {
        if req.status == "unresolved" || req.key.is_none() || req.origin.is_none() {
            continue;
        }
        let origin = req.origin.as_deref().unwrap();
        let req_key = req.key.as_deref().unwrap();
        let owners: Vec<&Service> = services.iter().filter(|s| s.hosts.iter().any(|h| host_matches(h, origin))).collect();
        if owners.is_empty() {
            set(&mut status, &req.id, "config-missing", Some(format!("宛先 {origin} に対応するサービスが未設定です / no service is mapped to {origin}")));
            continue;
        }
        let owner_ids: HashSet<&str> = owners.iter().map(|s| s.id.as_str()).collect();
        let pool: Vec<&Endpoint> = serves.iter().copied().filter(|s| s.service_id.as_deref().map(|id| owner_ids.contains(id)).unwrap_or(false)).collect();
        let same_method = |s: &Endpoint| s.method == req.method || s.method.as_deref() == Some("ALL");
        let mut matches: Vec<&Endpoint> = pool.iter().copied().filter(|s| same_method(s) && s.http_path == req.http_path).collect();
        let mut matched_by = "exact";
        if matches.is_empty() {
            matches = pool
                .iter()
                .copied()
                .filter(|s| same_method(s) && template_match(s.http_path.as_deref().unwrap_or(""), req.http_path.as_deref().unwrap_or("")))
                .collect();
            matched_by = "path-template";
        }
        if matches.is_empty() {
            let same_path: Vec<&Endpoint> = pool.iter().copied().filter(|s| s.http_path == req.http_path).collect();
            let reason = if !same_path.is_empty() {
                format!(
                    "同じパスはあるがメソッドが異なります ({}) / path exists with a different method",
                    same_path.iter().map(|s| s.method.clone().unwrap_or_default()).collect::<Vec<_>>().join(", ")
                )
            } else {
                format!(
                    "{} に {req_key} の提供先がありません / no provider for {req_key}",
                    owners.iter().map(|o| o.name.as_str()).collect::<Vec<_>>().join(", ")
                )
            };
            set(&mut status, &req.id, "no-match", Some(reason));
            continue;
        }
        if matches.len() > 1 {
            status.insert(
                req.id.clone(),
                EndpointStatus {
                    status: "ambiguous".into(),
                    reason: Some(format!(
                        "提供先が {} 件あるため自動選択しません / {} providers match; not choosing automatically",
                        matches.len(),
                        matches.len()
                    )),
                    options: Some(matches.iter().map(|m| m.id.clone()).collect()),
                },
            );
            continue;
        }
        let to = matches[0];
        matched_serves.insert(to.id.clone());
        set(&mut status, &req.id, "matched", None);
        let to_svc = to.service_id.clone().unwrap_or_default();
        let svc = services.iter().find(|s| s.id == to_svc);
        candidates.push(ConnectionCandidate {
            id: connection_id("http", &req.id, &to.id, &format!("{req_key}@{to_svc}")),
            kind: "http",
            contract: req_key.to_string(),
            from: (*req).clone(),
            to: to.clone(),
            matched_by,
            config: json!({
                "service": svc.map(|s| s.name.clone()).unwrap_or_else(|| to_svc.clone()),
                "serviceId": to.service_id,
                "hosts": svc.map(|s| s.hosts.clone()).unwrap_or_default(),
                "origin": req.origin,
                "rules": MATCH_RULES_VERSION,
            }),
        });
    }
    for s in serves.iter() {
        if matched_serves.contains(&s.id) {
            set(&mut status, &s.id, "matched", None);
        } else {
            set(&mut status, &s.id, "no-match", Some("このルートを呼び出す登録済みリポジトリはありません / no registered caller".into()));
        }
    }

    // ── Events ──
    let subs: Vec<&Endpoint> = sorted.iter().copied().filter(|e| e.kind == "event-subscribe" && e.key.is_some() && e.status != "unresolved").collect();
    let pubs: Vec<&Endpoint> = sorted.iter().copied().filter(|e| e.kind == "event-publish" && e.key.is_some() && e.status != "unresolved").collect();
    let mut matched_subs: HashSet<String> = HashSet::new();
    let no_bus = "イベントバスが未設定です / no event bus configured for this service";
    for s in subs.iter() {
        if s.bus.is_none() {
            set(&mut status, &s.id, "config-missing", Some(no_bus.into()));
        }
    }
    for p in pubs.iter() {
        let Some(bus) = p.bus.as_deref() else {
            set(&mut status, &p.id, "config-missing", Some(no_bus.into()));
            continue;
        };
        let key = p.key.as_deref().unwrap();
        let targets: Vec<&Endpoint> = subs.iter().copied().filter(|s| s.bus.as_deref() == Some(bus) && s.key.as_deref() == Some(key)).collect();
        if targets.is_empty() {
            let other_bus: Vec<&Endpoint> =
                subs.iter().copied().filter(|s| s.key.as_deref() == Some(key) && s.bus.is_some() && s.bus.as_deref() != Some(bus)).collect();
            let reason = if !other_bus.is_empty() {
                let mut buses: Vec<String> = Vec::new();
                for s in other_bus.iter() {
                    let b = s.bus.clone().unwrap();
                    if !buses.contains(&b) {
                        buses.push(b);
                    }
                }
                format!("同じトピックの購読は別のバスにあります ({}) / subscribers exist on another bus", buses.join(", "))
            } else {
                format!("{bus} 上に {key} の購読がありません / no subscriber for {key} on {bus}")
            };
            set(&mut status, &p.id, "no-match", Some(reason));
            continue;
        }
        set(&mut status, &p.id, "matched", None);
        for t in targets {
            matched_subs.insert(t.id.clone());
            candidates.push(ConnectionCandidate {
                id: connection_id("event", &p.id, &t.id, &format!("{bus}:{key}")),
                kind: "event",
                contract: key.to_string(),
                from: (*p).clone(),
                to: t.clone(),
                matched_by: "exact",
                config: json!({ "bus": bus, "rules": MATCH_RULES_VERSION }),
            });
        }
    }
    for s in subs.iter() {
        let Some(bus) = s.bus.as_deref() else { continue };
        if matched_subs.contains(&s.id) {
            set(&mut status, &s.id, "matched", None);
        } else {
            let key = s.key.as_deref().unwrap();
            let versions: Vec<&Endpoint> =
                pubs.iter().copied().filter(|p| p.bus.as_deref() == Some(bus) && p.key.as_deref().map(|k| same_family(k, key)).unwrap_or(false)).collect();
            let reason = if !versions.is_empty() {
                let list = versions.iter().map(|v| v.key.clone().unwrap_or_default()).collect::<Vec<_>>().join(", ");
                format!("発行されているのは {list} です / only {list} is published")
            } else {
                format!("{bus} 上に {key} の発行がありません / nothing publishes {key} on {bus}")
            };
            set(&mut status, &s.id, "no-match", Some(reason));
        }
    }

    candidates.sort_by(|a, b| js_cmp(&a.id, &b.id));
    MatchResult { candidates, status }
}

static FAMILY_VERSION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)([._:\-/])v\d+$").unwrap());
static FAMILY_AT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)@v?\d+$").unwrap());

/// "orders.confirmed.v1" and "orders.confirmed.v2" belong to the same event family.
pub fn topic_family(topic: &str) -> String {
    let a = FAMILY_VERSION.replace(topic, "");
    FAMILY_AT.replace(&a, "").into_owned()
}

fn same_family(a: &str, b: &str) -> bool {
    topic_family(a) == topic_family(b)
}

pub fn config_fingerprint(services: &[Service]) -> String {
    let mut sorted: Vec<&Service> = services.iter().collect();
    sorted.sort_by(|a, b| js_cmp(&a.id, &b.id));
    let v: Vec<Value> = sorted
        .iter()
        .map(|s| {
            let mut hosts = s.hosts.clone();
            hosts.sort_by(|a, b| js_cmp(a, b));
            json!({ "id": s.id, "root": s.root_dir, "hosts": hosts, "bus": s.bus })
        })
        .collect();
    hash!(stable_json(&Value::Array(v)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn families() {
        assert_eq!(topic_family("orders.confirmed.v1"), "orders.confirmed");
        assert_eq!(topic_family("orders.confirmed@2"), "orders.confirmed");
        assert_eq!(topic_family("orders/confirmed/V3"), "orders/confirmed");
    }

    #[test]
    fn hosts() {
        assert!(host_matches("https://orders.internal/", "https://orders.internal"));
        assert!(host_matches("orders.internal", "http://orders.internal"));
        assert!(!host_matches("https://orders.internal", "http://orders.internal"));
    }
}
