//! File selection: only supported files inside the target directories are read.
//! Secrets, environment files, generated output, dependencies and symlinks are excluded by
//! default, and every exclusion keeps its reason so a person can check it.

use crate::git::TreeEntry;
use crate::util::trim_dir;
use indexmap::IndexMap;
use regex::Regex;
use std::sync::LazyLock;

pub const MAX_FILE_BYTES: u64 = 1024 * 1024;

static SUPPORTED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\.(ts|tsx|mts|cts)$").unwrap());
static SECRET: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(^|/)(\.env(\..*)?|.*\.(pem|key|p12|pfx|keystore|jks)|id_(rsa|dsa|ecdsa|ed25519)(\.pub)?|\.npmrc|\.netrc|credentials(\.json)?|secrets?\.(json|ya?ml|ts))$").unwrap()
});
static DEPENDENCY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(^|/)(node_modules|bower_components|vendor|jspm_packages|\.pnpm-store|\.yarn)/").unwrap());
static GENERATED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(^|/)(dist|build|out|coverage|\.next|\.nuxt|\.turbo|\.cache|\.output|generated|__generated__|\.git)/|\.min\.[a-z]+$|\.generated\.[a-z]+$")
        .unwrap()
});
static TEST: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(^|/)(__tests__|__mocks__|__fixtures__|e2e)/|\.(test|spec|stories|bench)\.(ts|tsx|mts|cts)$").unwrap());
static DECLARATION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\.d\.[mc]?ts$").unwrap());

#[derive(Debug, Clone)]
pub struct Exclusion {
    pub path: String,
    pub reason: &'static str,
    pub detail: Option<String>,
}

#[derive(Debug, Default)]
pub struct FileSelection {
    pub files: Vec<TreeEntry>,
    pub excluded: Vec<Exclusion>,
    /// Counts for noisy reasons that are not listed path by path (in first-seen order).
    pub summary: IndexMap<&'static str, i64>,
}

pub fn glob_to_regex(glob: &str) -> Regex {
    let chars: Vec<char> = glob.chars().collect();
    let mut re = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '*' {
            if chars.get(i + 1) == Some(&'*') {
                let slash = chars.get(i + 2) == Some(&'/');
                re.push_str(if slash { "(?:.*/)?" } else { ".*" });
                i += if slash { 2 } else { 1 };
            } else {
                re.push_str("[^/]*");
            }
        } else if c == '?' {
            re.push_str("[^/]");
        } else if "\\^$+.()|{}[]".contains(c) {
            re.push('\\');
            re.push(c);
        } else {
            re.push(c);
        }
        i += 1;
    }
    // A pattern without a slash matches at any depth; a trailing "/" means a directory.
    let pattern = if glob.ends_with('/') {
        format!("(^|/){re}")
    } else if !glob.contains('/') {
        format!("(^|/){re}(/|$)")
    } else {
        format!("^{}(/|$)", re.strip_prefix('/').unwrap_or(&re))
    };
    Regex::new(&pattern).unwrap_or_else(|_| Regex::new("$^").unwrap())
}

pub fn select_files(entries: &[TreeEntry], include: &[String], exclude: &[String]) -> FileSelection {
    let mut sel = FileSelection::default();
    let user_rules: Vec<(String, Regex)> = exclude.iter().map(|g| (g.clone(), glob_to_regex(g))).collect();
    let roots: Vec<String> = include.iter().map(|d| trim_dir(d)).filter(|d| !d.is_empty()).collect();

    fn bump(sel: &mut FileSelection, r: &'static str) {
        *sel.summary.entry(r).or_insert(0) += 1;
    }
    fn note(sel: &mut FileSelection, path: &str, reason: &'static str, detail: Option<String>) {
        sel.excluded.push(Exclusion { path: path.to_string(), reason, detail });
        bump(sel, reason);
    }

    for e in entries {
        let p = e.path.as_str();
        if !roots.is_empty() && !roots.iter().any(|r| p == r || p.starts_with(&format!("{r}/"))) {
            bump(&mut sel, "outside-target");
            continue;
        }
        if e.mode == "120000" {
            note(&mut sel, p, "symlink", None);
            continue;
        }
        if e.kind == "commit" {
            note(&mut sel, p, "submodule", None);
            continue;
        }
        if e.kind != "blob" {
            continue;
        }
        if SECRET.is_match(p) {
            note(&mut sel, p, "secret", None);
            continue;
        }
        if DEPENDENCY.is_match(p) {
            if SUPPORTED.is_match(p) {
                bump(&mut sel, "dependency");
            }
            continue;
        }
        if GENERATED.is_match(p) {
            if SUPPORTED.is_match(p) {
                note(&mut sel, p, "generated", None);
            }
            continue;
        }
        if let Some((g, _)) = user_rules.iter().find(|(_, re)| re.is_match(p)) {
            note(&mut sel, p, "user-rule", Some(g.clone()));
            continue;
        }
        if !SUPPORTED.is_match(p) {
            bump(&mut sel, "unsupported-language");
            continue;
        }
        if TEST.is_match(p) {
            note(&mut sel, p, "test", None);
            continue;
        }
        if DECLARATION.is_match(p) {
            note(&mut sel, p, "declaration", None);
            continue;
        }
        if e.size > MAX_FILE_BYTES {
            note(&mut sel, p, "too-large", Some(format!("{} bytes", e.size)));
            continue;
        }
        sel.files.push(e.clone());
    }
    sel.files.sort_by(|a, b| crate::util::js_cmp(&a.path, &b.path));
    sel
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glob_patterns() {
        assert!(glob_to_regex("*.gen.ts").is_match("src/a.gen.ts"));
        assert!(glob_to_regex("legacy/").is_match("src/legacy/x.ts"));
        assert!(glob_to_regex("src/**/old.ts").is_match("src/a/b/old.ts"));
        assert!(glob_to_regex("src/**/old.ts").is_match("src/old.ts"));
        assert!(!glob_to_regex("/src/x.ts").is_match("lib/src/x.ts"));
    }
}
