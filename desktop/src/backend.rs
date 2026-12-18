use serde::Deserialize;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use crate::workspace::home_dir;

#[derive(Debug, Clone)]
pub enum LaunchTarget {
    Workspace { dir: PathBuf, create: bool },
    Demo { dir: PathBuf, reset: bool },
}

#[derive(Debug, Clone, Deserialize)]
pub struct ReadyInfo {
    pub url: String,
    pub workspace: String,
    pub name: String,
}

pub struct BackendProcess {
    child: Child,
    pub info: ReadyInfo,
}

impl BackendProcess {
    pub fn stop(&mut self) {
        #[cfg(unix)]
        unsafe {
            let pid = self.child.id() as libc_pid_t;
            if pid > 0 {
                kill(pid, SIGTERM);
            }
        }
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if let Ok(Some(_)) = self.child.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(40));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for BackendProcess {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(unix)]
#[allow(non_camel_case_types)]
type libc_pid_t = i32;
#[cfg(unix)]
const SIGTERM: i32 = 15;
#[cfg(unix)]
extern "C" {
    fn kill(pid: libc_pid_t, sig: i32) -> i32;
}

pub fn enriched_path() -> String {
    let mut parts: Vec<String> = Vec::new();
    for p in [
        "/opt/homebrew/bin",
        "/usr/local/bin",
        "/usr/bin",
        "/bin",
        "/usr/sbin",
        "/sbin",
    ] {
        parts.push(p.to_string());
    }
    if let Ok(existing) = std::env::var("PATH") {
        for p in existing.split(':') {
            if !p.is_empty() && !parts.iter().any(|x| x == p) {
                parts.push(p.to_string());
            }
        }
    }
    parts.join(":")
}

fn parse_node_version(raw: &str) -> Option<(u32, u32)> {
    let trimmed = raw.trim().trim_start_matches('v');
    let mut it = trimmed.split('.');
    let major = it.next()?.parse::<u32>().ok()?;
    let minor = it.next()?.parse::<u32>().ok()?;
    Some((major, minor))
}

fn check_node_candidate(path: &Path) -> Option<(PathBuf, String, bool)> {
    if !path.is_file() {
        return None;
    }
    let out = Command::new(path).arg("-v").output().ok()?;
    if !out.status.success() {
        return None;
    }
    let ver = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let ok = parse_node_version(&ver)
        .map(|(maj, min)| maj > 22 || (maj == 22 && min >= 13))
        .unwrap_or(false);
    Some((path.to_path_buf(), ver, ok))
}

fn app_resources_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    // Otoro.app/Contents/MacOS/otoro-desktop -> Otoro.app/Contents/Resources
    let macos_dir = exe.parent()?;
    let contents_dir = macos_dir.parent()?;
    let resources = contents_dir.join("Resources");
    if resources.is_dir() {
        Some(resources)
    } else {
        None
    }
}

pub fn find_node() -> Result<(PathBuf, String), String> {
    let mut candidates: Vec<PathBuf> = Vec::new();

    if let Ok(custom) = std::env::var("OTORO_NODE") {
        if !custom.is_empty() {
            candidates.push(PathBuf::from(custom));
        }
    }

    if let Some(res) = app_resources_dir() {
        candidates.push(res.join("bin").join("node"));
    }

    for p in [
        "/opt/homebrew/bin/node",
        "/usr/local/bin/node",
        "/opt/homebrew/opt/node/bin/node",
        "/opt/homebrew/opt/node@24/bin/node",
        "/opt/homebrew/opt/node@22/bin/node",
    ] {
        candidates.push(PathBuf::from(p));
    }

    let home = home_dir();
    for rel in [
        ".nodebrew/current/bin/node",
        ".volta/bin/node",
        ".asdf/shims/node",
        ".local/share/mise/shims/node",
        ".fnm/current/bin/node",
    ] {
        candidates.push(home.join(rel));
    }

    // Check nvm versions newest-first.
    let nvm_dir = home.join(".nvm").join("versions").join("node");
    if let Ok(entries) = fs::read_dir(&nvm_dir) {
        let mut versions: Vec<(u32, u32, PathBuf)> = entries
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().to_string();
                let (maj, min) = parse_node_version(&name)?;
                Some((maj, min, e.path().join("bin").join("node")))
            })
            .collect();
        versions.sort_by(|a, b| (b.0, b.1).cmp(&(a.0, a.1)));
        for (_, _, p) in versions {
            candidates.push(p);
        }
    }

    if let Ok(path_env) = std::env::var("PATH") {
        for dir in path_env.split(':') {
            if !dir.is_empty() {
                candidates.push(PathBuf::from(dir).join("node"));
            }
        }
    }

    // Login shell lookup as last resort (Finder apps have minimal PATH).
    if let Ok(out) = Command::new("/bin/zsh")
        .args(["-lc", "command -v node"])
        .output()
    {
        if out.status.success() {
            let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !s.is_empty() {
                candidates.push(PathBuf::from(s));
            }
        }
    }

    let mut found_too_old: Option<String> = None;
    let mut seen = std::collections::HashSet::new();
    for cand in candidates {
        if !seen.insert(cand.clone()) {
            continue;
        }
        if let Some((path, ver, ok)) = check_node_candidate(&cand) {
            if ok {
                return Ok((path, ver));
            }
            if found_too_old.is_none() {
                found_too_old = Some(format!("{} ({})", ver, path.display()));
            }
        }
    }

    match found_too_old {
        Some(old) => Err(format!(
            "Node.js 22.13 以上が必要です（検出: {old}）。/ Node.js 22.13 or newer is required (found {old})."
        )),
        None => Err(
            "Node.js 22.13 以上が見つかりませんでした。Homebrew (`brew install node`) または nodejs.org からインストールしてください。/ Node.js 22.13 or newer was not found. Install it via Homebrew (`brew install node`) or nodejs.org."
                .to_string(),
        ),
    }
}

pub fn find_otoro_entry() -> Result<PathBuf, String> {
    if let Ok(custom) = std::env::var("OTORO_ENTRY") {
        let p = PathBuf::from(custom);
        if p.is_file() {
            return Ok(p);
        }
    }

    if let Some(res) = app_resources_dir() {
        let bundled = res.join("app").join("bin").join("otoro.js");
        if bundled.is_file() {
            return Ok(bundled);
        }
    }

    // Dev fallback: walk up from executable and from current_dir looking for bin/otoro.js
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Ok(cwd) = std::env::current_dir() {
        roots.push(cwd);
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(p) = exe.parent() {
            roots.push(p.to_path_buf());
        }
    }

    for start in roots {
        let mut cur = Some(start.as_path());
        while let Some(dir) = cur {
            let candidate = dir.join("bin").join("otoro.js");
            if candidate.is_file() {
                return Ok(candidate);
            }
            cur = dir.parent();
        }
    }

    Err("Otoro のバックエンド (bin/otoro.js) が見つかりませんでした。/ Could not locate Otoro backend (bin/otoro.js).".to_string())
}

pub fn start_backend(target: &LaunchTarget) -> Result<BackendProcess, String> {
    let (node, _ver) = find_node()?;
    let entry = find_otoro_entry()?;

    let mut cmd = Command::new(&node);
    cmd.arg(&entry)
        .env("OTORO_DESKTOP", "1")
        .env("NO_COLOR", "1")
        .env("PATH", enriched_path())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    if let Some(app_root) = entry.parent().and_then(|p| p.parent()) {
        cmd.current_dir(app_root);
    }

    match target {
        LaunchTarget::Workspace { dir, create } => {
            cmd.arg("--workspace")
                .arg(dir)
                .arg("serve")
                .arg("--port")
                .arg("0")
                .arg("--no-open");
            if *create {
                cmd.arg("--create");
            }
        }
        LaunchTarget::Demo { dir, reset } => {
            cmd.arg("demo")
                .arg("--dir")
                .arg(dir)
                .arg("--port")
                .arg("0")
                .arg("--no-open");
            if *reset {
                cmd.arg("--reset");
            }
        }
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to start Node backend: {e}"))?;

    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "Failed to capture backend stdout".to_string())?;
    let stderr = child.stderr.take();

    let stderr_buf = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    if let Some(err_stream) = stderr {
        let buf = stderr_buf.clone();
        std::thread::spawn(move || {
            let reader = BufReader::new(err_stream);
            for line in reader.lines().map_while(Result::ok) {
                if let Ok(mut guard) = buf.lock() {
                    if guard.len() < 4096 {
                        guard.push_str(&line);
                        guard.push('\n');
                    }
                }
            }
        });
    }

    let (tx, rx) = std::sync::mpsc::channel::<Result<ReadyInfo, String>>();
    std::thread::spawn(move || {
        let reader = BufReader::new(stdout);
        let mut ready_sent = false;
        for line in reader.lines().map_while(Result::ok) {
            if !ready_sent {
                if let Some(json_str) = line.strip_prefix("OTORO_READY=") {
                    match serde_json::from_str::<ReadyInfo>(json_str) {
                        Ok(info) => {
                            let _ = tx.send(Ok(info));
                            ready_sent = true;
                        }
                        Err(e) => {
                            let _ = tx.send(Err(format!("Invalid OTORO_READY payload: {e}")));
                            ready_sent = true;
                        }
                    }
                }
            }
        }
        if !ready_sent {
            let _ = tx.send(Err("Backend exited before reporting ready".to_string()));
        }
    });

    match rx.recv_timeout(Duration::from_secs(60)) {
        Ok(Ok(info)) => Ok(BackendProcess { child, info }),
        Ok(Err(msg)) => {
            let _ = child.kill();
            let _ = child.wait();
            let err_out = stderr_buf
                .lock()
                .map(|g| g.trim().to_string())
                .unwrap_or_default();
            if err_out.is_empty() {
                Err(msg)
            } else {
                Err(format!("{msg}\n\n{err_out}"))
            }
        }
        Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
            Err("Backend startup timed out after 60s".to_string())
        }
    }
}

/// Download a file from the local HTTP backend using raw HTTP/1.0 over TCP
/// (avoids chunked encoding and requires zero external HTTP client crates).
pub fn fetch_local_bytes(base_url: &str, path: &str) -> Result<Vec<u8>, String> {
    let authority = base_url
        .trim_start_matches("http://")
        .trim_start_matches("https://")
        .split('/')
        .next()
        .ok_or_else(|| "Invalid backend URL".to_string())?;

    let mut stream =
        TcpStream::connect(authority).map_err(|e| format!("Failed to connect to {authority}: {e}"))?;
    stream
        .set_read_timeout(Some(Duration::from_secs(30)))
        .ok();

    let req = format!(
        "GET {path} HTTP/1.0\r\nHost: {authority}\r\nConnection: close\r\n\r\n"
    );
    stream
        .write_all(req.as_bytes())
        .map_err(|e| format!("Failed to write request: {e}"))?;

    let mut response = Vec::new();
    stream
        .read_to_end(&mut response)
        .map_err(|e| format!("Failed to read response: {e}"))?;

    let sep = response
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| "Malformed HTTP response".to_string())?;
    let header = String::from_utf8_lossy(&response[..sep]);
    let status_ok = header
        .lines()
        .next()
        .map(|l| l.contains(" 200 "))
        .unwrap_or(false);
    if !status_ok {
        return Err(format!("Server returned error: {}", header.lines().next().unwrap_or("")));
    }
    Ok(response[sep + 4..].to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_node_versions() {
        assert_eq!(parse_node_version("v22.13.0\n"), Some((22, 13)));
        assert_eq!(parse_node_version("v23.6.0"), Some((23, 6)));
        assert_eq!(parse_node_version("24.0.1"), Some((24, 0)));
        assert_eq!(parse_node_version("bad"), None);
    }

    #[test]
    fn enriches_path_with_homebrew() {
        let p = enriched_path();
        assert!(p.contains("/opt/homebrew/bin"));
        assert!(p.contains("/usr/local/bin"));
    }
}

