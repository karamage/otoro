//! Per-file extraction. A pure function of (file extension, content, options):
//! the result is cached by blob SHA, which is what makes incremental and full analysis
//! produce identical facts.
//!
//! The walk mirrors the TypeScript-compiler implementation it replaces: the same nodes are
//! visited in the same order, so identities derived from the facts stay the same.

use crate::hash;
use crate::util::{collapse, locale_cmp, normalize_code};
use oxc_allocator::Allocator;
use oxc_ast::ast::*;
use oxc_ast_visit::{walk, Visit};
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType, Span};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::LazyLock;

pub const EXTRACTOR_VERSION: &str = "oxc-extract/1";

pub struct ExtractOptions {
    pub router_receivers: Regex,
    pub event_receivers: Regex,
    pub http_clients: Vec<&'static str>,
    pub http_client_objects: Regex,
}

pub static DEFAULT_EXTRACT_OPTIONS: LazyLock<ExtractOptions> = LazyLock::new(|| ExtractOptions {
    router_receivers: Regex::new(r"^(router|app|server|api|routes?|[a-z][A-Za-z0-9_]*Router)$").unwrap(),
    event_receivers: Regex::new(r"^(bus|[a-z][A-Za-z0-9_]*Bus|broker|[a-z][A-Za-z0-9_]*Broker|pubsub|pubSub|events)$").unwrap(),
    http_clients: vec!["fetch", "$fetch", "ofetch"],
    http_client_objects: Regex::new(r"^(axios|http|httpClient|client|ky)$").unwrap(),
});

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Decorator {
    pub name: String,
    pub arg: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ExtractedSymbol {
    pub kind: String,
    pub name: String,
    pub qualified_name: String,
    pub start_line: i64,
    pub end_line: i64,
    pub exported: bool,
    pub doc: Option<String>,
    pub doc_lines: Option<(i64, i64)>,
    pub signature: Option<String>,
    pub syntax_hash: String,
    /// Property names (types/classes) for Entity / ValueObject heuristics.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub members: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub readonly_members: Option<i64>,
    /// Parameter type names (functions) used to propose actsOn.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub param_types: Option<Vec<String>>,
    /// Decorators on classes / methods, e.g. Controller("orders").
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub decorators: Option<Vec<Decorator>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum CalleeRef {
    Id { name: String },
    This { name: String },
    Member { object: String, name: String },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ExtractedCall {
    pub from: String,
    pub callee: CalleeRef,
    pub line: i64,
}

/// A string-valued expression: a literal, a template with holes (`{}`), or something dynamic.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum ValueRef {
    Literal {
        value: String,
        folded: bool,
    },
    /// `value` uses "{}" for substitutions; `holes[i]` names the identifier behind the i-th "{}" when known.
    Template {
        value: String,
        folded: bool,
        holes: Vec<Option<String>>,
    },
    Dynamic {
        text: String,
    },
}

impl ValueRef {
    pub fn text(&self) -> &str {
        match self {
            ValueRef::Literal { value, .. } | ValueRef::Template { value, .. } => value,
            ValueRef::Dynamic { text } => text,
        }
    }
    pub fn is_dynamic(&self) -> bool {
        matches!(self, ValueRef::Dynamic { .. })
    }
    pub fn is_literal(&self) -> bool {
        matches!(self, ValueRef::Literal { .. })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum HandlerRef {
    Ref {
        name: String,
    },
    Inline {
        #[serde(rename = "qualifiedName")]
        qualified_name: String,
    },
    None,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ExtractedHttpRequest {
    pub from: String,
    pub client: String,
    /// `None` → dynamic
    pub method: Option<String>,
    pub url: ValueRef,
    pub line: i64,
    pub end_line: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ExtractedRoute {
    pub from: String,
    pub receiver: String,
    pub method: String,
    pub path: ValueRef,
    pub handler: HandlerRef,
    pub line: i64,
    pub end_line: i64,
    pub adapter: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ExtractedPublish {
    pub from: String,
    pub receiver: String,
    pub topic: ValueRef,
    pub line: i64,
    pub end_line: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ExtractedSubscribe {
    pub from: String,
    pub receiver: String,
    pub topic: ValueRef,
    pub handler: HandlerRef,
    pub line: i64,
    pub end_line: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ExtractedGuard {
    pub function: String,
    /// Condition under which the operation is rejected, as written.
    pub reject_when: String,
    pub throws: String,
    pub message: Option<String>,
    pub line: i64,
    pub end_line: i64,
    pub condition_line: i64,
    /// "guard-clause" | "assertion"
    pub method: String,
    pub syntax_hash: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ExtractedImport {
    pub local: String,
    /// "default", "*" or the exported name
    pub imported: String,
    pub from: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ExportFrom {
    pub name: String,
    pub from: String,
    pub imported: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ParseError {
    pub line: i64,
    pub column: i64,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Unsupported {
    pub line: i64,
    pub detail: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct FileFacts {
    pub version: String,
    pub parse_errors: Vec<ParseError>,
    pub line_count: i64,
    pub symbols: Vec<ExtractedSymbol>,
    pub imports: Vec<ExtractedImport>,
    pub exports_from: Vec<ExportFrom>,
    pub calls: Vec<ExtractedCall>,
    pub http_requests: Vec<ExtractedHttpRequest>,
    pub routes: Vec<ExtractedRoute>,
    pub publishes: Vec<ExtractedPublish>,
    pub subscribes: Vec<ExtractedSubscribe>,
    pub guards: Vec<ExtractedGuard>,
    /// Exported top-level string constants, so other files can fold `${BASE}/path`.
    pub constants: indexmap::IndexMap<String, String>,
    pub unsupported: Vec<Unsupported>,
}

const HTTP_METHODS: [&str; 8] = ["get", "post", "put", "patch", "delete", "head", "options", "all"];
const PUBLISH_METHODS: [&str; 2] = ["publish", "emit"];
const SUBSCRIBE_METHODS: [&str; 2] = ["subscribe", "on"];
const MODULE: &str = "<module>";

fn nest_method(name: &str) -> Option<&'static str> {
    Some(match name {
        "Get" => "GET",
        "Post" => "POST",
        "Put" => "PUT",
        "Patch" => "PATCH",
        "Delete" => "DELETE",
        "Head" => "HEAD",
        "Options" => "OPTIONS",
        "All" => "ALL",
        _ => return None,
    })
}

pub fn extract_file(file_name: &str, content: &str) -> FileFacts {
    extract_file_with(file_name, content, &DEFAULT_EXTRACT_OPTIONS)
}

pub fn extract_file_with(file_name: &str, content: &str, options: &ExtractOptions) -> FileFacts {
    let allocator = Allocator::default();
    let source_type = if file_name.ends_with(".tsx") { SourceType::tsx() } else { SourceType::ts() }.with_unambiguous(true);
    let ret = Parser::new(&allocator, content, source_type).parse();
    let lines = LineIndex::new(content);

    let mut x = Extractor {
        src: content,
        lines: &lines,
        options,
        jsdoc: HashMap::new(),
        constants: HashMap::new(),
        inline_counter: HashMap::new(),
        scope: MODULE.to_string(),
        cls: None,
        facts: FileFacts { version: EXTRACTOR_VERSION.to_string(), line_count: lines.line_of(content.len() as u32), ..Default::default() },
    };

    for d in ret.diagnostics.iter() {
        let start = d.labels.first().map(|l| l.offset()).unwrap_or(0);
        let (line, column) = lines.line_col(content, start);
        x.facts.parse_errors.push(ParseError { line, column, message: d.message.to_string() });
    }

    for c in ret.program.comments.iter() {
        if c.is_jsdoc() {
            x.jsdoc.entry(c.attached_to).or_default().push(c.span);
        }
    }

    // ── Constant folding: top-level `const X = "..."` string values ──
    for stmt in ret.program.body.iter() {
        let (decl, exported) = match stmt {
            Statement::VariableDeclaration(v) => (v.as_ref(), false),
            Statement::ExportDeclaration(e) => match &e.declaration {
                Declaration::VariableDeclaration(v) => (v.as_ref(), true),
                _ => continue,
            },
            _ => continue,
        };
        if decl.kind != VariableDeclarationKind::Const {
            continue;
        }
        for d in decl.declarations.iter() {
            let (BindingPattern::BindingIdentifier(id), Some(init)) = (&d.id, &d.init) else { continue };
            if let ValueRef::Literal { value, .. } = x.eval_string(init) {
                x.constants.insert(id.name.to_string(), value.clone());
                if exported {
                    x.facts.constants.insert(id.name.to_string(), value);
                }
            }
        }
    }

    // ── Main walk ──
    x.facts.symbols.push(ExtractedSymbol {
        kind: "module".into(),
        name: MODULE.into(),
        qualified_name: MODULE.into(),
        start_line: 1,
        end_line: x.facts.line_count,
        exported: false,
        doc: None,
        doc_lines: None,
        signature: None,
        syntax_hash: hash!("module"),
        members: None,
        readonly_members: None,
        param_types: None,
        decorators: None,
    });
    for stmt in ret.program.body.iter() {
        x.visit_statement(stmt);
    }

    // ── NestJS-style controllers: @Controller("orders") + @Post("confirm") ──
    let mut nest_routes = Vec::new();
    for cls in x.facts.symbols.iter().filter(|s| s.kind == "class") {
        let Some(ctrl) = cls.decorators.as_ref().and_then(|d| d.iter().find(|d| d.name == "Controller")) else { continue };
        let prefix = format!("{}.", cls.name);
        for m in x.facts.symbols.iter().filter(|s| s.kind == "method" && s.qualified_name.starts_with(&prefix)) {
            for d in m.decorators.iter().flatten() {
                let Some(http_method) = nest_method(&d.name) else { continue };
                let path = join_path(ctrl.arg.as_deref().unwrap_or(""), d.arg.as_deref().unwrap_or(""));
                nest_routes.push(ExtractedRoute {
                    from: m.qualified_name.clone(),
                    receiver: cls.name.clone(),
                    method: http_method.into(),
                    path: ValueRef::Literal { value: path, folded: false },
                    handler: HandlerRef::Ref { name: m.qualified_name.clone() },
                    line: m.start_line,
                    end_line: m.start_line,
                    adapter: "nestjs".into(),
                });
            }
        }
    }
    x.facts.routes.extend(nest_routes);

    x.facts.symbols.sort_by(|a, b| a.start_line.cmp(&b.start_line).then_with(|| locale_cmp(&a.qualified_name, &b.qualified_name)));
    x.facts
}

/// Line numbers (1-based) the way TypeScript counts them: `\n`, `\r\n`, `\r`, U+2028 and U+2029 end a line.
struct LineIndex {
    starts: Vec<u32>,
}

impl LineIndex {
    fn new(text: &str) -> Self {
        let mut starts = vec![0u32];
        let bytes = text.as_bytes();
        let mut i = 0usize;
        while i < bytes.len() {
            match bytes[i] {
                b'\r' => {
                    if bytes.get(i + 1) == Some(&b'\n') {
                        i += 1;
                    }
                    starts.push(i as u32 + 1);
                }
                b'\n' => starts.push(i as u32 + 1),
                0xE2 if bytes.get(i + 1) == Some(&0x80) && matches!(bytes.get(i + 2), Some(0xA8) | Some(0xA9)) => {
                    i += 2;
                    starts.push(i as u32 + 1);
                }
                _ => {}
            }
            i += 1;
        }
        LineIndex { starts }
    }

    fn line_of(&self, pos: u32) -> i64 {
        self.starts.partition_point(|s| *s <= pos) as i64
    }

    /// 1-based line and UTF-16 column.
    fn line_col(&self, text: &str, pos: u32) -> (i64, i64) {
        let line = self.line_of(pos);
        let start = self.starts[(line - 1) as usize] as usize;
        let end = (pos as usize).min(text.len());
        let col = text.get(start..end).map(|s| s.encode_utf16().count()).unwrap_or(0);
        (line, col as i64 + 1)
    }
}

/// A function-like node: a function declaration/expression or an arrow function.
#[derive(Clone, Copy)]
enum FnRef<'b, 'a> {
    Func(&'b Function<'a>),
    Arrow(&'b ArrowFunctionExpression<'a>),
}

impl<'b, 'a> FnRef<'b, 'a> {
    fn params(&self) -> &'b FormalParameters<'a> {
        match self {
            FnRef::Func(f) => &f.params,
            FnRef::Arrow(a) => &a.params,
        }
    }
    fn this_param(&self) -> Option<&'b TSThisParameter<'a>> {
        match self {
            FnRef::Func(f) => f.this_param.as_deref(),
            FnRef::Arrow(_) => None,
        }
    }
    fn has_body(&self) -> bool {
        match self {
            FnRef::Func(f) => f.body.is_some(),
            FnRef::Arrow(_) => true,
        }
    }
    fn span(&self) -> Span {
        match self {
            FnRef::Func(f) => f.span,
            FnRef::Arrow(a) => a.span,
        }
    }
}

/// Collects type reference names in pre-order, like `typeNamesOf`.
struct TypeNames(Vec<String>);

impl<'a> Visit<'a> for TypeNames {
    fn visit_ts_type_reference(&mut self, it: &TSTypeReference<'a>) {
        let name = match &it.type_name {
            TSTypeName::IdentifierReference(id) => id.name.to_string(),
            TSTypeName::QualifiedName(q) => q.right.name.to_string(),
            other => other.to_string(),
        };
        self.0.push(name);
        walk::walk_ts_type_reference(self, it);
    }
}

static NEG_PAREN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^!\(.*\)$").unwrap());
static NEG_WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^![A-Za-z0-9_.$]+$").unwrap());
static WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_.$]+$").unwrap());

fn negate(cond: &str) -> String {
    if NEG_PAREN.is_match(cond) {
        return cond[2..cond.len() - 1].to_string();
    }
    if NEG_WORD.is_match(cond) {
        return cond[1..].to_string();
    }
    if WORD.is_match(cond) {
        return format!("!{cond}");
    }
    format!("!({cond})")
}

/// `text.slice(0, n)` counting UTF-16 code units.
fn js_slice(text: &str, n: usize) -> String {
    let mut units = 0;
    let mut out = String::new();
    for c in text.chars() {
        units += c.len_utf16();
        if units > n {
            break;
        }
        out.push(c);
    }
    out
}

pub fn join_path(prefix: &str, path: &str) -> String {
    let parts: Vec<&str> = [prefix, path].iter().map(|p| p.trim_matches('/')).filter(|p| !p.is_empty()).collect();
    format!("/{}", parts.join("/"))
}

/// Text of a JSDoc comment before its first block tag, the way `getTextOfJSDocComment` reads it.
fn jsdoc_text(raw: &str) -> Option<String> {
    let inner = raw.strip_prefix("/**").unwrap_or(raw);
    let inner = inner.strip_suffix("*/").unwrap_or(inner);
    let mut out: Vec<String> = Vec::new();
    'lines: for (i, line) in inner.split('\n').enumerate() {
        let line = line.strip_suffix('\r').unwrap_or(line);
        let content: &str = if i == 0 {
            line.trim_start()
        } else {
            let t = line.trim_start();
            if let Some(rest) = t.strip_prefix('*') {
                rest.strip_prefix(' ').or_else(|| rest.strip_prefix('\t')).unwrap_or(rest)
            } else {
                t
            }
        };
        // A block tag starts at the beginning of the content or after whitespace.
        let mut prev_ws = true;
        for (idx, ch) in content.char_indices() {
            if ch == '@' && prev_ws {
                out.push(content[..idx].trim_end().to_string());
                break 'lines;
            }
            prev_ws = ch == ' ' || ch == '\t';
        }
        out.push(content.trim_end().to_string());
    }
    let text = out.join("\n");
    let text = crate::util::js_trim(&text);
    if text.is_empty() {
        None
    } else {
        Some(text.to_string())
    }
}

struct Extractor<'s> {
    src: &'s str,
    lines: &'s LineIndex,
    options: &'s ExtractOptions,
    jsdoc: HashMap<u32, Vec<Span>>,
    constants: HashMap<String, String>,
    inline_counter: HashMap<String, usize>,
    /// Qualified name of the enclosing symbol.
    scope: String,
    /// Enclosing class name, for `this.x` handlers and calls.
    cls: Option<String>,
    facts: FileFacts,
}

/// A declaration's own span widened to include `export` / `export default` and leading decorators.
fn outer(start: u32, end: u32, decorators: &[oxc_ast::ast::Decorator]) -> Span {
    let s = decorators.first().map(|d| d.span.start.min(start)).unwrap_or(start);
    Span::new(s, end)
}

impl<'s> Extractor<'s> {
    fn text(&self, span: Span) -> &'s str {
        self.src.get(span.start as usize..span.end as usize).unwrap_or("")
    }
    fn start_line(&self, span: Span) -> i64 {
        self.lines.line_of(span.start)
    }
    fn end_line(&self, span: Span) -> i64 {
        self.lines.line_of(span.end)
    }

    fn eval_string(&self, node: &Expression) -> ValueRef {
        match node {
            Expression::StringLiteral(s) => ValueRef::Literal { value: js(s.value), folded: false },
            Expression::TemplateLiteral(t) if t.expressions.is_empty() => {
                ValueRef::Literal { value: t.quasis.first().map(|q| cooked(q)).unwrap_or_default(), folded: false }
            }
            Expression::ParenthesizedExpression(p) => self.eval_string(&p.expression),
            Expression::TSAsExpression(a) => self.eval_string(&a.expression),
            Expression::TSSatisfiesExpression(a) => self.eval_string(&a.expression),
            Expression::Identifier(id) => {
                if let Some(v) = self.constants.get(id.name.as_str()) {
                    ValueRef::Literal { value: v.clone(), folded: true }
                } else {
                    ValueRef::Template { value: "{}".into(), folded: false, holes: vec![Some(id.name.to_string())] }
                }
            }
            Expression::TemplateLiteral(t) => {
                let mut value = t.quasis.first().map(|q| cooked(q)).unwrap_or_default();
                let mut folded = false;
                let mut holes: Vec<Option<String>> = Vec::new();
                for (i, e) in t.expressions.iter().enumerate() {
                    match self.eval_string(e) {
                        ValueRef::Literal { value: v, .. } => {
                            value += &v;
                            folded = true;
                        }
                        ValueRef::Template { value: v, holes: h, .. } => {
                            value += &v;
                            holes.extend(h);
                        }
                        ValueRef::Dynamic { .. } => {
                            value += "{}";
                            holes.push(None);
                        }
                    }
                    value += &t.quasis.get(i + 1).map(|q| cooked(q)).unwrap_or_default();
                }
                if holes.is_empty() {
                    ValueRef::Literal { value, folded: true }
                } else {
                    ValueRef::Template { value, folded, holes }
                }
            }
            Expression::BinaryExpression(b) if b.operator == BinaryOperator::Addition => {
                let l = self.eval_string(&b.left);
                let r = self.eval_string(&b.right);
                if l.is_dynamic() && r.is_dynamic() {
                    return ValueRef::Dynamic { text: js_slice(&collapse(self.text(b.span)), 200) };
                }
                let part = |v: ValueRef| -> (String, Vec<Option<String>>) {
                    match v {
                        ValueRef::Dynamic { .. } => ("{}".into(), vec![None]),
                        ValueRef::Literal { value, .. } => (value, vec![]),
                        ValueRef::Template { value, holes, .. } => (value, holes),
                    }
                };
                let (av, ah) = part(l);
                let (bv, bh) = part(r);
                let holes: Vec<Option<String>> = ah.into_iter().chain(bh).collect();
                if holes.is_empty() {
                    ValueRef::Literal { value: av + &bv, folded: true }
                } else {
                    ValueRef::Template { value: av + &bv, folded: true, holes }
                }
            }
            other => ValueRef::Dynamic { text: js_slice(&collapse(self.text(other.span())), 200) },
        }
    }

    fn eval_argument(&self, arg: &Argument) -> ValueRef {
        match arg.as_expression() {
            Some(e) => self.eval_string(e),
            None => ValueRef::Dynamic { text: js_slice(&collapse(self.text(arg.span())), 200) },
        }
    }

    fn doc_of(&self, start: u32) -> (Option<String>, Option<(i64, i64)>) {
        let Some(last) = self.jsdoc.get(&start).and_then(|v| v.last()) else { return (None, None) };
        match jsdoc_text(self.text(*last)) {
            Some(t) => (Some(t), Some((self.start_line(*last), self.end_line(*last)))),
            None => (None, None),
        }
    }

    fn decorators_of(&self, decorators: &[oxc_ast::ast::Decorator]) -> Vec<Decorator> {
        let mut out = Vec::new();
        for d in decorators {
            match &d.expression {
                Expression::CallExpression(call) => {
                    let Expression::Identifier(id) = &call.callee else { continue };
                    let mut arg = None;
                    if let Some(first) = call.arguments.first() {
                        let v = self.eval_argument(first);
                        arg = if v.is_dynamic() { None } else { Some(v.text().to_string()) };
                        if let Argument::ObjectExpression(obj) = first {
                            for p in obj.properties.iter() {
                                if let ObjectPropertyKind::ObjectProperty(p) = p {
                                    if !p.shorthand && self.text(p.key.span()) == "path" {
                                        let pv = self.eval_string(&p.value);
                                        arg = if pv.is_dynamic() { None } else { Some(pv.text().to_string()) };
                                    }
                                }
                            }
                        }
                    }
                    out.push(Decorator { name: id.name.to_string(), arg });
                }
                Expression::Identifier(id) => out.push(Decorator { name: id.name.to_string(), arg: None }),
                _ => {}
            }
        }
        out
    }

    fn type_names(&self, ann: Option<&TSTypeAnnotation>, into: &mut TypeNames) {
        if let Some(a) = ann {
            into.visit_ts_type(&a.type_annotation);
        }
    }

    fn param_types(&self, f: FnRef) -> Vec<String> {
        let mut names = TypeNames(Vec::new());
        if let Some(t) = f.this_param() {
            self.type_names(t.type_annotation.as_deref(), &mut names);
        }
        for p in f.params().items.iter() {
            self.type_names(p.type_annotation.as_deref(), &mut names);
        }
        if let Some(r) = &f.params().rest {
            self.type_names(r.type_annotation.as_deref(), &mut names);
        }
        let mut seen = std::collections::HashSet::new();
        names.0.into_iter().filter(|n| seen.insert(n.clone())).collect()
    }

    fn signature_of(&self, f: FnRef) -> String {
        let mut parts: Vec<&str> = Vec::new();
        if let Some(t) = f.this_param() {
            parts.push(self.text(t.span));
        }
        for p in f.params().items.iter() {
            parts.push(self.text(p.span));
        }
        if let Some(r) = &f.params().rest {
            parts.push(self.text(r.span));
        }
        normalize_code(&format!("({})", parts.join(",")))
    }

    fn push_symbol(&mut self, mut s: ExtractedSymbol, holder: Span) {
        s.syntax_hash = hash!(normalize_code(self.text(holder)));
        self.facts.symbols.push(s);
    }

    fn members_of_class(&self, body: &ClassBody) -> (Vec<String>, i64) {
        let mut names = Vec::new();
        let mut ro = 0;
        for m in body.body.iter() {
            match m {
                ClassElement::PropertyDefinition(p) => {
                    names.push(self.text(p.key.span()).to_string());
                    if p.readonly {
                        ro += 1;
                    }
                }
                ClassElement::AccessorProperty(p) => names.push(self.text(p.key.span()).to_string()),
                ClassElement::MethodDefinition(md) if md.kind == MethodDefinitionKind::Constructor => {
                    for p in md.value.params.items.iter() {
                        if p.accessibility.is_some() || p.readonly || p.r#override {
                            names.push(self.text(p.pattern.span()).to_string());
                            if p.readonly {
                                ro += 1;
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        (names, ro)
    }

    fn members_of_signatures(&self, sigs: &[TSSignature]) -> (Vec<String>, i64) {
        let mut names = Vec::new();
        let mut ro = 0;
        for s in sigs {
            if let TSSignature::TSPropertySignature(p) = s {
                names.push(self.text(p.key.span()).to_string());
                if p.readonly {
                    ro += 1;
                }
            }
        }
        (names, ro)
    }

    fn inline_name(&mut self, base: &str) -> String {
        let n = self.inline_counter.entry(base.to_string()).or_insert(0);
        *n += 1;
        if *n == 1 {
            base.to_string()
        } else {
            format!("{base}#{n}")
        }
    }

    /// Walk a function body with `scope` / `cls` set, then restore them.
    fn walk_body_in<'a>(&mut self, f: FnRef<'_, 'a>, scope: &str, cls: Option<String>) {
        let saved_scope = std::mem::replace(&mut self.scope, scope.to_string());
        let saved_cls = std::mem::replace(&mut self.cls, cls);
        match f {
            FnRef::Func(func) => {
                if let Some(b) = &func.body {
                    self.visit_function_body(b);
                }
            }
            FnRef::Arrow(a) => match &a.body {
                ArrowFunctionBody::FunctionBody(b) => self.visit_function_body(b),
                other => self.visit_expression(other.to_expression()),
            },
        }
        self.scope = saved_scope;
        self.cls = saved_cls;
    }

    #[allow(clippy::too_many_arguments)]
    fn declare_function<'a>(
        &mut self,
        name: &str,
        qn: &str,
        f: FnRef<'_, 'a>,
        holder: Span,
        holder_decorators: &[oxc_ast::ast::Decorator],
        exported: bool,
        kind: &str,
    ) {
        let existing = self.facts.symbols.iter().position(|s| s.qualified_name == qn && s.kind == kind);
        if let Some(i) = existing {
            // Overloads: one symbol spanning all declarations; signature from the implementation.
            let (sl, el) = (self.start_line(holder), self.end_line(holder));
            let sig = if f.has_body() { Some(self.signature_of(f)) } else { None };
            let s = &mut self.facts.symbols[i];
            s.start_line = s.start_line.min(sl);
            s.end_line = s.end_line.max(el);
            if let Some(sig) = sig {
                s.signature = Some(sig);
            }
        } else {
            let (doc, doc_lines) = self.doc_of(holder.start);
            let sym = ExtractedSymbol {
                kind: kind.into(),
                name: name.into(),
                qualified_name: qn.into(),
                start_line: self.start_line(holder),
                end_line: self.end_line(holder),
                exported,
                doc,
                doc_lines,
                signature: Some(self.signature_of(f)),
                syntax_hash: String::new(),
                members: None,
                readonly_members: None,
                param_types: Some(self.param_types(f)),
                decorators: Some(self.decorators_of(holder_decorators)),
            };
            self.push_symbol(sym, holder);
        }
        let cls = self.cls.clone();
        self.walk_body_in(f, qn, cls);
    }

    fn scoped_name(&self, name: &str) -> String {
        if self.scope == MODULE {
            name.to_string()
        } else {
            format!("{}.{}", self.scope, name)
        }
    }

    fn function_declaration(&mut self, f: &Function, holder: Span, exported: bool) {
        let Some(id) = &f.id else { return };
        let qn = self.scoped_name(&id.name);
        self.declare_function(&id.name.clone(), &qn, FnRef::Func(f), holder, &[], exported, "function");
    }

    fn variable_statement(&mut self, v: &VariableDeclaration, holder: Span, exported: bool) {
        for d in v.declarations.iter() {
            let Some(init) = &d.init else { continue };
            let func = match init {
                Expression::ArrowFunctionExpression(a) => Some(FnRef::Arrow(a)),
                Expression::FunctionExpression(f) => Some(FnRef::Func(f)),
                _ => None,
            };
            match (&d.id, func) {
                (BindingPattern::BindingIdentifier(id), Some(f)) => {
                    let qn = self.scoped_name(&id.name);
                    self.declare_function(&id.name.clone(), &qn, f, holder, &[], exported, "function");
                }
                _ => self.visit_expression(init),
            }
        }
    }

    fn class_declaration(&mut self, c: &Class, holder: Span, exported: bool) {
        let Some(id) = &c.id else { return };
        let name = id.name.to_string();
        let (doc, doc_lines) = self.doc_of(holder.start);
        let (members, ro) = self.members_of_class(&c.body);
        let sym = ExtractedSymbol {
            kind: "class".into(),
            name: name.clone(),
            qualified_name: name.clone(),
            start_line: self.start_line(holder),
            end_line: self.end_line(holder),
            exported,
            doc,
            doc_lines,
            signature: None,
            syntax_hash: String::new(),
            members: Some(members),
            readonly_members: Some(ro),
            param_types: None,
            decorators: Some(self.decorators_of(&c.decorators)),
        };
        self.push_symbol(sym, holder);
        for member in c.body.body.iter() {
            match member {
                ClassElement::MethodDefinition(m) if matches!(m.kind, MethodDefinitionKind::Method | MethodDefinitionKind::Get) => {
                    let PropertyKey::StaticIdentifier(key) = &m.key else { continue };
                    let qn = format!("{name}.{}", key.name);
                    let saved = self.cls.replace(name.clone());
                    self.declare_function(&key.name.clone(), &qn, FnRef::Func(&m.value), m.span, &m.decorators, exported, "method");
                    self.cls = saved;
                }
                ClassElement::PropertyDefinition(p) => {
                    let PropertyKey::StaticIdentifier(key) = &p.key else { continue };
                    let func = match &p.value {
                        Some(Expression::ArrowFunctionExpression(a)) => FnRef::Arrow(a),
                        Some(Expression::FunctionExpression(f)) => FnRef::Func(f),
                        _ => continue,
                    };
                    let qn = format!("{name}.{}", key.name);
                    let saved = self.cls.replace(name.clone());
                    self.declare_function(&key.name.clone(), &qn, func, p.span, &p.decorators, exported, "method");
                    self.cls = saved;
                }
                ClassElement::MethodDefinition(m) if m.kind == MethodDefinitionKind::Constructor && m.value.body.is_some() => {
                    self.walk_body_in(FnRef::Func(&m.value), &format!("{name}.constructor"), Some(name.clone()));
                }
                _ => {}
            }
        }
    }

    fn type_declaration(&mut self, kind: &str, name: &str, members: Option<(Vec<String>, i64)>, holder: Span, exported: bool) {
        let (doc, doc_lines) = self.doc_of(holder.start);
        let (members, ro) = match members {
            Some((m, r)) => (Some(m), Some(r)),
            None => (None, None),
        };
        let sym = ExtractedSymbol {
            kind: kind.into(),
            name: name.into(),
            qualified_name: name.into(),
            start_line: self.start_line(holder),
            end_line: self.end_line(holder),
            exported,
            doc,
            doc_lines,
            signature: None,
            syntax_hash: String::new(),
            members,
            readonly_members: ro,
            param_types: None,
            decorators: None,
        };
        self.push_symbol(sym, holder);
    }

    /// Handles a declaration; returns false when it is not one the walk treats specially.
    fn declaration(&mut self, d: &Declaration, holder: Option<Span>, exported: bool) -> bool {
        match d {
            Declaration::FunctionDeclaration(f) if f.id.is_some() => {
                self.function_declaration(f, holder.unwrap_or(f.span), exported);
            }
            Declaration::VariableDeclaration(v) => self.variable_statement(v, holder.unwrap_or(v.span), exported),
            Declaration::ClassDeclaration(c) if c.id.is_some() => {
                let base = holder.unwrap_or(c.span);
                self.class_declaration(c, outer(base.start, base.end, &c.decorators), exported);
            }
            Declaration::TSInterfaceDeclaration(i) => {
                let m = self.members_of_signatures(&i.body.body);
                self.type_declaration("interface", &i.id.name, Some(m), holder.unwrap_or(i.span), exported);
            }
            Declaration::TSTypeAliasDeclaration(t) => {
                let m = match &t.type_annotation {
                    TSType::TSTypeLiteral(lit) => Some(self.members_of_signatures(&lit.members)),
                    _ => None,
                };
                self.type_declaration("type", &t.id.name, m, holder.unwrap_or(t.span), exported);
            }
            Declaration::TSEnumDeclaration(e) => self.type_declaration("enum", &e.id.name, None, holder.unwrap_or(e.span), exported),
            _ => return false,
        }
        true
    }

    fn handler_arg(&mut self, arg: Option<&Argument>, label: &str) -> HandlerRef {
        let Some(arg) = arg else { return HandlerRef::None };
        let Some(expr) = arg.as_expression() else { return HandlerRef::None };
        self.handler_expr(expr, label)
    }

    fn handler_expr(&mut self, expr: &Expression, label: &str) -> HandlerRef {
        match expr {
            Expression::Identifier(id) => HandlerRef::Ref { name: id.name.to_string() },
            Expression::StaticMemberExpression(m) if matches!(m.object, Expression::ThisExpression(_)) && self.cls.is_some() => {
                HandlerRef::Ref { name: format!("{}.{}", self.cls.as_deref().unwrap_or(""), m.property.name) }
            }
            Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_) => {
                let f = match expr {
                    Expression::ArrowFunctionExpression(a) => FnRef::Arrow(a),
                    Expression::FunctionExpression(f) => FnRef::Func(f),
                    _ => unreachable!(),
                };
                let qn = self.inline_name(label);
                let sym = ExtractedSymbol {
                    kind: "handler".into(),
                    name: label.into(),
                    qualified_name: qn.clone(),
                    start_line: self.start_line(f.span()),
                    end_line: self.end_line(f.span()),
                    exported: false,
                    doc: None,
                    doc_lines: None,
                    signature: Some(self.signature_of(f)),
                    syntax_hash: String::new(),
                    members: None,
                    readonly_members: None,
                    param_types: Some(self.param_types(f)),
                    decorators: None,
                };
                self.push_symbol(sym, f.span());
                let cls = self.cls.clone();
                self.walk_body_in(f, &qn, cls);
                HandlerRef::Inline { qualified_name: qn }
            }
            // e.g. handler wrapped in a call: asyncHandler(fn)
            Expression::CallExpression(call) => {
                if let Some(last) = call.arguments.last().and_then(|a| a.as_expression()) {
                    if matches!(last, Expression::Identifier(_) | Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_)) {
                        return self.handler_expr(last, label);
                    }
                }
                HandlerRef::None
            }
            _ => HandlerRef::None,
        }
    }

    fn receiver_name(expr: &Expression) -> Option<String> {
        match expr {
            Expression::Identifier(id) => Some(id.name.to_string()),
            Expression::StaticMemberExpression(m) => Some(m.property.name.to_string()), // this.bus / deps.bus
            Expression::PrivateFieldExpression(m) => Some(format!("#{}", m.field.name)),
            _ => None,
        }
    }

    /// Returns true when the call was consumed (its arguments must not be walked again).
    fn visit_call(&mut self, call: &CallExpression) -> bool {
        let line = self.start_line(call.span);
        let e_line = self.end_line(call.span);
        let scope = self.scope.clone();
        let args = &call.arguments;

        // fetch(url, init)
        if let Expression::Identifier(id) = &call.callee {
            if self.options.http_clients.contains(&id.name.as_str()) && !args.is_empty() {
                let mut method = Some("GET".to_string());
                match args.get(1) {
                    Some(Argument::ObjectExpression(obj)) => {
                        for p in obj.properties.iter() {
                            if let ObjectPropertyKind::ObjectProperty(p) = p {
                                if !p.shorthand && self.text(p.key.span()) == "method" {
                                    method = match self.eval_string(&p.value) {
                                        ValueRef::Literal { value, .. } => Some(value.to_uppercase()),
                                        _ => None,
                                    };
                                }
                            }
                        }
                    }
                    Some(_) => method = None,
                    None => {}
                }
                let url = self.eval_argument(&args[0]);
                self.facts.http_requests.push(ExtractedHttpRequest { from: scope, client: id.name.to_string(), method, url, line, end_line: e_line });
                return true;
            }
        }

        let member = match &call.callee {
            Expression::StaticMemberExpression(m) => Some((m.property.name.to_string(), &m.object)),
            Expression::PrivateFieldExpression(m) => Some((format!("#{}", m.field.name), &m.object)),
            _ => None,
        };
        if let Some((method, object)) = &member {
            let recv = Self::receiver_name(object);
            if let Some(recv) = recv {
                let is_http = HTTP_METHODS.contains(&method.as_str());
                // axios.get(url) / http.post(url)
                if self.options.http_client_objects.is_match(&recv) && is_http && method != "all" && !args.is_empty() {
                    let url = self.eval_argument(&args[0]);
                    self.facts.http_requests.push(ExtractedHttpRequest {
                        from: scope,
                        client: recv,
                        method: Some(method.to_uppercase()),
                        url,
                        line,
                        end_line: e_line,
                    });
                    return true;
                }
                // router.post("/path", ...handlers)
                if self.options.router_receivers.is_match(&recv) && is_http && args.len() >= 2 {
                    let path = self.eval_argument(&args[0]);
                    let label = format!("{} {}", method.to_uppercase(), if path.is_dynamic() { "?" } else { path.text() });
                    let handler = self.handler_arg(args.last(), &label);
                    self.facts.routes.push(ExtractedRoute {
                        from: scope,
                        receiver: recv,
                        method: method.to_uppercase(),
                        path,
                        handler,
                        line,
                        end_line: e_line,
                        adapter: "router".into(),
                    });
                    // Walk middleware args (not the handler again) for nested calls.
                    for a in &args[1..args.len() - 1] {
                        self.visit_argument(a);
                    }
                    return true;
                }
                // bus.publish("topic", payload)
                if self.options.event_receivers.is_match(&recv) && PUBLISH_METHODS.contains(&method.as_str()) && !args.is_empty() {
                    let topic = self.eval_argument(&args[0]);
                    self.facts.publishes.push(ExtractedPublish { from: scope, receiver: recv, topic, line, end_line: e_line });
                    for a in &args[1..] {
                        self.visit_argument(a);
                    }
                    return true;
                }
                // bus.subscribe("topic", handler)
                if self.options.event_receivers.is_match(&recv) && SUBSCRIBE_METHODS.contains(&method.as_str()) && !args.is_empty() {
                    let topic = self.eval_argument(&args[0]);
                    let label = format!("on {}", if topic.is_dynamic() { "?" } else { topic.text() });
                    let handler = self.handler_arg(args.get(1), &label);
                    self.facts.subscribes.push(ExtractedSubscribe { from: scope, receiver: recv, topic, handler, line, end_line: e_line });
                    return true;
                }
            }
        }

        // assert(cond, msg) / invariant(cond, msg)
        if let Expression::Identifier(id) = &call.callee {
            if (id.name == "assert" || id.name == "invariant") && !args.is_empty() {
                let cond = collapse(self.text(args[0].span()));
                let msg = args.get(1).map(|m| self.eval_argument(m));
                let reject_when = negate(&cond);
                let syntax_hash = hash!("assert", normalize_code(&reject_when));
                self.facts.guards.push(ExtractedGuard {
                    function: scope.clone(),
                    reject_when,
                    throws: collapse(self.text(call.span)),
                    message: msg.filter(|m| !m.is_dynamic()).map(|m| m.text().to_string()),
                    line,
                    end_line: e_line,
                    condition_line: line,
                    method: "assertion".into(),
                    syntax_hash,
                });
            }
        }

        // Plain code calls (for the static call graph).
        match &call.callee {
            Expression::Identifier(id) => self.facts.calls.push(ExtractedCall { from: scope, callee: CalleeRef::Id { name: id.name.to_string() }, line }),
            _ => {
                if let Some((method, object)) = member {
                    match object {
                        Expression::ThisExpression(_) => self.facts.calls.push(ExtractedCall { from: scope, callee: CalleeRef::This { name: method }, line }),
                        Expression::Identifier(o) => {
                            self.facts.calls.push(ExtractedCall { from: scope, callee: CalleeRef::Member { object: o.name.to_string(), name: method }, line })
                        }
                        _ => {}
                    }
                }
            }
        }
        false
    }

    fn visit_if(&mut self, stmt: &IfStatement) {
        if stmt.alternate.is_some() {
            return;
        }
        let thrown = match &stmt.consequent {
            Statement::ThrowStatement(t) => Some(t),
            Statement::BlockStatement(b) if b.body.len() == 1 => match &b.body[0] {
                Statement::ThrowStatement(t) => Some(t),
                _ => None,
            },
            _ => None,
        };
        let Some(thrown) = thrown else { return };
        let reject_when = collapse(self.text(stmt.test.span()));
        let ex = &thrown.argument;
        let first_arg = match ex {
            Expression::NewExpression(n) => n.arguments.first(),
            Expression::CallExpression(c) => c.arguments.first(),
            _ => None,
        };
        let message = first_arg.map(|a| self.eval_argument(a)).filter(|v| !v.is_dynamic()).map(|v| v.text().to_string());
        let throws_text = collapse(self.text(ex.span()));
        let syntax_hash = hash!("guard", normalize_code(&reject_when), normalize_code(&throws_text));
        self.facts.guards.push(ExtractedGuard {
            function: self.scope.clone(),
            reject_when,
            throws: throws_text,
            message,
            line: self.start_line(stmt.span),
            end_line: self.end_line(stmt.span),
            condition_line: self.start_line(stmt.test.span()),
            method: "guard-clause".into(),
            syntax_hash,
        });
    }

    fn module_export_name(n: &ModuleExportName) -> String {
        match n {
            ModuleExportName::IdentifierName(i) => i.name.to_string(),
            ModuleExportName::IdentifierReference(i) => i.name.to_string(),
            ModuleExportName::StringLiteral(s) => js(s.value),
        }
    }
}

fn js(s: oxc_str::JSStr) -> String {
    s.display().to_string()
}

fn cooked(q: &TemplateElement) -> String {
    q.value.cooked.map(js).unwrap_or_else(|| q.value.raw.to_string())
}

impl<'a, 's> Visit<'a> for Extractor<'s> {
    fn visit_statement(&mut self, stmt: &Statement<'a>) {
        match stmt {
            Statement::FunctionDeclaration(_)
            | Statement::VariableDeclaration(_)
            | Statement::ClassDeclaration(_)
            | Statement::TSInterfaceDeclaration(_)
            | Statement::TSTypeAliasDeclaration(_)
            | Statement::TSEnumDeclaration(_) => {
                let d = stmt.as_declaration().expect("declaration");
                if !self.declaration(d, None, false) {
                    walk::walk_statement(self, stmt);
                }
            }
            Statement::ImportDeclaration(imp) => {
                let from = js(imp.source.value);
                for s in imp.specifiers.iter().flatten() {
                    match s {
                        ImportDeclarationSpecifier::ImportDefaultSpecifier(d) => {
                            self.facts.imports.push(ExtractedImport { local: d.local.name.to_string(), imported: "default".into(), from: from.clone() })
                        }
                        ImportDeclarationSpecifier::ImportNamespaceSpecifier(n) => {
                            self.facts.imports.push(ExtractedImport { local: n.local.name.to_string(), imported: "*".into(), from: from.clone() })
                        }
                        ImportDeclarationSpecifier::ImportSpecifier(n) => self.facts.imports.push(ExtractedImport {
                            local: n.local.name.to_string(),
                            imported: Self::module_export_name(&n.imported),
                            from: from.clone(),
                        }),
                    }
                }
            }
            Statement::ExportAllDeclaration(e) => {
                self.facts.exports_from.push(ExportFrom { name: "*".into(), imported: "*".into(), from: js(e.source.value) });
            }
            Statement::ExportFromDeclaration(e) => {
                let from = js(e.source.value);
                for s in e.specifiers.iter() {
                    self.facts.exports_from.push(ExportFrom {
                        name: Self::module_export_name(&s.exported),
                        imported: Self::module_export_name(&s.local),
                        from: from.clone(),
                    });
                }
            }
            Statement::ExportDeclaration(e) => {
                if !self.declaration(&e.declaration, Some(e.span), true) {
                    walk::walk_statement(self, stmt);
                }
            }
            Statement::ExportDefaultDeclaration(e) => match &e.declaration {
                ExportDefaultDeclarationKind::FunctionDeclaration(f) if f.id.is_some() => self.function_declaration(f, e.span, true),
                ExportDefaultDeclarationKind::ClassDeclaration(c) if c.id.is_some() => {
                    self.class_declaration(c, outer(e.span.start, e.span.end, &c.decorators), true)
                }
                ExportDefaultDeclarationKind::TSInterfaceDeclaration(i) => {
                    let m = self.members_of_signatures(&i.body.body);
                    self.type_declaration("interface", &i.id.name, Some(m), e.span, true);
                }
                _ => walk::walk_statement(self, stmt),
            },
            Statement::IfStatement(i) => {
                self.visit_if(i);
                walk::walk_statement(self, stmt);
            }
            _ => walk::walk_statement(self, stmt),
        }
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if !self.visit_call(call) {
            walk::walk_call_expression(self, call);
        }
    }

    fn visit_new_expression(&mut self, n: &NewExpression<'a>) {
        if let Expression::Identifier(id) = &n.callee {
            let line = self.start_line(n.span);
            self.facts.calls.push(ExtractedCall { from: self.scope.clone(), callee: CalleeRef::Id { name: id.name.to_string() }, line });
        }
        walk::walk_new_expression(self, n);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jsdoc_text_matches_typescript() {
        assert_eq!(jsdoc_text("/** Order doc.\n * More. @param x thing */").as_deref(), Some("Order doc.\nMore."));
        assert_eq!(
            jsdoc_text("/**\n * Line one\n *   indented two\n *\n * after blank\n * @param x y\n * trailing\n */").as_deref(),
            Some("Line one\n  indented two\n\nafter blank")
        );
        assert_eq!(jsdoc_text("/**   spaced   */").as_deref(), Some("spaced"));
        assert_eq!(jsdoc_text("/**\n   no star line\n   another\n*/").as_deref(), Some("no star line\nanother"));
        assert_eq!(jsdoc_text("/** see {@link Foo} and {@link Bar baz} */").as_deref(), Some("see {@link Foo} and {@link Bar baz}"));
        assert_eq!(jsdoc_text("/** @deprecated only tag */"), None);
    }

    #[test]
    fn negate_conditions() {
        assert_eq!(negate("!(a && b)"), "a && b");
        assert_eq!(negate("!order.ok"), "order.ok");
        assert_eq!(negate("order.ok"), "!order.ok");
        assert_eq!(negate("a > 1"), "!(a > 1)");
    }

    #[test]
    fn join_paths() {
        assert_eq!(join_path("/orders/", "confirm"), "/orders/confirm");
        assert_eq!(join_path("", ""), "/");
    }
}
