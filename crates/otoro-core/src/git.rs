//! Read-only Git access: everything is read from Git objects at a pinned
//! commit. Otoro never checks out, pulls, writes to the work tree or runs hooks.

use crate::util::{OtoroError, Result};
use regex::Regex;
use serde_json::json;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::LazyLock;

/// Config overrides that stop a repository's own config from executing programs.
const SAFE_CONFIG: [&str; 6] = ["-c", "core.fsmonitor=false", "-c", "core.hooksPath=/dev/null", "-c", "protocol.allow=never"];

fn command(cwd: &str) -> Command {
    let mut c = Command::new("git");
    c.args(SAFE_CONFIG).arg("-C").arg(cwd);
    c.env("GIT_OPTIONAL_LOCKS", "0").env("GIT_TERMINAL_PROMPT", "0").env("LC_ALL", "C");
    if let Some(p) = enriched_path() {
        c.env("PATH", p);
    }
    c
}

/// GUI apps start with a minimal PATH; make sure Homebrew and system git are reachable.
fn enriched_path() -> Option<String> {
    let existing = std::env::var("PATH").unwrap_or_default();
    let mut parts: Vec<&str> = existing.split(':').filter(|p| !p.is_empty()).collect();
    for p in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"] {
        if !parts.contains(&p) {
            parts.push(p);
        }
    }
    Some(parts.join(":"))
}

fn git_bytes(cwd: &str, args: &[&str]) -> Result<Vec<u8>> {
    let out = command(cwd)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| OtoroError::with("git-failed", format!("git could not be started: {e}"), json!({ "args": args })))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let msg = if stderr.is_empty() { format!("git exited with {}", out.status) } else { stderr };
        return Err(OtoroError::with("git-failed", msg, json!({ "args": args })));
    }
    Ok(out.stdout)
}

fn git(cwd: &str, args: &[&str]) -> Result<String> {
    Ok(String::from_utf8_lossy(&git_bytes(cwd, args)?).into_owned())
}

#[derive(Debug, Clone)]
pub struct RepoProbe {
    pub root: String,
    pub real_root: String,
    pub branch: Option<String>,
    pub head: Option<String>,
}

pub fn probe_repository(path: &str) -> Result<RepoProbe> {
    if !Path::new(path).exists() {
        return Err(OtoroError::new("repo-not-found", format!("Path does not exist: {path}")));
    }
    let root = git(path, &["rev-parse", "--show-toplevel"])
        .map_err(|_| OtoroError::new("not-a-git-repo", format!("Not a Git repository: {path}")))?
        .trim()
        .to_string();
    let real_root = std::fs::canonicalize(&root)?.to_string_lossy().into_owned();
    let branch = git(&root, &["symbolic-ref", "--quiet", "--short", "HEAD"]).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let head = git(&root, &["rev-parse", "--verify", "HEAD^{commit}"]).ok().map(|s| s.trim().to_string());
    Ok(RepoProbe { root, real_root, branch, head })
}

pub fn resolve_commit(repo_path: &str, r#ref: &str) -> Result<String> {
    let spec = format!("{}^{{commit}}", r#ref);
    git(repo_path, &["rev-parse", "--verify", "--end-of-options", &spec])
        .map(|s| s.trim().to_string())
        .map_err(|e| OtoroError::with("ref-not-found", format!("Cannot resolve \"{}\" in {repo_path}", r#ref), json!({ "cause": e.message })))
}

pub fn has_commit(repo_path: &str, sha: &str) -> bool {
    git(repo_path, &["cat-file", "-e", &format!("{sha}^{{commit}}")]).is_ok()
}

#[derive(Debug, Clone)]
pub struct TreeEntry {
    pub mode: String,
    pub kind: String,
    pub sha: String,
    pub size: u64,
    pub path: String,
}

static SPACES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());

pub fn list_tree(repo_path: &str, commit: &str) -> Result<Vec<TreeEntry>> {
    let out = git_bytes(repo_path, &["ls-tree", "-r", "-z", "--long", "--full-tree", commit])?;
    let mut entries = Vec::new();
    for rec in out.split(|b| *b == 0) {
        if rec.is_empty() {
            continue;
        }
        let rec = String::from_utf8_lossy(rec);
        let Some(tab) = rec.find('\t') else { continue };
        let head: Vec<&str> = SPACES.split(rec[..tab].trim()).collect();
        if head.len() < 4 {
            continue;
        }
        entries.push(TreeEntry {
            mode: head[0].to_string(),
            kind: head[1].to_string(),
            sha: head[2].to_string(),
            size: if head[3] == "-" { 0 } else { head[3].parse().unwrap_or(0) },
            path: rec[tab + 1..].to_string(),
        });
    }
    Ok(entries)
}

fn aborted() -> OtoroError {
    OtoroError::new("aborted", "Analysis was cancelled")
}

/// Stream many blobs through a single `git cat-file --batch` process.
pub fn read_blobs(repo_path: &str, shas: &[String], mut on_blob: impl FnMut(&str, Vec<u8>), cancel: &AtomicBool) -> Result<()> {
    if shas.is_empty() {
        return Ok(());
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(aborted());
    }
    let mut child = command(repo_path)
        .args(["cat-file", "--batch"])
        .env_remove("LC_ALL")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| OtoroError::new("git-failed", format!("git could not be started: {e}")))?;
    let mut stdin = child.stdin.take().expect("stdin");
    let input = shas.join("\n") + "\n";
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(input.as_bytes());
    });
    let mut stderr_pipe = child.stderr.take().expect("stderr");
    let stderr_reader = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = stderr_pipe.read_to_string(&mut s);
        s
    });
    let mut reader = BufReader::new(child.stdout.take().expect("stdout"));
    let mut index = 0usize;
    let mut header = String::new();
    let mut result = Ok(());
    while index < shas.len() {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            result = Err(aborted());
            break;
        }
        header.clear();
        if reader.read_line(&mut header)? == 0 {
            break;
        }
        let parts: Vec<&str> = header.trim_end_matches('\n').split(' ').collect();
        index += 1;
        if parts.get(1) == Some(&"missing") {
            continue;
        }
        let size: usize = parts.get(2).and_then(|s| s.parse().ok()).unwrap_or(0);
        let mut content = vec![0u8; size];
        reader.read_exact(&mut content)?;
        let mut nl = [0u8; 1];
        reader.read_exact(&mut nl)?;
        on_blob(parts[0], content);
    }
    let _ = writer.join();
    let status = child.wait()?;
    let stderr = stderr_reader.join().unwrap_or_default();
    result?;
    if cancel.load(Ordering::Relaxed) {
        return Err(aborted());
    }
    if !status.success() && index < shas.len() {
        let msg = if stderr.trim().is_empty() { format!("git cat-file exited {status}") } else { stderr.trim().to_string() };
        return Err(OtoroError::new("git-failed", msg));
    }
    Ok(())
}

pub fn read_file_at(repo_path: &str, commit: &str, path: &str) -> Result<String> {
    git(repo_path, &["cat-file", "-p", &format!("{commit}:{path}")])
}

static CREDENTIALS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"//[^@/]+@").unwrap());

pub fn remote_url(repo_path: &str) -> Option<String> {
    let url = git(repo_path, &["config", "--get", "remote.origin.url"]).ok()?.trim().to_string();
    if url.is_empty() {
        return None;
    }
    Some(CREDENTIALS.replace(&url, "//").into_owned()) // never keep credentials
}
