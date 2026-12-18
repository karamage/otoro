//! The local server answers on localhost, refuses foreign Host headers and unmarked writes.

use otoro_core::workspace::Workspace;
use otoro_server::{start, ServeOptions};
use std::io::{Read, Write};
use std::net::TcpStream;

fn request(port: u16, raw: &str) -> (u16, String) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.write_all(raw.as_bytes()).unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).unwrap();
    let status = out.split(' ').nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    let body = out.split_once("\r\n\r\n").map(|(_, b)| b.to_string()).unwrap_or_default();
    (status, body)
}

fn get(port: u16, path: &str, host: &str) -> (u16, String) {
    request(port, &format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n"))
}

fn post(port: u16, path: &str, body: &str, marked: bool) -> (u16, String) {
    let extra = if marked { "X-Otoro: 1\r\n" } else { "" };
    request(
        port,
        &format!(
            "POST {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        ),
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn local_server_guards() {
    let dir = tempfile::tempdir().unwrap();
    let ws = Workspace::open(&dir.path().join("ws").to_string_lossy(), true).unwrap();
    let server = start(ws, ServeOptions { port: 0, quiet: true, ..Default::default() }).await.unwrap();
    let port = server.port;
    let checks = tokio::task::spawn_blocking(move || {
        let (status, body) = get(port, "/api/info", &format!("127.0.0.1:{port}"));
        assert_eq!(status, 200);
        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v["schemaVersion"], 1);

        // DNS rebinding
        assert_eq!(get(port, "/api/info", "evil.example:80").0, 403);

        // CSRF
        assert_eq!(post(port, "/api/concepts", r#"{"name":"x","kind":"Context"}"#, false).0, 403);
        let (status, body) = post(port, "/api/concepts", r#"{"name":"受注","kind":"Context"}"#, true);
        assert_eq!(status, 200, "{body}");

        // errors carry a code
        let (status, body) = get(port, "/api/concepts/nope", &format!("localhost:{port}"));
        assert_eq!(status, 404);
        assert!(body.contains("concept-not-found"));
    })
    .await;
    server.close().await;
    checks.unwrap();
}
