//! Candidate generation. Proposals are a deterministic function of the published
//! code facts of every registered repository: no external AI, every proposal carries the
//! code location it came from, and the same input always yields the same keys.

use crate::analyzer::link::{GuardFact, LinkedSymbol};
use crate::hash;
use crate::matcher::topic_family;
use crate::model::{Endpoint, Service};
use crate::util::js_cmp;
use indexmap::IndexMap;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Locale {
    Ja,
    En,
}

impl Locale {
    pub fn as_str(&self) -> &'static str {
        match self {
            Locale::Ja => "ja",
            Locale::En => "en",
        }
    }
    pub fn parse(s: &str) -> Option<Locale> {
        match s {
            "ja" => Some(Locale::Ja),
            "en" => Some(Locale::En),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct EvidenceDraft {
    pub role: String,
    /// Stable anchor (symbol / endpoint / guard function) so line moves keep the same evidence.
    pub anchor: String,
    pub repo_id: String,
    pub commit: String,
    pub path: String,
    pub start_line: i64,
    pub end_line: i64,
    pub symbol: Option<String>,
    pub syntax_hash: Option<String>,
    pub method: String,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ConceptProposal {
    pub key: String,
    pub kind: String,
    pub concept_kind: String,
    pub name: String,
    pub definition: String,
    pub aliases: Vec<String>,
    pub reason: String,
    pub score: f64,
    pub context_key: Option<String>,
    pub family: Option<String>,
    pub input_hash: String,
    pub evidence: Vec<EvidenceDraft>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum ProposalEnd {
    Proposal {
        proposal: String,
    },
    Node {
        node: String,
        #[serde(rename = "nodeKind")]
        node_kind: String,
    },
}

impl ProposalEnd {
    fn key(&self) -> &str {
        match self {
            ProposalEnd::Proposal { proposal } => proposal,
            ProposalEnd::Node { node, .. } => node,
        }
    }
    fn proposal(p: &str) -> Self {
        ProposalEnd::Proposal { proposal: p.to_string() }
    }
    fn node(n: &str, kind: &str) -> Self {
        ProposalEnd::Node { node: n.to_string(), node_kind: kind.to_string() }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RelationProposal {
    pub key: String,
    pub kind: String,
    #[serde(rename = "type")]
    pub type_: String,
    pub from: ProposalEnd,
    pub to: ProposalEnd,
    pub reason: String,
    pub input_hash: String,
    pub evidence: Vec<EvidenceDraft>,
}

#[derive(Debug, Default)]
pub struct FactSet {
    pub services: Vec<Service>,
    pub symbols: Vec<LinkedSymbol>,
    pub endpoints: Vec<Endpoint>,
    pub guards: Vec<GuardFact>,
}

#[derive(Debug, Default)]
pub struct Generated {
    pub concepts: Vec<ConceptProposal>,
    pub relations: Vec<RelationProposal>,
}

static INFRA_NAMES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(Error|Exception|Controller|Service|Repository|Repo|Module|Client|Provider|Factory|Builder|Util|Utils|Helper|Helpers|Middleware|Plugin|Adapter|Gateway|Logger|Router|Handler|Component|Hook|Store|Mock|Test|Spec)$").unwrap()
});
static DTO_NAMES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(Props|Options|Opts|Config|Settings|Params|Args|Request|Response|Dto|DTO|Input|Output|Payload|Result|State|Context|Env|Schema|Type|Types)$")
        .unwrap()
});
static VALUE_NAMES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(Money|Amount|Price|Address|Email|Phone|Period|Range|Quantity|Qty|Currency|Name|Code|Coordinates|Percentage|Rate|Duration|Date|Time|Url|Uri|Sku|Id)$",
    )
    .unwrap()
});
static LOWER_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z]+Id$").unwrap());
static ROUTE_NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(GET|POST|PUT|PATCH|DELETE|HEAD|OPTIONS|handler|default)$").unwrap());

struct Texts {
    locale: Locale,
}

impl Texts {
    fn ja(&self) -> bool {
        self.locale == Locale::Ja
    }
    fn type_reason(&self, k: &str, n: &str) -> String {
        if self.ja() {
            format!("{k} `{n}` の宣言から提案")
        } else {
            format!("Proposed from the {k} declaration `{n}`")
        }
    }
    fn entity_hint(&self) -> &'static str {
        if self.ja() {
            "識別子 (id) を持つため Entity と推定"
        } else {
            "has an identifier (id), so probably an Entity"
        }
    }
    fn vo_hint(&self) -> &'static str {
        if self.ja() {
            "すべてのプロパティが readonly、または値を表す名前のため ValueObject と推定"
        } else {
            "all properties are readonly or the name denotes a value, so probably a ValueObject"
        }
    }
    fn unknown_hint(&self) -> &'static str {
        if self.ja() {
            "Entity と ValueObject を判断する材料が不足しているため種類未定"
        } else {
            "not enough information to decide between Entity and ValueObject"
        }
    }
    fn http_handler(&self, route: &str) -> String {
        if self.ja() {
            format!("HTTP ハンドラー ({route})")
        } else {
            format!("an HTTP handler ({route})")
        }
    }
    fn event_handler(&self, topic: &str) -> String {
        if self.ja() {
            format!("イベント購読ハンドラー ({topic})")
        } else {
            format!("an event handler ({topic})")
        }
    }
    fn publisher(&self) -> &'static str {
        if self.ja() {
            "イベントを発行する関数"
        } else {
            "a function that publishes events"
        }
    }
    fn guarded(&self) -> &'static str {
        if self.ja() {
            "業務ルールの条件式を含む関数"
        } else {
            "a function containing a business-rule condition"
        }
    }
    fn exported(&self) -> &'static str {
        if self.ja() {
            "公開関数"
        } else {
            "an exported function"
        }
    }
    fn usecase_reason(&self, n: &str, why: &str) -> String {
        if self.ja() {
            format!("`{n}` は{why}のため UseCase 候補として提案")
        } else {
            format!("`{n}` is {why}, proposed as a UseCase")
        }
    }
    fn rule_name(&self, f: &str, cond: &str) -> String {
        format!("{f}: {cond}")
    }
    fn rule_def(&self, f: &str, cond: &str, ex: &str) -> String {
        if self.ja() {
            format!("`{cond}` のとき `{f}` を中断する（{ex}）")
        } else {
            format!("Rejects `{f}` when `{cond}` ({ex})")
        }
    }
    fn rule_reason(&self, method: &str) -> &'static str {
        match (self.ja(), method == "assertion") {
            (true, true) => "アサーションの条件から推定。条件の業務上の意味は確認が必要です",
            (true, false) => "`if (条件) throw` から推定。条件の業務上の意味は確認が必要です",
            (false, true) => "Inferred from an assertion. The business meaning of the condition needs review",
            (false, false) => "Inferred from `if (condition) throw`. The business meaning of the condition needs review",
        }
    }
    fn event_reason(&self, topics: &[String]) -> String {
        let t = topics.join(", ");
        if self.ja() {
            format!("トピック {t} の発行・購読から提案。トピックの一致だけでは業務上の意味やペイロード互換性は確定しません")
        } else {
            format!("Proposed from publish/subscribe of {t}. Matching topics alone does not settle business meaning or payload compatibility")
        }
    }
    fn context_reason(&self, s: &str) -> String {
        if self.ja() {
            format!("サービス「{s}」から提案した業務領域")
        } else {
            format!("Business context proposed from service \"{s}\"")
        }
    }
    fn realizes(&self) -> &'static str {
        if self.ja() {
            "宣言と候補の対応"
        } else {
            "declaration ↔ candidate"
        }
    }
    fn guards(&self) -> &'static str {
        if self.ja() {
            "条件式を含む関数への制約"
        } else {
            "condition inside the function"
        }
    }
    fn emits(&self) -> &'static str {
        if self.ja() {
            "発行処理を含む関数"
        } else {
            "function that publishes"
        }
    }
    fn handles(&self) -> &'static str {
        if self.ja() {
            "購読ハンドラー"
        } else {
            "subscription handler"
        }
    }
    fn carries(&self) -> &'static str {
        if self.ja() {
            "トピックとイベントの対応"
        } else {
            "topic ↔ event"
        }
    }
    fn acts_on(&self, t: &str) -> String {
        if self.ja() {
            format!("引数の型 `{t}`")
        } else {
            format!("parameter type `{t}`")
        }
    }
}

pub fn channel_id(bus: Option<&str>, topic: &str) -> String {
    format!("channel:{}:{topic}", bus.unwrap_or("-"))
}

pub fn http_operation_id(service_id: Option<&str>, key: &str) -> String {
    format!("http:{}:{key}", service_id.unwrap_or("-"))
}

fn sym_evidence(s: &LinkedSymbol, role: &str, method: &str) -> EvidenceDraft {
    EvidenceDraft {
        role: role.into(),
        anchor: s.id.clone(),
        repo_id: s.repo_id.clone(),
        commit: s.commit.clone(),
        path: s.path.clone(),
        start_line: s.start_line,
        end_line: s.end_line,
        symbol: Some(s.qualified_name.clone()),
        syntax_hash: None, // a symbol's body may change freely without invalidating what it realizes
        method: method.into(),
        note: None,
    }
}

pub fn endpoint_method(kind: &str) -> &'static str {
    match kind {
        "http-request" => "http-request",
        "http-serve" => "http-route",
        "event-publish" => "event-publish",
        _ => "event-subscribe",
    }
}

fn ep_evidence(e: &Endpoint, s: Option<&LinkedSymbol>, role: &str) -> Vec<EvidenceDraft> {
    e.occurrences
        .iter()
        .enumerate()
        .map(|(i, o)| EvidenceDraft {
            role: role.into(),
            anchor: format!("{}#{i}", e.id),
            repo_id: e.repo_id.clone(),
            commit: o.commit.clone(),
            path: o.path.clone(),
            start_line: o.line,
            end_line: o.end_line,
            symbol: s.map(|s| s.qualified_name.clone()),
            syntax_hash: Some(hash!(e.kind, e.key.clone().unwrap_or_default())),
            method: endpoint_method(&e.kind).into(),
            note: e.key.clone(),
        })
        .collect()
}

pub fn generate_proposals(facts: &FactSet, locale: Locale) -> Generated {
    let t = Texts { locale };
    let mut concepts: IndexMap<String, ConceptProposal> = IndexMap::new();
    let mut relations: IndexMap<String, RelationProposal> = IndexMap::new();
    let sym_by_id: HashMap<&str, &LinkedSymbol> = facts.symbols.iter().map(|s| (s.id.as_str(), s)).collect();

    let add_relation =
        |relations: &mut IndexMap<String, RelationProposal>, type_: &str, from: ProposalEnd, to: ProposalEnd, reason: &str, evidence: Vec<EvidenceDraft>| {
            let key = format!("{type_}:{}->{}", from.key(), to.key());
            if let Some(existing) = relations.get_mut(&key) {
                for ev in evidence {
                    if !existing.evidence.iter().any(|x| x.anchor == ev.anchor && x.role == ev.role) {
                        existing.evidence.push(ev);
                    }
                }
                return;
            }
            relations.insert(
                key.clone(),
                RelationProposal {
                    key: key.clone(),
                    kind: "relation".into(),
                    type_: type_.into(),
                    from,
                    to,
                    reason: reason.into(),
                    input_hash: hash!(key),
                    evidence,
                },
            );
        };

    let context_key_of = |service_id: Option<&String>| service_id.map(|sid| format!("context:{sid}"));

    // ── Contexts (one per service) ──
    for svc in facts.services.iter() {
        let key = format!("context:{}", svc.id);
        concepts.insert(
            key.clone(),
            ConceptProposal {
                key,
                kind: "concept".into(),
                concept_kind: "Context".into(),
                name: svc.name.clone(),
                definition: String::new(),
                aliases: vec![],
                reason: t.context_reason(&svc.name),
                score: 0.3,
                context_key: None,
                family: None,
                input_hash: hash!("context", svc.name),
                evidence: vec![],
            },
        );
    }

    // ── Entity / ValueObject candidates from type declarations ──
    for s in facts.symbols.iter() {
        if !matches!(s.kind.as_str(), "class" | "interface" | "type" | "enum") {
            continue;
        }
        if !s.exported || INFRA_NAMES.is_match(&s.name) {
            continue;
        }
        if s.kind != "enum" && s.kind != "class" && !s.members.as_ref().map(|m| !m.is_empty()).unwrap_or(false) {
            continue;
        }
        let members: &[String] = s.members.as_deref().unwrap_or(&[]);
        let lower_name_id = format!("{}id", s.name.to_lowercase());
        let has_id = members.iter().any(|m| m == "id" || m == "uuid" || (LOWER_ID.is_match(m) && m.to_lowercase() == lower_name_id));
        let all_readonly = !members.is_empty() && s.readonly_members == members.len() as i64;
        let (mut kind, mut hint) = ("Unclassified", t.unknown_hint());
        if has_id {
            (kind, hint) = ("Entity", t.entity_hint());
        } else if s.kind == "enum" || all_readonly || VALUE_NAMES.is_match(&s.name) {
            (kind, hint) = ("ValueObject", t.vo_hint());
        }
        let key = format!("type:{}", s.id);
        let mut evidence = vec![sym_evidence(s, "declaration", "ast")];
        if let (Some(_), Some((a, b))) = (&s.doc, s.doc_lines) {
            evidence.push(EvidenceDraft { start_line: a, end_line: b, ..sym_evidence(s, "jsdoc", "jsdoc") });
        }
        let reason = format!("{}。{hint}", t.type_reason(&s.kind, &s.name)).replacen('。', if locale == Locale::Ja { "。" } else { ". " }, 1);
        concepts.insert(
            key.clone(),
            ConceptProposal {
                key: key.clone(),
                kind: "concept".into(),
                concept_kind: kind.into(),
                name: s.name.clone(),
                definition: s.doc.clone().unwrap_or_default(),
                aliases: vec![s.name.clone()],
                reason,
                score: if DTO_NAMES.is_match(&s.name) {
                    0.15
                } else if kind == "Unclassified" {
                    0.45
                } else {
                    0.6
                },
                context_key: context_key_of(s.service_id.as_ref()),
                family: None,
                input_hash: hash!(s.name, kind),
                evidence,
            },
        );
        add_relation(
            &mut relations,
            "realizes",
            ProposalEnd::node(&s.id, "Symbol"),
            ProposalEnd::proposal(&key),
            t.realizes(),
            vec![sym_evidence(s, "declaration", "ast")],
        );
    }

    // ── UseCase candidates ──
    let guarded_symbols: HashSet<&str> = facts.guards.iter().map(|g| g.symbol_id.as_str()).collect();
    let usecase_key = |s: &LinkedSymbol| format!("usecase:{}", s.id);
    let mut endpoints_by_symbol: HashMap<&str, Vec<&Endpoint>> = HashMap::new();
    for e in facts.endpoints.iter() {
        endpoints_by_symbol.entry(e.symbol_id.as_str()).or_default().push(e);
    }
    for s in facts.symbols.iter() {
        if matches!(s.kind.as_str(), "module" | "class" | "interface" | "type" | "enum") {
            continue;
        }
        let eps: Vec<&Endpoint> = endpoints_by_symbol.get(s.id.as_str()).cloned().unwrap_or_default();
        let serve = eps.iter().find(|e| e.kind == "http-serve").copied();
        let sub = eps.iter().find(|e| e.kind == "event-subscribe").copied();
        let (why, score): (String, f64) = if let Some(serve) = serve {
            (t.http_handler(serve.key.as_deref().unwrap_or("?")), 0.9)
        } else if let Some(sub) = sub {
            (t.event_handler(sub.topic.as_deref().unwrap_or("?")), 0.85)
        } else if s.roles.iter().any(|r| r == "publisher") {
            (t.publisher().into(), 0.6)
        } else if guarded_symbols.contains(s.id.as_str()) {
            (t.guarded().into(), 0.55)
        } else if s.roles.iter().any(|r| r == "exported-function") && s.kind == "function" {
            (t.exported().into(), 0.3)
        } else {
            continue;
        };
        let key = usecase_key(s);
        let mut evidence = vec![sym_evidence(s, "declaration", "ast")];
        if let (Some(_), Some((a, b))) = (&s.doc, s.doc_lines) {
            evidence.push(EvidenceDraft { start_line: a, end_line: b, ..sym_evidence(s, "jsdoc", "jsdoc") });
        }
        for e in eps.iter().filter(|e| e.kind == "http-serve" || e.kind == "event-subscribe") {
            evidence.extend(ep_evidence(e, Some(s), "entrypoint"));
        }
        let route_name = serve.and_then(|sv| sv.key.clone()).filter(|_| s.kind == "handler" || ROUTE_NAME.is_match(&s.name));
        let sub_name = if route_name.is_none() && s.kind == "handler" { sub.and_then(|x| x.topic.clone()).map(|tp| format!("on {tp}")) } else { None };
        concepts.insert(
            key.clone(),
            ConceptProposal {
                key: key.clone(),
                kind: "concept".into(),
                concept_kind: "UseCase".into(),
                name: route_name.or(sub_name).unwrap_or_else(|| s.name.clone()),
                definition: s.doc.clone().unwrap_or_default(),
                aliases: if s.kind == "handler" { vec![] } else { vec![s.name.clone()] },
                reason: t.usecase_reason(&s.qualified_name, &why),
                score,
                context_key: context_key_of(s.service_id.as_ref()),
                family: None,
                input_hash: hash!(s.qualified_name, "UseCase"),
                evidence,
            },
        );
        add_relation(
            &mut relations,
            "realizes",
            ProposalEnd::node(&s.id, "Symbol"),
            ProposalEnd::proposal(&key),
            t.realizes(),
            vec![sym_evidence(s, "declaration", "ast")],
        );
    }

    // ── actsOn: UseCase → Entity/ValueObject via parameter types ──
    let mut type_by_repo_name: HashMap<String, Vec<&LinkedSymbol>> = HashMap::new();
    for s in facts.symbols.iter() {
        if !concepts.contains_key(&format!("type:{}", s.id)) {
            continue;
        }
        type_by_repo_name.entry(format!("{}:{}", s.repo_id, s.name)).or_default().push(s);
    }
    for s in facts.symbols.iter() {
        if !concepts.contains_key(&usecase_key(s)) {
            continue;
        }
        for tn in s.param_types.iter() {
            let options = type_by_repo_name.get(&format!("{}:{tn}", s.repo_id)).cloned().unwrap_or_default();
            let same_file: Vec<&&LinkedSymbol> = options.iter().filter(|o| o.path == s.path).collect();
            let target = if same_file.len() == 1 {
                Some(*same_file[0])
            } else if options.len() == 1 {
                Some(options[0])
            } else {
                None
            };
            let Some(target) = target else { continue };
            add_relation(
                &mut relations,
                "actsOn",
                ProposalEnd::proposal(&usecase_key(s)),
                ProposalEnd::proposal(&format!("type:{}", target.id)),
                &t.acts_on(tn),
                vec![sym_evidence(s, "parameter", "ast")],
            );
        }
    }

    // ── BusinessRule candidates from guard clauses ──
    for g in facts.guards.iter() {
        let f = sym_by_id.get(g.symbol_id.as_str()).copied();
        let fn_name = f.map(|f| f.qualified_name.clone()).unwrap_or_else(|| g.symbol.clone());
        let key = format!("rule:{}", g.id);
        let ex = if !g.throws.is_empty() { g.throws.clone() } else { g.message.clone().filter(|m| !m.is_empty()).unwrap_or_else(|| "throw".into()) };
        let evidence = EvidenceDraft {
            role: "condition".into(),
            anchor: g.symbol_id.clone(),
            repo_id: g.repo_id.clone(),
            commit: g.commit.clone(),
            path: g.path.clone(),
            start_line: g.start_line,
            end_line: g.end_line,
            symbol: Some(fn_name.clone()),
            syntax_hash: Some(g.syntax_hash.clone()),
            method: g.method.clone(),
            note: Some(g.reject_when.clone()),
        };
        let ctx = sym_by_id.get(g.symbol_id.as_str()).and_then(|s| s.service_id.as_ref()).map(|sid| format!("context:{sid}"));
        concepts.insert(
            key.clone(),
            ConceptProposal {
                key: key.clone(),
                kind: "concept".into(),
                concept_kind: "BusinessRule".into(),
                name: t.rule_name(f.map(|f| f.name.as_str()).unwrap_or(&fn_name), &g.reject_when),
                definition: t.rule_def(&fn_name, &g.reject_when, &ex),
                aliases: vec![],
                reason: t.rule_reason(&g.method).into(),
                score: 0.8,
                context_key: ctx,
                family: Some(format!("rule-family:{}", g.symbol_id)),
                input_hash: g.syntax_hash.clone(),
                evidence: vec![evidence.clone()],
            },
        );
        if let Some(f) = f {
            if concepts.contains_key(&usecase_key(f)) {
                add_relation(&mut relations, "guards", ProposalEnd::proposal(&key), ProposalEnd::proposal(&usecase_key(f)), t.guards(), vec![evidence]);
            }
        }
    }

    // ── DomainEvent candidates: one per (bus, topic family) ──
    let mut families: IndexMap<String, Vec<&Endpoint>> = IndexMap::new();
    for e in facts.endpoints.iter().filter(|e| (e.kind == "event-publish" || e.kind == "event-subscribe") && e.topic.is_some() && e.key.is_some()) {
        let fam = format!("{}:{}", e.bus.as_deref().unwrap_or("-"), topic_family(e.topic.as_deref().unwrap()));
        families.entry(fam).or_default().push(e);
    }
    let mut fams: Vec<(String, Vec<&Endpoint>)> = families.into_iter().collect();
    fams.sort_by(|a, b| js_cmp(&a.0, &b.0));
    for (fam, eps) in fams {
        let key = format!("event:{fam}");
        let mut topics: Vec<String> = Vec::new();
        for e in eps.iter() {
            let tp = e.topic.clone().unwrap();
            if !topics.contains(&tp) {
                topics.push(tp);
            }
        }
        topics.sort_by(|a, b| js_cmp(a, b));
        let ctx = eps.iter().find(|e| e.kind == "event-publish").copied().unwrap_or(eps[0]);
        let evidence: Vec<EvidenceDraft> = eps
            .iter()
            .flat_map(|e| ep_evidence(e, sym_by_id.get(e.symbol_id.as_str()).copied(), if e.kind == "event-publish" { "publish" } else { "subscribe" }))
            .collect();
        concepts.insert(
            key.clone(),
            ConceptProposal {
                key: key.clone(),
                kind: "concept".into(),
                concept_kind: "DomainEvent".into(),
                name: topic_family(&topics[0]),
                definition: String::new(),
                aliases: topics.clone(),
                reason: t.event_reason(&topics),
                score: 0.75,
                context_key: ctx.service_id.as_ref().map(|s| format!("context:{s}")),
                family: None,
                input_hash: hash!(fam),
                evidence,
            },
        );
        for e in eps.iter() {
            let ch = channel_id(e.bus.as_deref(), e.topic.as_deref().unwrap());
            let sym = sym_by_id.get(e.symbol_id.as_str()).copied();
            add_relation(
                &mut relations,
                "carries",
                ProposalEnd::node(&ch, "EventChannel"),
                ProposalEnd::proposal(&key),
                t.carries(),
                ep_evidence(e, sym, "topic"),
            );
            if let Some(sym) = sym {
                if concepts.contains_key(&usecase_key(sym)) {
                    let publish = e.kind == "event-publish";
                    add_relation(
                        &mut relations,
                        if publish { "emits" } else { "handles" },
                        ProposalEnd::proposal(&usecase_key(sym)),
                        ProposalEnd::proposal(&key),
                        if publish { t.emits() } else { t.handles() },
                        ep_evidence(e, Some(sym), if publish { "publish" } else { "subscribe" }),
                    );
                }
            }
        }
    }

    // Drop contexts for services with nothing proposed in them.
    let used: HashSet<String> = concepts.values().filter_map(|c| c.context_key.clone()).collect();
    for svc in facts.services.iter() {
        let k = format!("context:{}", svc.id);
        if !used.contains(&k) {
            concepts.shift_remove(&k);
        }
    }

    let mut concepts: Vec<ConceptProposal> = concepts.into_values().collect();
    concepts.sort_by(|a, b| js_cmp(&a.key, &b.key));
    let mut relations: Vec<RelationProposal> = relations.into_values().collect();
    relations.sort_by(|a, b| js_cmp(&a.key, &b.key));
    Generated { concepts, relations }
}
