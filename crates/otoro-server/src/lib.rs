//! Local HTTP server for the IDE. Binds to 127.0.0.1 by default, rejects foreign Host
//! headers (DNS rebinding) and requires a custom header on every mutating request (CSRF),
//! so a web page you visit cannot drive your workspace.
//!
//! Requests run on blocking threads against one SQLite connection. An analysis runs on a
//! second connection to the same workspace, so the IDE stays responsive while it works.

mod routes;
mod web;

pub(crate) use routes::percent_decode as routes_decode;

use axum::body::{Body, Bytes};
use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Router;
use otoro_core::search::SearchIndex;
use otoro_core::util::OtoroError;
use otoro_core::workspace::{AnalysisProgress, AnalysisResult, Workspace, WorkspaceEvent};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
use std::convert::Infallible;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, RwLock};
use std::time::Duration;
use tokio::sync::broadcast;

pub const DEFAULT_PORT: u16 = 4649;

#[derive(Debug, Clone)]
pub struct ServeOptions {
    pub port: u16,
    pub host: String,
    /// Serve the UI from this folder instead of the copy embedded in the binary.
    pub web_root: Option<PathBuf>,
    pub quiet: bool,
}

impl Default for ServeOptions {
    fn default() -> Self {
        ServeOptions { port: DEFAULT_PORT, host: "127.0.0.1".into(), web_root: None, quiet: false }
    }
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AnalysisState {
    pub running: bool,
    pub progress: BTreeMap<String, AnalysisProgress>,
    pub results: Vec<AnalysisResult>,
    pub started_at: Option<String>,
}

pub(crate) struct App {
    ws: Mutex<Workspace>,
    search: Mutex<SearchIndex>,
    analysis: Arc<Mutex<AnalysisState>>,
    events: broadcast::Sender<String>,
    web_root: Option<PathBuf>,
    local_only: bool,
    allowed_hosts: RwLock<HashSet<String>>,
}

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub(crate) fn sse(event: &str, data: &Value) -> String {
    format!("event: {event}\ndata: {data}\n\n")
}

impl App {
    pub(crate) fn broadcast(&self, event: &str, data: Value) {
        let _ = self.events.send(sse(event, &data));
    }

    pub(crate) fn ws(&self) -> MutexGuard<'_, Workspace> {
        lock(&self.ws)
    }

    pub(crate) fn search(&self) -> MutexGuard<'_, SearchIndex> {
        lock(&self.search)
    }

    /// Start an analysis on its own connection and thread; progress is streamed to every client.
    pub(crate) fn start_analysis(self: &Arc<Self>, repo_ids: Vec<String>, full: bool) -> Result<(), OtoroError> {
        {
            let mut a = lock(&self.analysis);
            if a.running {
                return Err(OtoroError::new("busy", "解析中です / an analysis is already running"));
            }
            a.running = true;
            a.progress.clear();
            a.started_at = Some(otoro_core::util::now_iso());
        }
        let worker = match self.ws().connect_again() {
            Ok(w) => w,
            Err(e) => {
                lock(&self.analysis).running = false;
                return Err(e);
            }
        };
        self.broadcast("analysis", json!({ "running": true }));
        let app = self.clone();
        std::thread::spawn(move || {
            let results = match worker.analyze(&repo_ids, full, &mut |_| {}) {
                Ok(r) => r,
                Err(e) => vec![AnalysisResult {
                    repo_id: String::new(),
                    repo_name: String::new(),
                    ok: false,
                    status: "failed".into(),
                    commit: None,
                    snapshot_id: None,
                    stats: None,
                    reconcile: None,
                    errors: vec![otoro_core::workspace::AnalysisError { path: String::new(), line: None, column: None, message: e.message }],
                    duration_ms: 0,
                }],
            };
            let results_json = serde_json::to_value(&results).unwrap_or(Value::Null);
            {
                let mut a = lock(&app.analysis);
                a.results = results;
                a.running = false;
            }
            app.broadcast("analysis", json!({ "running": false, "results": results_json }));
        });
        Ok(())
    }
}

/// A running server.
pub struct Server {
    pub url: String,
    pub port: u16,
    shutdown: Option<tokio::sync::oneshot::Sender<()>>,
    task: tokio::task::JoinHandle<()>,
}

impl Server {
    /// Stop accepting connections and wait for the server task to end.
    pub async fn close(mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
        let _ = self.task.await;
    }

    /// Run until the process ends.
    pub async fn wait(self) {
        let _ = self.task.await;
    }
}

/// Bind and start serving `ws`. Must be called inside a Tokio runtime.
pub async fn start(ws: Workspace, opts: ServeOptions) -> std::io::Result<Server> {
    let (events, _) = broadcast::channel::<String>(256);
    let analysis = Arc::new(Mutex::new(AnalysisState::default()));
    {
        let events = events.clone();
        let analysis = analysis.clone();
        ws.subscribe(Box::new(move |e: &WorkspaceEvent| match e {
            WorkspaceEvent::Progress { progress } => {
                lock(&analysis).progress.insert(progress.repo_id.clone(), progress.clone());
                let _ = events.send(sse("progress", &serde_json::to_value(progress).unwrap_or(Value::Null)));
            }
            WorkspaceEvent::Changed { what, version } => {
                let _ = events.send(sse("changed", &json!({ "what": what, "version": version })));
            }
        }));
    }
    let local_only = opts.host == "127.0.0.1" || opts.host == "localhost";
    let listener = tokio::net::TcpListener::bind((opts.host.as_str(), opts.port)).await?;
    let port = listener.local_addr()?.port();
    let mut hosts: HashSet<String> = ["localhost", "127.0.0.1"].iter().map(|s| s.to_string()).collect();
    for p in [opts.port, port] {
        hosts.insert(format!("localhost:{p}"));
        hosts.insert(format!("127.0.0.1:{p}"));
        hosts.insert(format!("[::1]:{p}"));
    }
    let app = Arc::new(App {
        ws: Mutex::new(ws),
        search: Mutex::new(SearchIndex::default()),
        analysis,
        events,
        web_root: opts.web_root.clone(),
        local_only,
        allowed_hosts: RwLock::new(hosts),
    });
    let router = Router::new().fallback(handle).with_state(app);
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let task = tokio::spawn(async move {
        let _ = axum::serve(listener, router)
            .with_graceful_shutdown(async move {
                let _ = rx.await;
            })
            .await;
    });
    let shown = if opts.host == "0.0.0.0" { "localhost".to_string() } else { opts.host.clone() };
    Ok(Server { url: format!("http://{shown}:{port}"), port, shutdown: Some(tx), task })
}

/// Start the server on a background thread with its own runtime; returns its URL.
/// Used by the desktop app, which owns the main thread for its event loop.
pub fn start_in_background(ws: Workspace, opts: ServeOptions) -> std::io::Result<String> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new().name("otoro-server".into()).spawn(move || {
        let rt = match tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build() {
            Ok(rt) => rt,
            Err(e) => {
                let _ = tx.send(Err(e));
                return;
            }
        };
        rt.block_on(async move {
            match start(ws, opts).await {
                Ok(server) => {
                    let _ = tx.send(Ok(server.url.clone()));
                    server.wait().await;
                }
                Err(e) => {
                    let _ = tx.send(Err(e));
                }
            }
        });
    })?;
    rx.recv().map_err(|e| std::io::Error::other(e.to_string()))?
}

fn json_response(status: StatusCode, v: &Value) -> Response {
    let mut res = (status, v.to_string()).into_response();
    res.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json; charset=utf-8"));
    res
}

pub(crate) fn error_response(err: &OtoroError) -> Response {
    let status = match err.code.as_str() {
        "revision-conflict" | "busy" => StatusCode::CONFLICT,
        "db-error" | "io-error" | "internal" => StatusCode::INTERNAL_SERVER_ERROR,
        c if c.ends_with("not-found") => StatusCode::NOT_FOUND,
        _ => StatusCode::BAD_REQUEST,
    };
    let mut e = json!({ "code": err.code, "message": err.message });
    if let Some(d) = &err.details {
        e["details"] = d.clone();
    }
    json_response(status, &json!({ "error": e }))
}

async fn handle(State(app): State<Arc<App>>, req: Request) -> Response {
    let headers = req.headers().clone();
    if app.local_only {
        let host = headers.get(header::HOST).and_then(|h| h.to_str().ok()).unwrap_or("");
        let allowed = app.allowed_hosts.read().map(|h| h.contains(host)).unwrap_or(false);
        if !allowed {
            return (StatusCode::FORBIDDEN, "Forbidden host").into_response();
        }
    }
    let method = req.method().clone();
    let path = req.uri().path().to_string();
    let query = req.uri().query().unwrap_or("").to_string();
    if path == "/api/events" {
        return events(app);
    }
    if let Some(rest) = path.strip_prefix("/api/") {
        if method != Method::GET && headers.get("x-otoro").and_then(|h| h.to_str().ok()) != Some("1") {
            return json_response(StatusCode::FORBIDDEN, &json!({ "error": { "code": "csrf", "message": "Missing X-Otoro header" } }));
        }
        let body = match axum::body::to_bytes(req.into_body(), 5 * 1024 * 1024).await {
            Ok(b) => b,
            Err(_) => return error_response(&OtoroError::new("too-large", "Request body too large")),
        };
        let rest = rest.to_string();
        let app2 = app.clone();
        let out = tokio::task::spawn_blocking(move || {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| routes::dispatch(&app2, &method, &rest, &query, &body, &headers)))
        })
        .await;
        return match out {
            Ok(Ok(Ok(reply))) => reply,
            Ok(Ok(Err(e))) => error_response(&e),
            _ => error_response(&OtoroError::new("internal", "Internal error")),
        };
    }
    web::serve_static(app.web_root.as_deref(), &path)
}

fn events(app: Arc<App>) -> Response {
    let hello = {
        let version = app.ws().data_version();
        let running = lock(&app.analysis).running;
        sse("hello", &json!({ "version": version, "analysis": { "running": running } }))
    };
    let rx = app.events.subscribe();
    let mut ping = tokio::time::interval(Duration::from_secs(20));
    ping.reset();
    let stream = futures_util::stream::unfold((Some(hello), rx, ping), |(first, mut rx, mut ping)| async move {
        if let Some(h) = first {
            return Some((Ok::<Bytes, Infallible>(Bytes::from(h)), (None, rx, ping)));
        }
        loop {
            tokio::select! {
                msg = rx.recv() => match msg {
                    Ok(m) => return Some((Ok(Bytes::from(m)), (None, rx, ping))),
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => return None,
                },
                _ = ping.tick() => return Some((Ok(Bytes::from_static(b": ping\n\n")), (None, rx, ping))),
            }
        }
    });
    let mut res = Response::new(Body::from_stream(stream));
    let h: &mut HeaderMap = res.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/event-stream"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    h.insert(header::CONNECTION, HeaderValue::from_static("keep-alive"));
    res
}
