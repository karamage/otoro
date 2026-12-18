//! The web UI: embedded in the binary at build time, or read from a folder during development.

use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use std::borrow::Cow;
use std::path::{Component, Path};

#[derive(rust_embed::Embed)]
#[folder = "../../dist/web"]
#[allow_missing = true]
struct Assets;

const NOT_BUILT: &str = "<!doctype html><meta charset=\"utf-8\"><title>Otoro</title><body style=\"font-family:system-ui;padding:2rem\"><h1>大トロ API is running</h1><p>The web UI is not built. Run <code>npm run build</code> and rebuild the binary, or use <code>npm run dev</code>.</p></body>";

fn mime(path: &str) -> &'static str {
    let ext = path.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
    match ext {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "ico" => "image/x-icon",
        "json" => "application/json",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        _ => "application/octet-stream",
    }
}

fn load(root: Option<&Path>, rel: &str) -> Option<Cow<'static, [u8]>> {
    match root {
        Some(r) => {
            let p = r.join(rel);
            if p.is_file() {
                std::fs::read(p).ok().map(Cow::Owned)
            } else {
                None
            }
        }
        None => Assets::get(rel).map(|f| f.data),
    }
}

pub(crate) fn serve_static(root: Option<&Path>, pathname: &str) -> Response {
    let decoded = crate::routes_decode(pathname);
    // Refuse anything that tries to leave the web root.
    if Path::new(&decoded).components().any(|c| matches!(c, Component::ParentDir)) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let mut rel = decoded.trim_start_matches('/').to_string();
    let mut data = if rel.is_empty() { None } else { load(root, &rel) };
    if data.is_none() {
        rel = "index.html".into();
        data = load(root, &rel);
    }
    let Some(data) = data else {
        let mut res = (StatusCode::OK, NOT_BUILT).into_response();
        res.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("text/html; charset=utf-8"));
        return res;
    };
    let immutable = rel.starts_with("assets/");
    let mut res = (StatusCode::OK, data.into_owned()).into_response();
    let h = res.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(mime(&rel)));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static(if immutable { "public, max-age=31536000, immutable" } else { "no-cache" }));
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self'; font-src 'self' data:"),
    );
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    res
}
