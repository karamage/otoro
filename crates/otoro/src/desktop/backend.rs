//! The desktop window's backend: the same local server the CLI runs, started in-process.

use otoro_core::demo::create_demo;
use otoro_core::workspace::Workspace;
use otoro_server::{start, ServeOptions, Server};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::time::Duration;
use tokio::runtime::Handle;

#[derive(Debug, Clone)]
pub enum LaunchTarget {
    Workspace { dir: PathBuf, create: bool },
    Demo { dir: PathBuf, reset: bool },
}

#[derive(Debug, Clone)]
pub struct ReadyInfo {
    pub url: String,
    pub workspace: String,
    pub name: String,
}

pub struct Backend {
    pub info: ReadyInfo,
    server: Option<Server>,
    rt: Handle,
}

impl Backend {
    /// Stop serving; the workspace closes once its last request ends.
    pub fn stop(&mut self) {
        if let Some(server) = self.server.take() {
            self.rt.spawn(server.close());
        }
    }
}

impl Drop for Backend {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Open (or create) the workspace and serve it on a free localhost port.
pub fn start_backend(target: &LaunchTarget, rt: &Handle) -> Result<Backend, String> {
    let ws = match target {
        LaunchTarget::Workspace { dir, create } => Workspace::open(&dir.to_string_lossy(), *create),
        LaunchTarget::Demo { dir, reset } => create_demo(dir, *reset, None, &mut |_| {}),
    }
    .map_err(|e| e.message)?;
    let name = ws.info().map_err(|e| e.message)?.name;
    let workspace = ws.dir.clone();
    let server = rt
        .block_on(start(ws, ServeOptions { port: 0, quiet: true, web_root: std::env::var_os("OTORO_WEB_ROOT").map(PathBuf::from), ..Default::default() }))
        .map_err(|e| format!("Failed to start the local server: {e}"))?;
    Ok(Backend { info: ReadyInfo { url: server.url.clone(), workspace, name }, server: Some(server), rt: rt.clone() })
}

/// Download a file from the local server with plain HTTP/1.0 (no chunked encoding, no client crate).
pub fn fetch_local_bytes(base_url: &str, path: &str) -> Result<Vec<u8>, String> {
    let authority = base_url.trim_start_matches("http://").split('/').next().ok_or_else(|| "Invalid backend URL".to_string())?;
    let mut stream = TcpStream::connect(authority).map_err(|e| format!("Failed to connect to {authority}: {e}"))?;
    stream.set_read_timeout(Some(Duration::from_secs(30))).ok();
    let req = format!("GET {path} HTTP/1.0\r\nHost: {authority}\r\nConnection: close\r\n\r\n");
    stream.write_all(req.as_bytes()).map_err(|e| format!("Failed to write request: {e}"))?;
    let mut response = Vec::new();
    stream.read_to_end(&mut response).map_err(|e| format!("Failed to read response: {e}"))?;
    let sep = response.windows(4).position(|w| w == b"\r\n\r\n").ok_or_else(|| "Malformed HTTP response".to_string())?;
    let header = String::from_utf8_lossy(&response[..sep]);
    if !header.lines().next().map(|l| l.contains(" 200 ")).unwrap_or(false) {
        return Err(format!("Server returned error: {}", header.lines().next().unwrap_or("")));
    }
    Ok(response[sep + 4..].to_vec())
}
