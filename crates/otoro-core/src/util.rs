//! Small shared helpers: content hashes, IDs, timestamps, code normalization and search folding.

use regex::Regex;
use serde_json::Value;
use sha1::{Digest, Sha1};
use std::cmp::Ordering;
use std::fmt;
use std::sync::LazyLock;
use unicode_normalization::UnicodeNormalization;

/// Short, stable content hash used for identities derived from code facts.
/// Each part is followed by a NUL byte; the first 16 hex digits of the SHA-1 are kept.
pub fn hash<S: AsRef<str>>(parts: &[S]) -> String {
    let mut h = Sha1::new();
    for p in parts {
        h.update(p.as_ref().as_bytes());
        h.update([0u8]);
    }
    let digest = h.finalize();
    let mut out = String::with_capacity(16);
    for b in digest.iter().take(8) {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

/// `hash` over heterogeneous parts, written like the TypeScript call `hash(a, b, 1)`.
#[macro_export]
macro_rules! hash {
    ($($part:expr),* $(,)?) => {
        $crate::util::hash(&[$($crate::util::HashPart::part(&$part)),*])
    };
}

/// Converts a value to the text TypeScript's `String(p ?? "")` would produce.
pub trait HashPart {
    fn part(&self) -> String;
}
impl HashPart for str {
    fn part(&self) -> String {
        self.to_string()
    }
}
impl HashPart for &str {
    fn part(&self) -> String {
        (*self).to_string()
    }
}
impl HashPart for String {
    fn part(&self) -> String {
        self.clone()
    }
}
impl HashPart for &String {
    fn part(&self) -> String {
        (*self).clone()
    }
}
impl<T: HashPart> HashPart for Option<T> {
    fn part(&self) -> String {
        self.as_ref().map(|v| v.part()).unwrap_or_default()
    }
}
macro_rules! num_part {
    ($($t:ty),*) => { $(impl HashPart for $t { fn part(&self) -> String { self.to_string() } })* };
}
num_part!(i32, i64, u32, u64, usize);

pub fn uuid() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// ISO-8601 UTC timestamp with milliseconds, like `new Date().toISOString()`.
pub fn now_iso() -> String {
    iso_from(chrono::Utc::now())
}

pub fn iso_from(t: chrono::DateTime<chrono::Utc>) -> String {
    t.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()
}

static WS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());
static PUNCT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*([(){}\[\],;:!.?&|=<>+*%^~-])\s*").unwrap());

/// Collapse whitespace so that re-indentation or line moves do not change a syntax hash.
pub fn normalize_code(text: &str) -> String {
    let a = WS.replace_all(text, " ");
    let b = PUNCT.replace_all(&a, "$1");
    js_trim(&b).to_string()
}

/// Collapse runs of whitespace to one space and trim.
pub fn collapse(text: &str) -> String {
    js_trim(&WS.replace_all(text, " ")).to_string()
}

/// `String.prototype.trim` (Unicode whitespace and line terminators).
pub fn js_trim(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
}

/// Deterministic JSON (sorted keys) for hashing configuration.
pub fn stable_json(value: &Value) -> String {
    fn sort(v: &Value) -> Value {
        match v {
            Value::Object(m) => {
                let mut keys: Vec<&String> = m.keys().collect();
                keys.sort();
                let mut out = serde_json::Map::new();
                for k in keys {
                    out.insert(k.clone(), sort(&m[k]));
                }
                Value::Object(out)
            }
            Value::Array(a) => Value::Array(a.iter().map(sort).collect()),
            other => other.clone(),
        }
    }
    serde_json::to_string(&sort(value)).unwrap_or_default()
}

static CAMEL1: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"([a-z0-9])([A-Z])").unwrap());
static CAMEL2: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"([A-Z]+)([A-Z][a-z])").unwrap());
static SEPS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[_\-./:]+").unwrap());

/// Fold text for search: NFKC, lowercase, katakana → hiragana, split camelCase/snake_case.
pub fn fold_for_search(text: &str) -> String {
    let a = CAMEL1.replace_all(text, "$1 $2");
    let b = CAMEL2.replace_all(&a, "$1 $2");
    let c = SEPS.replace_all(&b, " ");
    let nfkc: String = c.nfkc().collect();
    nfkc.to_lowercase()
        .chars()
        .map(|ch| {
            if ('\u{30a1}'..='\u{30f6}').contains(&ch) {
                char::from_u32(ch as u32 - 0x60).unwrap_or(ch)
            } else {
                ch
            }
        })
        .collect()
}

/// `s.normalize("NFKC").toLowerCase()`
pub fn nfkc_lower(s: &str) -> String {
    s.nfkc().collect::<String>().to_lowercase()
}

/// Comparison used where TypeScript calls `a.localeCompare(b)`: letters compare
/// case-insensitively first (ICU root collation at primary strength), then lowercase before uppercase.
pub fn locale_cmp(a: &str, b: &str) -> Ordering {
    let key = |s: &str| -> Vec<(u8, String)> {
        s.chars()
            .map(|c| {
                let class = if c.is_whitespace() {
                    0
                } else if c.is_ascii_punctuation() {
                    1
                } else if c.is_ascii_digit() {
                    2
                } else {
                    3
                };
                (class, c.to_lowercase().collect::<String>())
            })
            .collect()
    };
    match key(a).cmp(&key(b)) {
        Ordering::Equal => {
            // Tertiary difference: lowercase sorts before uppercase.
            let flip = |s: &str| s.chars().map(|c| if c.is_uppercase() { c.to_lowercase().next().unwrap_or(c) } else { c.to_uppercase().next().unwrap_or(c) }).collect::<String>();
            flip(a).cmp(&flip(b))
        }
        o => o,
    }
}

/// JavaScript `<` on strings compares UTF-16 code units.
pub fn js_cmp(a: &str, b: &str) -> Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

#[derive(Debug, Clone)]
pub struct OtoroError {
    pub code: String,
    pub message: String,
    pub details: Option<Value>,
}

impl OtoroError {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        Self { code: code.to_string(), message: message.into(), details: None }
    }
    pub fn with(code: &str, message: impl Into<String>, details: Value) -> Self {
        Self { code: code.to_string(), message: message.into(), details: Some(details) }
    }
}

impl fmt::Display for OtoroError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for OtoroError {}

impl From<rusqlite::Error> for OtoroError {
    fn from(e: rusqlite::Error) -> Self {
        OtoroError::new("db-error", e.to_string())
    }
}

impl From<std::io::Error> for OtoroError {
    fn from(e: std::io::Error) -> Self {
        OtoroError::new("io-error", e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, OtoroError>;

/// Stable sort by key, like the TypeScript `sortBy` helper.
pub fn sort_by_key<T, K: Ord, F: FnMut(&T) -> K>(items: &mut [T], f: F) {
    items.sort_by_key(f);
}

/// Strip leading `./`, `/` and trailing `/` (the `replace(/^\.?\/+|\/+$/g, "")` idiom).
pub fn trim_dir(p: &str) -> String {
    let mut s = p;
    if let Some(rest) = s.strip_prefix('.') {
        if rest.starts_with('/') {
            s = rest;
        }
    }
    let s = s.trim_start_matches('/');
    s.trim_end_matches('/').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_matches_typescript() {
        // node -e 'h=require("crypto").createHash("sha1");for(const p of ["a","b"]){h.update(p);h.update("\0")};console.log(h.digest("hex").slice(0,16))'
        assert_eq!(hash(&["a", "b"]), "5b4085401e259f39");
        assert_eq!(crate::hash!("module"), hash(&["module"]));
        assert_eq!(crate::hash!("x", 1, None::<String>), hash(&["x", "1", ""]));
    }

    #[test]
    fn normalize_code_collapses_whitespace_around_punctuation() {
        assert_eq!(normalize_code("if (a  &&\n b) { return 1 ; }"), "if(a&&b){return 1;}");
    }

    #[test]
    fn fold_for_search_splits_and_folds() {
        assert_eq!(fold_for_search("confirmOrder"), "confirm order");
        assert_eq!(fold_for_search("ORDER_ID"), "order id");
        assert_eq!(fold_for_search("チュウモン"), "ちゅうもん");
        assert_eq!(fold_for_search("ＡＢＣ"), "abc");
    }

    #[test]
    fn trim_dir_strips_slashes() {
        assert_eq!(trim_dir("./src/"), "src");
        assert_eq!(trim_dir("/a/b/"), "a/b");
        assert_eq!(trim_dir(".env"), ".env");
    }
}

/// Serialize an f64 the way JSON.stringify prints a JS number (no ".0" on integers).
pub fn ser_js_f64<S: serde::Serializer>(x: &f64, s: S) -> std::result::Result<S::Ok, S::Error> {
    if x.fract() == 0.0 && x.abs() < 1e15 {
        s.serialize_i64(*x as i64)
    } else {
        s.serialize_f64(*x)
    }
}
