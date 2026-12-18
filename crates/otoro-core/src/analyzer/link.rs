//! Repository-level linking: turns per-file facts into symbols with stable IDs, a static
//! call graph, contract endpoints (HTTP / events) and guard clauses. Identity never uses
//! line numbers, so moving code keeps every ID.

use super::extract::{ExtractedSymbol, FileFacts, HandlerRef, ValueRef};
use crate::hash;
use crate::model::{Endpoint, Occurrence, Service};
use crate::util::{js_cmp, trim_dir};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::LazyLock;

pub const LINKER_VERSION: &str = "link/3";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LinkedSymbol {
    pub id: String,
    pub repo_id: String,
    pub service_id: Option<String>,
    pub path: String,
    pub kind: String,
    pub name: String,
    pub qualified_name: String,
    pub signature: Option<String>,
    pub start_line: i64,
    pub end_line: i64,
    pub exported: bool,
    pub doc: Option<String>,
    pub commit: String,
    pub syntax_hash: String,
    pub doc_lines: Option<(i64, i64)>,
    pub members: Option<Vec<String>>,
    pub readonly_members: i64,
    pub param_types: Vec<String>,
    /// Role hints used when proposing concepts.
    pub roles: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CallEdge {
    pub from_symbol_id: String,
    pub to_symbol_id: String,
    pub path: String,
    pub line: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct GuardFact {
    pub id: String,
    pub repo_id: String,
    pub symbol_id: String,
    pub symbol: String,
    pub path: String,
    pub start_line: i64,
    pub end_line: i64,
    pub reject_when: String,
    pub throws: String,
    pub message: Option<String>,
    pub method: String,
    pub syntax_hash: String,
    pub commit: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UnresolvedRef {
    pub repo_id: String,
    pub path: String,
    pub line: i64,
    pub kind: String,
    pub detail: String,
    pub reason: String,
}

#[derive(Debug, Default)]
pub struct LinkedRepo {
    pub symbols: Vec<LinkedSymbol>,
    pub calls: Vec<CallEdge>,
    pub endpoints: Vec<Endpoint>,
    pub guards: Vec<GuardFact>,
    pub unresolved: Vec<UnresolvedRef>,
}

pub struct LinkInput<'a> {
    pub repo_id: &'a str,
    pub commit: &'a str,
    pub services: &'a [Service],
    pub files: Vec<(String, &'a FileFacts)>,
}

pub fn symbol_id(repo_id: &str, path: &str, kind: &str, qualified_name: &str) -> String {
    format!("sym_{}", hash!(repo_id, path, kind, qualified_name))
}

pub fn service_for<'a>(services: &'a [Service], path: &str) -> Option<&'a Service> {
    let mut best: Option<&Service> = None;
    for s in services {
        let root = trim_dir(&s.root_dir);
        if (root.is_empty() || path == root || path.starts_with(&format!("{root}/"))) && best.map(|b| root.len() > trim_dir(&b.root_dir).len()).unwrap_or(true)
        {
            best = Some(s);
        }
    }
    best
}

static PARAM_SEG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^:[A-Za-z0-9_$]+\??$").unwrap());
static BRACE_SEG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\{[^}]*\}$").unwrap());
static BRACKET_SEG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\[[^\].]+\]$").unwrap());

/// Normalize an HTTP path for matching: drop query/fragment, path params become "{}".
pub fn normalize_http_path(path: &str) -> String {
    let p = path.split('#').next().unwrap_or("").split('?').next().unwrap_or("");
    let p = if p.starts_with('/') { p.to_string() } else { format!("/{p}") };
    p.split('/')
        .map(|seg| if PARAM_SEG.is_match(seg) || BRACE_SEG.is_match(seg) || BRACKET_SEG.is_match(seg) { "{}" } else { seg })
        .collect::<Vec<_>>()
        .join("/")
}

static URL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(https?://[^/?#]+)(.*)$").unwrap());

pub struct ParsedUrl {
    pub origin: Option<String>,
    pub path: String,
}

pub fn parse_url(value: &str) -> Option<ParsedUrl> {
    if let Some(m) = URL_RE.captures(value) {
        let host = &m[1];
        if host.contains("{}") {
            return None; // dynamic host
        }
        let rest = &m[2];
        return Some(ParsedUrl { origin: Some(host.to_lowercase()), path: if rest.is_empty() { "/".into() } else { rest.to_string() } });
    }
    if value.starts_with('/') {
        return Some(ParsedUrl { origin: None, path: value.to_string() });
    }
    None
}

static NEXT_APP_ROUTE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(^|/)app/(.*?)/?route\.(ts|tsx|mts)$").unwrap());
static NEXT_PAGES_API: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(^|/)pages/(api/.*?)(/index)?\.(ts|tsx)$").unwrap());
static GROUP_SEG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\(.*\)$").unwrap());
static DYN_SEG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\[.+\]$").unwrap());
static VERB: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(GET|POST|PUT|PATCH|DELETE|HEAD|OPTIONS)$").unwrap());
static WILDCARD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[*#>]").unwrap());
static JS_EXT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\.(m?js|cjs)$").unwrap());

fn next_route_path(segments: &str) -> Option<String> {
    let parts: Vec<&str> = segments.split('/').filter(|s| !s.is_empty() && !GROUP_SEG.is_match(s) && !s.starts_with('@')).collect();
    if parts.iter().any(|s| s.starts_with("[...")) {
        return None;
    }
    Some(format!("/{}", parts.iter().map(|s| if DYN_SEG.is_match(s) { "{}" } else { s }).collect::<Vec<_>>().join("/")))
}

fn normalize_join(dir: &str, spec: &str) -> String {
    let mut parts: Vec<&str> = if dir.is_empty() { vec![] } else { dir.split('/').collect() };
    for seg in spec.split('/') {
        if seg == "." || seg.is_empty() {
            continue;
        }
        if seg == ".." {
            parts.pop();
        } else {
            parts.push(seg);
        }
    }
    parts.join("/")
}

fn to_symbol(repo_id: &str, commit: &str, path: &str, service_id: Option<String>, s: &ExtractedSymbol) -> LinkedSymbol {
    LinkedSymbol {
        id: symbol_id(repo_id, path, &s.kind, &s.qualified_name),
        repo_id: repo_id.into(),
        service_id,
        path: path.into(),
        kind: s.kind.clone(),
        name: s.name.clone(),
        qualified_name: s.qualified_name.clone(),
        signature: s.signature.clone(),
        start_line: s.start_line,
        end_line: s.end_line,
        exported: s.exported,
        doc: s.doc.clone(),
        commit: commit.into(),
        syntax_hash: s.syntax_hash.clone(),
        doc_lines: s.doc_lines,
        members: s.members.clone(),
        readonly_members: s.readonly_members.unwrap_or(0),
        param_types: s.param_types.clone().unwrap_or_default(),
        roles: vec![],
    }
}

/// Symbols are stored once in `symbols`; per-file tables hold indices into it.
struct Linker<'a> {
    files_by_path: HashMap<&'a str, &'a FileFacts>,
    sym_by_file: HashMap<String, HashMap<String, usize>>,
    symbols: Vec<LinkedSymbol>,
}

struct Resolved {
    symbol: Option<usize>,
    missing: Option<String>,
}

impl<'a> Linker<'a> {
    fn table(&self, path: &str) -> Option<&HashMap<String, usize>> {
        self.sym_by_file.get(path)
    }

    fn lookup(&self, path: &str, name: &str) -> Option<usize> {
        self.table(path).and_then(|t| t.get(name)).copied()
    }

    fn resolve_module(&self, from_path: &str, spec: &str) -> Option<String> {
        if !spec.starts_with('.') {
            return None;
        }
        let dir = match from_path.rfind('/') {
            Some(i) => &from_path[..i],
            None => "",
        };
        let joined = normalize_join(dir, spec);
        let base = JS_EXT.replace(&joined, "").into_owned();
        let candidates =
            [joined.clone(), format!("{base}.ts"), format!("{base}.tsx"), format!("{base}.mts"), format!("{base}/index.ts"), format!("{base}/index.tsx")];
        candidates.into_iter().find(|c| self.files_by_path.contains_key(c.as_str()))
    }

    fn resolve_export(&self, path: &str, name: &str, depth: usize) -> Option<usize> {
        if depth > 5 {
            return None;
        }
        let direct = self.lookup(path, name);
        if let Some(d) = direct {
            if self.symbols[d].exported {
                return Some(d);
            }
        }
        let facts = self.files_by_path.get(path)?;
        for ex in facts.exports_from.iter() {
            if ex.name == name || ex.name == "*" {
                if let Some(target) = self.resolve_module(path, &ex.from) {
                    let n = if ex.name == "*" { name } else { ex.imported.as_str() };
                    if let Some(r) = self.resolve_export(&target, n, depth + 1) {
                        return Some(r);
                    }
                }
            }
        }
        // `export { x }` / `export default x` of a local declaration
        direct
    }

    fn resolve_name(&self, path: &str, name: &str) -> Resolved {
        if let Some(local) = self.lookup(path, name) {
            if self.symbols[local].kind != "module" {
                return Resolved { symbol: Some(local), missing: None };
            }
        }
        let facts = self.files_by_path[path];
        let Some(imp) = facts.imports.iter().find(|i| i.local == name) else {
            return Resolved { symbol: None, missing: None };
        };
        let Some(target) = self.resolve_module(path, &imp.from) else {
            return Resolved { symbol: None, missing: if imp.from.starts_with('.') { Some(imp.from.clone()) } else { None } };
        };
        let sym = if imp.imported == "*" { None } else { self.resolve_export(&target, if imp.imported == "default" { name } else { &imp.imported }, 0) };
        Resolved { symbol: sym, missing: if sym.is_some() { None } else { Some(format!("{}#{}", imp.from, imp.imported)) } }
    }

    /// Fold `${BASE}/path` when BASE is an exported string constant of another file.
    fn resolve_value(&self, path: &str, v: &ValueRef) -> ValueRef {
        let ValueRef::Template { value: tv, holes: th, .. } = v else { return v.clone() };
        let facts = self.files_by_path[path];
        let parts: Vec<&str> = tv.split("{}").collect();
        if parts.len() - 1 != th.len() {
            return v.clone();
        }
        let mut value = parts[0].to_string();
        let mut holes: Vec<Option<String>> = Vec::new();
        for (i, name) in th.iter().enumerate() {
            let mut folded: Option<String> = None;
            if let Some(n) = name {
                if let Some(imp) = facts.imports.iter().find(|x| &x.local == n && x.imported != "*") {
                    let target = self.resolve_module(path, &imp.from);
                    let tf = target.as_deref().and_then(|t| self.files_by_path.get(t));
                    let key = if imp.imported == "default" { n.as_str() } else { imp.imported.as_str() };
                    if let Some(c) = tf.and_then(|f| f.constants.get(key)) {
                        folded = Some(c.clone());
                    }
                }
            }
            match folded {
                Some(f) => value += &f,
                None => {
                    value += "{}";
                    holes.push(name.clone());
                }
            }
            value += parts[i + 1];
        }
        if holes.is_empty() {
            ValueRef::Literal { value, folded: true }
        } else {
            ValueRef::Template { value, folded: true, holes }
        }
    }

    fn scope_symbol(&self, path: &str, qn: &str) -> usize {
        let t = &self.sym_by_file[path];
        t.get(qn).or_else(|| t.get("<module>")).copied().expect("module symbol")
    }

    fn resolve_handler(&self, path: &str, h: &HandlerRef, scope: &str) -> (usize, bool) {
        match h {
            HandlerRef::Inline { qualified_name } => (self.scope_symbol(path, qualified_name), true),
            HandlerRef::Ref { name } => {
                if let Some(local) = self.lookup(path, name) {
                    return (local, true);
                }
                if let Some(s) = self.resolve_name(path, name).symbol {
                    return (s, true);
                }
                (self.scope_symbol(path, scope), false)
            }
            HandlerRef::None => (self.scope_symbol(path, scope), false),
        }
    }

    fn add_role(&mut self, i: usize, role: &str) {
        let roles = &mut self.symbols[i].roles;
        if !roles.iter().any(|r| r == role) {
            roles.push(role.to_string());
        }
    }
}

struct EndpointDraft {
    kind: &'static str,
    symbol_id: String,
    method: Option<String>,
    url: Option<String>,
    origin: Option<String>,
    http_path: Option<String>,
    bus: Option<String>,
    topic: Option<String>,
    key: Option<String>,
    status: &'static str,
    reason: Option<String>,
    adapter: String,
    occurrence: Occurrence,
    id_salt: String,
}

fn add_endpoint(out: &mut Vec<Endpoint>, repo_id: &str, service_id: Option<&String>, e: EndpointDraft) {
    let id = format!("ep_{}", hash!(repo_id, e.kind, e.symbol_id, e.id_salt));
    if let Some(existing) = out.iter_mut().find(|x| x.id == id) {
        existing.occurrences.push(e.occurrence);
        return;
    }
    out.push(Endpoint {
        id,
        repo_id: repo_id.into(),
        service_id: service_id.cloned(),
        symbol_id: e.symbol_id,
        kind: e.kind.into(),
        method: e.method,
        url: e.url,
        origin: e.origin,
        http_path: e.http_path,
        bus: e.bus,
        topic: e.topic,
        key: e.key,
        status: e.status.into(),
        reason: e.reason,
        occurrences: vec![e.occurrence],
        adapter: e.adapter,
    });
}

pub fn link(input: LinkInput) -> LinkedRepo {
    let repo_id = input.repo_id;
    let commit = input.commit;
    let services = input.services;
    let mut out = LinkedRepo::default();
    let mut lk = Linker { files_by_path: HashMap::new(), sym_by_file: HashMap::new(), symbols: Vec::new() };
    for (path, facts) in input.files.iter() {
        lk.files_by_path.insert(path.as_str(), *facts);
    }

    // ── Symbols ──
    for (path, facts) in input.files.iter() {
        let svc = service_for(services, path);
        let mut table: HashMap<String, usize> = HashMap::new();
        for s in facts.symbols.iter() {
            if let Some(&existing) = table.get(&s.qualified_name) {
                if lk.symbols[existing].kind != "module" {
                    continue;
                }
            }
            let ls = to_symbol(repo_id, commit, path, svc.map(|s| s.id.clone()), s);
            lk.symbols.push(ls);
            table.insert(s.qualified_name.clone(), lk.symbols.len() - 1);
        }
        lk.sym_by_file.insert(path.clone(), table);
    }

    for (path, facts) in input.files.iter() {
        let path = path.as_str();
        let svc = service_for(services, path);
        let svc_id = svc.map(|s| &s.id);
        let svc_bus = svc.and_then(|s| s.bus.clone());

        // ── Calls ──
        for c in facts.calls.iter() {
            let from = lk.scope_symbol(path, &c.from);
            let mut target: Option<usize> = None;
            match &c.callee {
                super::extract::CalleeRef::Id { name } => {
                    let r = lk.resolve_name(path, name);
                    target = r.symbol;
                    if let Some(missing) = r.missing {
                        out.unresolved.push(UnresolvedRef {
                            repo_id: repo_id.into(),
                            path: path.into(),
                            line: c.line,
                            kind: "call".into(),
                            detail: name.clone(),
                            reason: format!("import not found: {missing}"),
                        });
                    }
                }
                super::extract::CalleeRef::This { name } => {
                    if let Some(dot) = c.from.find('.') {
                        let cls = &c.from[..dot];
                        target = lk.lookup(path, &format!("{cls}.{name}"));
                    }
                }
                super::extract::CalleeRef::Member { object, name } => {
                    let imp = facts.imports.iter().find(|i| &i.local == object);
                    if imp.map(|i| i.imported == "*").unwrap_or(false) {
                        if let Some(m) = lk.resolve_module(path, &imp.unwrap().from) {
                            target = lk.resolve_export(&m, name, 0);
                        }
                    } else {
                        let r = lk.resolve_name(path, object);
                        if let Some(s) = r.symbol {
                            if lk.symbols[s].kind == "class" {
                                let sym = &lk.symbols[s];
                                target = lk.lookup(&sym.path.clone(), &format!("{}.{}", sym.name, name));
                            }
                        }
                    }
                }
            }
            if let Some(t) = target {
                if lk.symbols[t].id != lk.symbols[from].id {
                    out.calls.push(CallEdge {
                        from_symbol_id: lk.symbols[from].id.clone(),
                        to_symbol_id: lk.symbols[t].id.clone(),
                        path: path.into(),
                        line: c.line,
                    });
                }
            }
        }

        // ── HTTP requests ──
        for raw in facts.http_requests.iter() {
            let mut url = lk.resolve_value(path, &raw.url);
            if let ValueRef::Template { value, .. } = &url {
                if value.starts_with("{}") {
                    url = ValueRef::Dynamic { text: value.clone() };
                }
            }
            let from = lk.scope_symbol(path, &raw.from);
            let occ = Occurrence { path: path.into(), line: raw.line, end_line: raw.end_line, commit: commit.into() };
            let parsed = if url.is_dynamic() { None } else { parse_url(url.text()) };
            let (mut status, mut reason) = ("no-match", None::<String>);
            if url.is_dynamic() {
                (status, reason) = ("unresolved", Some(format!("動的な宛先 / dynamic URL: {}", url.text())));
            } else if parsed.is_none() {
                (status, reason) = ("unresolved", Some(format!("URL を解釈できません / unparseable URL: {}", url.text())));
            } else if raw.method.is_none() {
                (status, reason) = ("unresolved", Some("動的な HTTP メソッド / dynamic HTTP method".into()));
            } else if parsed.as_ref().unwrap().origin.is_none() {
                (status, reason) = ("config-missing", Some("相対 URL のため宛先サービスを特定できません / relative URL: destination host unknown".into()));
            }
            let http_path = parsed.as_ref().map(|p| normalize_http_path(&p.path));
            let key = match (&parsed, &raw.method) {
                (Some(_), Some(m)) => Some(format!("{m} {}", http_path.as_deref().unwrap_or(""))),
                _ => None,
            };
            let origin = parsed.as_ref().and_then(|p| p.origin.clone());
            let url_text = url.text().to_string();
            let id_salt = format!("{}|{}", origin.as_deref().unwrap_or(""), key.clone().unwrap_or_else(|| url_text.clone()));
            add_endpoint(
                &mut out.endpoints,
                repo_id,
                svc_id,
                EndpointDraft {
                    kind: "http-request",
                    symbol_id: lk.symbols[from].id.clone(),
                    method: raw.method.clone(),
                    url: Some(url_text.clone()),
                    origin,
                    http_path,
                    bus: None,
                    topic: None,
                    key,
                    status,
                    reason: reason.clone(),
                    adapter: raw.client.clone(),
                    occurrence: occ,
                    id_salt,
                },
            );
            if status == "unresolved" {
                out.unresolved.push(UnresolvedRef {
                    repo_id: repo_id.into(),
                    path: path.into(),
                    line: raw.line,
                    kind: "http-request".into(),
                    detail: url_text,
                    reason: reason.unwrap_or_default(),
                });
            }
        }

        // ── HTTP routes (router / NestJS) ──
        for raw in facts.routes.iter() {
            let rpath = lk.resolve_value(path, &raw.path);
            let (h, resolved) = lk.resolve_handler(path, &raw.handler, &raw.from);
            let occ = Occurrence { path: path.into(), line: raw.line, end_line: raw.end_line, commit: commit.into() };
            let literal = rpath.is_literal();
            let http_path = if literal { Some(normalize_http_path(rpath.text())) } else { None };
            let key = http_path.as_ref().map(|p| format!("{} {p}", raw.method));
            let (mut status, mut reason) = ("no-match", None::<String>);
            if !literal {
                (status, reason) = ("unresolved", Some("動的なルート / dynamic route path".into()));
            } else if !resolved {
                (status, reason) = ("unresolved", Some("ハンドラーを解決できません / handler could not be resolved".into()));
            }
            lk.add_role(h, "http-handler");
            add_endpoint(
                &mut out.endpoints,
                repo_id,
                svc_id,
                EndpointDraft {
                    kind: "http-serve",
                    symbol_id: lk.symbols[h].id.clone(),
                    method: Some(raw.method.clone()),
                    url: None,
                    origin: None,
                    http_path,
                    bus: None,
                    topic: None,
                    key: key.clone(),
                    status,
                    reason: reason.clone(),
                    adapter: raw.adapter.clone(),
                    occurrence: occ,
                    id_salt: key.clone().unwrap_or_else(|| format!("dyn:{}", raw.line)),
                },
            );
            if status == "unresolved" {
                out.unresolved.push(UnresolvedRef {
                    repo_id: repo_id.into(),
                    path: path.into(),
                    line: raw.line,
                    kind: "http-route".into(),
                    detail: key.unwrap_or_else(|| "?".into()),
                    reason: reason.unwrap_or_default(),
                });
            }
        }

        // ── Next.js route handlers (file-based routing) ──
        let app_match = NEXT_APP_ROUTE.captures(path);
        let pages_match = NEXT_PAGES_API.captures(path);
        if app_match.is_some() || pages_match.is_some() {
            let route_path = match &app_match {
                Some(m) => next_route_path(&m[2]),
                None => next_route_path(&pages_match.as_ref().unwrap()[2]),
            };
            // Iterate in the file table's insertion order (the extractor's symbol order).
            let file_syms: Vec<usize> = facts.symbols.iter().filter_map(|s| lk.lookup(path, &s.qualified_name)).fold(Vec::new(), |mut v, i| {
                if !v.contains(&i) {
                    v.push(i);
                }
                v
            });
            for si in file_syms {
                let s = &lk.symbols[si];
                let is_app_verb = app_match.is_some() && s.exported && VERB.is_match(&s.name);
                let is_pages_handler = pages_match.is_some() && s.exported && s.kind == "function" && s.qualified_name == s.name;
                if !is_app_verb && !is_pages_handler {
                    continue;
                }
                if pages_match.is_some()
                    && out.endpoints.iter().any(|e| e.kind == "http-serve" && e.occurrences.first().map(|o| o.path == path).unwrap_or(false))
                {
                    continue;
                }
                let method = if is_app_verb { s.name.clone() } else { "ALL".into() };
                let key = route_path.as_ref().map(|r| format!("{method} {r}"));
                let start_line = s.start_line;
                let sid = s.id.clone();
                lk.add_role(si, "http-handler");
                add_endpoint(
                    &mut out.endpoints,
                    repo_id,
                    svc_id,
                    EndpointDraft {
                        kind: "http-serve",
                        symbol_id: sid,
                        method: Some(method),
                        url: None,
                        origin: None,
                        http_path: route_path.clone(),
                        bus: None,
                        topic: None,
                        key: key.clone(),
                        status: if key.is_some() { "no-match" } else { "unresolved" },
                        reason: if key.is_some() { None } else { Some("catch-all ルート / catch-all route".into()) },
                        adapter: "nextjs".into(),
                        occurrence: Occurrence { path: path.into(), line: start_line, end_line: start_line, commit: commit.into() },
                        id_salt: key.unwrap_or_else(|| format!("next:{path}")),
                    },
                );
            }
        }

        // ── Events ──
        for raw in facts.publishes.iter() {
            let topic = lk.resolve_value(path, &raw.topic);
            let from = lk.scope_symbol(path, &raw.from);
            let occ = Occurrence { path: path.into(), line: raw.line, end_line: raw.end_line, commit: commit.into() };
            let literal = topic.is_literal();
            lk.add_role(from, "publisher");
            let t = topic.text().to_string();
            add_endpoint(
                &mut out.endpoints,
                repo_id,
                svc_id,
                EndpointDraft {
                    kind: "event-publish",
                    symbol_id: lk.symbols[from].id.clone(),
                    method: None,
                    url: None,
                    origin: None,
                    http_path: None,
                    bus: svc_bus.clone(),
                    topic: if literal { Some(t.clone()) } else { None },
                    key: if literal { Some(t.clone()) } else { None },
                    status: if literal { "no-match" } else { "unresolved" },
                    reason: if literal { None } else { Some(format!("動的なトピック / dynamic topic: {t}")) },
                    adapter: raw.receiver.clone(),
                    occurrence: occ,
                    id_salt: if literal { format!("topic:{t}") } else { format!("dyn:{t}") },
                },
            );
            if !literal {
                out.unresolved.push(UnresolvedRef {
                    repo_id: repo_id.into(),
                    path: path.into(),
                    line: raw.line,
                    kind: "event-publish".into(),
                    detail: t,
                    reason: "dynamic topic".into(),
                });
            }
        }
        for raw in facts.subscribes.iter() {
            let topic = lk.resolve_value(path, &raw.topic);
            let (h, resolved) = lk.resolve_handler(path, &raw.handler, &raw.from);
            let occ = Occurrence { path: path.into(), line: raw.line, end_line: raw.end_line, commit: commit.into() };
            let literal = topic.is_literal();
            let t = topic.text().to_string();
            let wildcard = literal && WILDCARD.is_match(&t);
            let (mut status, mut reason) = ("no-match", None::<String>);
            if !literal {
                (status, reason) = ("unresolved", Some(format!("動的なトピック / dynamic topic: {t}")));
            } else if wildcard {
                (status, reason) = ("unresolved", Some("ワイルドカード購読 / wildcard subscription".into()));
            } else if !resolved {
                (status, reason) = ("unresolved", Some("ハンドラーを解決できません / handler could not be resolved".into()));
            }
            lk.add_role(h, "event-handler");
            add_endpoint(
                &mut out.endpoints,
                repo_id,
                svc_id,
                EndpointDraft {
                    kind: "event-subscribe",
                    symbol_id: lk.symbols[h].id.clone(),
                    method: None,
                    url: None,
                    origin: None,
                    http_path: None,
                    bus: svc_bus.clone(),
                    topic: if literal { Some(t.clone()) } else { None },
                    key: if literal && !wildcard { Some(t.clone()) } else { None },
                    status,
                    reason: reason.clone(),
                    adapter: raw.receiver.clone(),
                    occurrence: occ,
                    id_salt: if literal { format!("topic:{t}") } else { format!("dyn:{t}") },
                },
            );
            if status == "unresolved" {
                out.unresolved.push(UnresolvedRef {
                    repo_id: repo_id.into(),
                    path: path.into(),
                    line: raw.line,
                    kind: "event-subscribe".into(),
                    detail: t,
                    reason: reason.unwrap_or_default(),
                });
            }
        }

        // ── Guards ──
        let mut seen: HashMap<String, usize> = HashMap::new();
        for g in facts.guards.iter() {
            let sym = &lk.symbols[lk.scope_symbol(path, &g.function)];
            let base = format!("{}:{}", sym.id, g.syntax_hash);
            let n = seen.entry(base).or_insert(0);
            *n += 1;
            out.guards.push(GuardFact {
                id: format!("gd_{}", hash!(repo_id, path, sym.qualified_name, g.syntax_hash, *n)),
                repo_id: repo_id.into(),
                symbol_id: sym.id.clone(),
                symbol: sym.qualified_name.clone(),
                path: path.into(),
                start_line: g.line,
                end_line: g.end_line,
                reject_when: g.reject_when.clone(),
                throws: g.throws.clone(),
                message: g.message.clone(),
                method: g.method.clone(),
                syntax_hash: g.syntax_hash.clone(),
                commit: commit.into(),
            });
        }

        for u in facts.unsupported.iter() {
            out.unresolved.push(UnresolvedRef {
                repo_id: repo_id.into(),
                path: path.into(),
                line: u.line,
                kind: "syntax".into(),
                detail: u.detail.clone(),
                reason: u.reason.clone(),
            });
        }
    }

    // Exported top-level functions are use case candidates too (lower priority).
    for s in lk.symbols.iter_mut() {
        if s.exported && (s.kind == "function" || s.kind == "method") && s.roles.is_empty() {
            s.roles.push("exported-function".into());
        }
    }

    out.symbols = lk.symbols;
    out.symbols.sort_by(|a, b| js_cmp(&a.path, &b.path).then(a.start_line.cmp(&b.start_line)).then_with(|| js_cmp(&a.qualified_name, &b.qualified_name)));
    out.calls.sort_by(|a, b| {
        js_cmp(&a.from_symbol_id, &b.from_symbol_id)
            .then_with(|| js_cmp(&a.to_symbol_id, &b.to_symbol_id))
            .then_with(|| js_cmp(&a.path, &b.path))
            .then(a.line.cmp(&b.line))
    });
    for e in out.endpoints.iter_mut() {
        e.occurrences.sort_by(|a, b| js_cmp(&a.path, &b.path).then(a.line.cmp(&b.line)));
    }
    out.endpoints.sort_by(|a, b| js_cmp(&a.id, &b.id));
    out.guards.sort_by(|a, b| js_cmp(&a.path, &b.path).then(a.start_line.cmp(&b.start_line)));
    out.unresolved.sort_by(|a, b| js_cmp(&a.path, &b.path).then(a.line.cmp(&b.line)).then_with(|| js_cmp(&a.kind, &b.kind)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn http_paths_normalize_params() {
        assert_eq!(normalize_http_path("/orders/:id/items?x=1"), "/orders/{}/items");
        assert_eq!(normalize_http_path("orders/{orderId}"), "/orders/{}");
        assert_eq!(normalize_http_path("/a/[id]"), "/a/{}");
    }

    #[test]
    fn urls_parse() {
        let p = parse_url("https://Orders.internal/orders/confirm").unwrap();
        assert_eq!(p.origin.as_deref(), Some("https://orders.internal"));
        assert_eq!(p.path, "/orders/confirm");
        assert!(parse_url("https://{}/x").is_none());
        assert!(parse_url("/relative").unwrap().origin.is_none());
        assert!(parse_url("relative").is_none());
    }
}
