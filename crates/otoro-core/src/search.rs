//! Cross-cutting search: Japanese name, English name, alias, symbol, path,
//! HTTP path and topic. The index is in memory and rebuilt when data changes, so a query
//! is a linear scan over folded strings.

use crate::util::{fold_for_search, locale_cmp, Result};
use crate::workspace::Workspace;
use serde::Serialize;
use std::collections::HashMap;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchHit {
    #[serde(rename = "type")]
    pub type_: String,
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub kind: String,
    pub status: Option<String>,
    pub context: Option<String>,
    pub repo_id: Option<String>,
    pub repo_name: Option<String>,
    pub path: Option<String>,
    pub line: Option<i64>,
    pub commit: Option<String>,
    pub matched: String,
    #[serde(serialize_with = "crate::util::ser_js_f64")]
    pub score: f64,
}

struct Term {
    text: String,
    folded: String,
    compact: String,
    weight: f64,
}

struct Entry {
    hit: SearchHit,
    terms: Vec<Term>,
}

fn term(text: &str, weight: f64) -> Term {
    let folded = fold_for_search(text);
    let compact: String = folded.split_whitespace().collect();
    Term { text: text.into(), folded, compact, weight }
}

#[derive(Default)]
pub struct SearchIndex {
    entries: Vec<Entry>,
    built_for: Option<i64>,
}

#[derive(Default)]
pub struct SearchOptions {
    pub limit: Option<usize>,
    pub types: Option<Vec<String>>,
    pub repo_ids: Vec<String>,
}

#[allow(clippy::too_many_arguments)]
fn hit(
    type_: &str,
    id: &str,
    title: &str,
    subtitle: &str,
    kind: &str,
    status: Option<String>,
    context: Option<String>,
    repo_id: Option<String>,
    repo_name: Option<String>,
    path: Option<String>,
    line: Option<i64>,
    commit: Option<String>,
) -> SearchHit {
    SearchHit {
        type_: type_.into(),
        id: id.into(),
        title: title.into(),
        subtitle: subtitle.into(),
        kind: kind.into(),
        status,
        context,
        repo_id,
        repo_name,
        path,
        line,
        commit,
        matched: String::new(),
        score: 0.0,
    }
}

impl SearchIndex {
    fn build(&mut self, ws: &Workspace) -> Result<()> {
        if self.built_for == Some(ws.data_version()) {
            return Ok(());
        }
        let mut entries = Vec::new();
        let repos = ws.list_repos()?;
        let repo_by_id: HashMap<&str, &crate::model::Repo> = repos.iter().map(|r| (r.id.as_str(), r)).collect();
        let concepts = ws.all_concepts()?;
        let by_id: HashMap<&str, &crate::model::Concept> = concepts.iter().map(|c| (c.id.as_str(), c)).collect();
        for c in concepts.iter() {
            let ctx = c.context_id.as_deref().and_then(|id| by_id.get(id)).map(|x| x.name.clone());
            let mut terms = vec![term(&c.name, 1.0)];
            terms.extend(c.aliases.iter().map(|a| term(a, 0.92)));
            if !c.definition.is_empty() {
                terms.push(term(&c.definition, 0.4));
            }
            entries
                .push(Entry { hit: hit("concept", &c.id, &c.name, &c.definition, &c.kind, Some(c.status.clone()), ctx, None, None, None, None, None), terms });
        }
        let facts = ws.load_facts()?;
        for s in facts.symbols.iter() {
            if s.kind == "module" {
                continue;
            }
            let repo = repo_by_id.get(s.repo_id.as_str());
            let mut terms = vec![term(&s.name, 0.85), term(&s.qualified_name, 0.8)];
            if let Some(d) = s.doc.as_deref().filter(|d| !d.is_empty()) {
                terms.push(term(d, 0.3));
            }
            entries.push(Entry {
                hit: hit(
                    "symbol",
                    &s.id,
                    &s.qualified_name,
                    &format!("{}:{}", s.path, s.start_line),
                    &s.kind,
                    None,
                    None,
                    Some(s.repo_id.clone()),
                    repo.map(|r| r.name.clone()),
                    Some(s.path.clone()),
                    Some(s.start_line),
                    Some(s.commit.clone()),
                ),
                terms,
            });
        }
        let mut seen = std::collections::HashSet::new();
        for e in facts.endpoints.iter() {
            let Some(key) = e.key.as_deref().filter(|k| !k.is_empty()) else { continue };
            if !seen.insert(e.id.clone()) {
                continue;
            }
            let is_http = e.kind.starts_with("http");
            let repo = repo_by_id.get(e.repo_id.as_str());
            let occ = e.occurrences.first();
            let label = if is_http {
                if e.kind == "http-serve" {
                    "serves"
                } else {
                    "requests"
                }
            } else if e.kind == "event-publish" {
                "publishes"
            } else {
                "subscribes"
            };
            let title = if is_http { key.to_string() } else { e.topic.clone().unwrap_or_else(|| key.to_string()) };
            let subtitle = format!("{label} · {}:{}", occ.map(|o| o.path.clone()).unwrap_or_default(), occ.map(|o| o.line.to_string()).unwrap_or_default());
            let mut terms = vec![term(key, 0.85)];
            if let Some(u) = e.url.as_deref().filter(|u| !u.is_empty()) {
                terms.push(term(u, 0.6));
            }
            if let Some(p) = e.http_path.as_deref().filter(|p| !p.is_empty()) {
                terms.push(term(p, 0.8));
            }
            entries.push(Entry {
                hit: hit(
                    if is_http { "http" } else { "event" },
                    &e.id,
                    &title,
                    &subtitle,
                    &e.kind,
                    Some(e.status.clone()),
                    None,
                    Some(e.repo_id.clone()),
                    repo.map(|r| r.name.clone()),
                    occ.map(|o| o.path.clone()),
                    occ.map(|o| o.line),
                    occ.map(|o| o.commit.clone()),
                ),
                terms,
            });
        }
        for r in repos.iter() {
            entries.push(Entry {
                hit: hit(
                    "repo",
                    &r.id,
                    &r.name,
                    &r.path,
                    "Repository",
                    Some(r.status.clone()),
                    None,
                    Some(r.id.clone()),
                    Some(r.name.clone()),
                    None,
                    None,
                    r.published_commit.clone(),
                ),
                terms: vec![term(&r.name, 0.9)],
            });
            for (path, _) in ws.files(&r.id)? {
                entries.push(Entry {
                    hit: hit(
                        "file",
                        &format!("{}:{path}", r.id),
                        &path,
                        &r.name,
                        "File",
                        None,
                        None,
                        Some(r.id.clone()),
                        Some(r.name.clone()),
                        Some(path.clone()),
                        Some(1),
                        r.published_commit.clone(),
                    ),
                    terms: vec![term(&path, 0.5)],
                });
            }
        }
        self.entries = entries;
        self.built_for = Some(ws.data_version());
        Ok(())
    }

    pub fn search(&mut self, ws: &Workspace, query: &str, opts: &SearchOptions) -> Result<Vec<SearchHit>> {
        self.build(ws)?;
        let q = fold_for_search(query).trim().to_string();
        if q.is_empty() {
            return Ok(vec![]);
        }
        let tokens: Vec<&str> = q.split_whitespace().collect();
        let compact: String = q.split_whitespace().collect();
        let mut out = Vec::new();
        for e in self.entries.iter() {
            if let Some(types) = &opts.types {
                if !types.contains(&e.hit.type_) {
                    continue;
                }
            }
            if !opts.repo_ids.is_empty() {
                if let Some(rid) = &e.hit.repo_id {
                    if !opts.repo_ids.contains(rid) {
                        continue;
                    }
                }
            }
            let mut best = 0.0f64;
            let mut matched = String::new();
            for t in e.terms.iter() {
                let (f, fc) = (&t.folded, &t.compact);
                let mut s = if *f == q || *fc == compact {
                    100.0
                } else if f.starts_with(&q) || fc.starts_with(&compact) {
                    75.0
                } else if f.contains(&q) || fc.contains(&compact) {
                    55.0
                } else if tokens.len() > 1 && tokens.iter().all(|tok| f.contains(tok)) {
                    45.0
                } else {
                    0.0
                };
                s *= t.weight;
                if s > best {
                    best = s;
                    matched = t.text.clone();
                }
            }
            if best <= 0.0 {
                continue;
            }
            // Accepted knowledge first, rejected last.
            match e.hit.status.as_deref() {
                Some("accepted") => best += 8.0,
                Some("rejected") => best -= 30.0,
                _ => {}
            }
            if e.hit.type_ == "concept" {
                best += 4.0;
            }
            let mut h = e.hit.clone();
            h.matched = matched;
            h.score = (best * 10.0).round() / 10.0;
            out.push(h);
        }
        out.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal).then_with(|| locale_cmp(&a.title, &b.title)));
        out.truncate(opts.limit.unwrap_or(50));
        Ok(out)
    }
}
