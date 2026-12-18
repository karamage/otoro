//! The Otoro ontology schema and the shared record types.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub const SCHEMA_VERSION: i64 = 1;
pub const EXPORT_FORMAT: &str = "otoro.ontology/v1";

pub const CONCEPT_KINDS: [&str; 6] = ["Context", "Entity", "ValueObject", "UseCase", "BusinessRule", "DomainEvent"];
pub const BUSINESS_KINDS: [&str; 5] = ["Entity", "ValueObject", "UseCase", "BusinessRule", "DomainEvent"];

pub struct RelationRule {
    pub name: &'static str,
    pub from: &'static [&'static str],
    pub to: &'static [&'static str],
    pub symmetric: bool,
    pub reason_required: bool,
    pub derived: bool,
    pub ja: &'static str,
    pub en: &'static str,
}

const fn rule(
    name: &'static str,
    from: &'static [&'static str],
    to: &'static [&'static str],
    flags: (bool, bool, bool),
    ja: &'static str,
    en: &'static str,
) -> RelationRule {
    RelationRule { name, from, to, symmetric: flags.0, reason_required: flags.1, derived: flags.2, ja, en }
}

/// In the same order as the TypeScript `RELATION_RULES` object.
pub static RELATION_RULES: [RelationRule; 13] = [
    rule("actsOn", &["UseCase"], &["Entity", "ValueObject"], (false, false, false), "処理する", "acts on"),
    rule("guards", &["BusinessRule"], &["UseCase"], (false, false, false), "制約する", "guards"),
    rule("emits", &["UseCase"], &["DomainEvent"], (false, false, false), "発生させる", "emits"),
    rule("handles", &["UseCase"], &["DomainEvent"], (false, false, false), "受け取って処理する", "handles"),
    rule("correspondsTo", &BUSINESS_KINDS, &BUSINESS_KINDS, (true, true, false), "対応する", "corresponds to"),
    rule("realizes", &["Symbol"], &BUSINESS_KINDS, (false, false, false), "実装する", "realizes"),
    rule("carries", &["EventChannel"], &["DomainEvent"], (false, false, false), "運ぶ", "carries"),
    rule("calls", &["Symbol"], &["Symbol"], (false, false, true), "呼び出す", "calls"),
    rule("requests", &["Symbol"], &["HttpOperation"], (false, false, true), "HTTP を利用する", "requests"),
    rule("serves", &["Symbol"], &["HttpOperation"], (false, false, true), "HTTP を提供する", "serves"),
    rule("publishes", &["Symbol"], &["EventChannel"], (false, false, true), "発行する", "publishes"),
    rule("subscribes", &["Symbol"], &["EventChannel"], (false, false, true), "購読する", "subscribes"),
    rule("dependsOn", &["Service"], &["Service"], (false, true, false), "依存する", "depends on"),
];

pub fn relation_rule(t: &str) -> Option<&'static RelationRule> {
    RELATION_RULES.iter().find(|r| r.name == t)
}

/// Relation types a person may store in the ontology (the rest come from code).
pub fn ontology_relation_types() -> Vec<&'static str> {
    RELATION_RULES.iter().filter(|r| !r.derived).map(|r| r.name).collect()
}

/// `RELATION_RULES` as the JSON object the web UI reads from `/api/info`.
pub fn relation_rules_json() -> Value {
    let mut m = serde_json::Map::new();
    for r in RELATION_RULES.iter() {
        let mut o = serde_json::Map::new();
        o.insert("from".into(), json!(r.from));
        o.insert("to".into(), json!(r.to));
        if r.symmetric {
            o.insert("symmetric".into(), json!(true));
        }
        if r.reason_required {
            o.insert("reasonRequired".into(), json!(true));
        }
        if r.derived {
            o.insert("derived".into(), json!(true));
        }
        o.insert("label".into(), json!({ "ja": r.ja, "en": r.en }));
        m.insert(r.name.into(), Value::Object(o));
    }
    Value::Object(m)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Repo {
    pub id: String,
    pub name: String,
    pub path: String,
    #[serde(rename = "ref")]
    pub ref_: Option<String>,
    pub ref_kind: String,
    pub include: Vec<String>,
    pub exclude: Vec<String>,
    pub status: String,
    pub published_snapshot_id: Option<String>,
    pub published_commit: Option<String>,
    pub target_commit: Option<String>,
    pub analyzed_at: Option<String>,
    pub last_error: Option<String>,
    pub created_at: String,
    pub removed_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Service {
    pub id: String,
    pub repo_id: String,
    pub name: String,
    pub root_dir: String,
    pub hosts: Vec<String>,
    pub bus: Option<String>,
    pub is_default: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Concept {
    pub id: String,
    pub kind: String,
    pub name: String,
    pub definition: String,
    pub aliases: Vec<String>,
    pub context_id: Option<String>,
    pub status: String,
    pub origin: String,
    pub freshness: String,
    pub revision: i64,
    pub proposal_reason: Option<String>,
    pub draft_definition: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Relation {
    pub id: String,
    pub from_id: String,
    pub from_kind: String,
    #[serde(rename = "type")]
    pub type_: String,
    pub to_id: String,
    pub to_kind: String,
    pub origin: String,
    pub status: String,
    pub freshness: String,
    pub reason: Option<String>,
    pub revision: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Evidence {
    pub id: String,
    pub owner_type: String,
    pub owner_id: String,
    pub role: String,
    pub repo_id: String,
    pub commit: String,
    pub path: String,
    pub start_line: i64,
    pub end_line: i64,
    pub symbol: Option<String>,
    pub syntax_hash: Option<String>,
    pub method: String,
    pub note: Option<String>,
    pub state: String,
    pub stale_reason: Option<String>,
    pub current: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Occurrence {
    pub path: String,
    pub line: i64,
    pub end_line: i64,
    pub commit: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Endpoint {
    pub id: String,
    pub repo_id: String,
    pub service_id: Option<String>,
    pub symbol_id: String,
    pub kind: String,
    pub method: Option<String>,
    pub url: Option<String>,
    pub origin: Option<String>,
    pub http_path: Option<String>,
    pub bus: Option<String>,
    pub topic: Option<String>,
    pub key: Option<String>,
    pub status: String,
    pub reason: Option<String>,
    pub occurrences: Vec<Occurrence>,
    pub adapter: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Connection {
    pub id: String,
    pub kind: String,
    pub contract: String,
    pub from_endpoint_id: String,
    pub to_endpoint_id: String,
    pub from_repo_id: String,
    pub to_repo_id: String,
    pub from_symbol_id: String,
    pub to_symbol_id: String,
    pub from_symbol: String,
    pub to_symbol: String,
    pub status: String,
    pub freshness: String,
    pub stale_reason: Option<String>,
    pub rule_version: String,
    pub config: Value,
    pub detached: bool,
    pub revision: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RevisionRecord {
    pub id: String,
    pub target_type: String,
    pub target_id: String,
    pub op: String,
    pub before: Value,
    pub after: Value,
    pub actor: String,
    pub at: String,
    pub reason: Option<String>,
    pub evidence: Value,
}

pub struct ValidationIssue {
    pub code: &'static str,
    pub message: String,
}

pub fn check_relation_kinds(t: &str, from_kind: &str, to_kind: &str) -> Option<ValidationIssue> {
    let Some(rule) = relation_rule(t) else {
        return Some(ValidationIssue { code: "unknown-relation", message: format!("Unknown relation type: {t}") });
    };
    if !rule.from.contains(&from_kind) || !rule.to.contains(&to_kind) {
        return Some(ValidationIssue {
            code: "type-constraint",
            message: format!(
                "{t} は {} → {} の間にだけ結べます（指定: {from_kind} → {to_kind}） / {t} only connects {} → {} (got {from_kind} → {to_kind})",
                rule.from.join(" / "),
                rule.to.join(" / "),
                rule.from.join("|"),
                rule.to.join("|"),
            ),
        });
    }
    None
}
