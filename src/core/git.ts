/**
 * Read-only Git access (SPEC §2.2): everything is read from Git objects at a pinned
 * commit. Otoro never checks out, pulls, writes to the work tree or runs hooks.
 */
import { execFile, spawn } from "node:child_process";
import { realpathSync, existsSync } from "node:fs";
import { OtoroError } from "./util.ts";

/** Config overrides that stop a repository's own config from executing programs. */
const SAFE_CONFIG = ["-c", "core.fsmonitor=false", "-c", "core.hooksPath=/dev/null", "-c", "protocol.allow=never"];

function git(cwd: string, args: string[], opts: { maxBuffer?: number } = {}): Promise<string> {
  return new Promise((resolve, reject) => {
    execFile(
      "git",
      [...SAFE_CONFIG, "-C", cwd, ...args],
      {
        maxBuffer: opts.maxBuffer ?? 256 * 1024 * 1024,
        env: { ...process.env, GIT_OPTIONAL_LOCKS: "0", GIT_TERMINAL_PROMPT: "0", LC_ALL: "C" },
        encoding: "utf8",
      },
      (err, stdout, stderr) => {
        if (err) reject(new OtoroError("git-failed", (stderr || err.message).trim(), { args }));
        else resolve(stdout);
      },
    );
  });
}

export interface RepoProbe {
  root: string;
  realRoot: string;
  branch: string | null;
  head: string | null;
}

export async function probeRepository(path: string): Promise<RepoProbe> {
  if (!existsSync(path)) throw new OtoroError("repo-not-found", `Path does not exist: ${path}`);
  let root: string;
  try {
    root = (await git(path, ["rev-parse", "--show-toplevel"])).trim();
  } catch {
    throw new OtoroError("not-a-git-repo", `Not a Git repository: ${path}`);
  }
  const realRoot = realpathSync(root);
  let branch: string | null = null;
  try {
    branch = (await git(root, ["symbolic-ref", "--quiet", "--short", "HEAD"])).trim() || null;
  } catch {
    branch = null; // detached HEAD
  }
  let head: string | null = null;
  try {
    head = (await git(root, ["rev-parse", "--verify", "HEAD^{commit}"])).trim();
  } catch {
    head = null; // no commits yet
  }
  return { root, realRoot, branch, head };
}

export async function resolveCommit(repoPath: string, ref: string): Promise<string> {
  try {
    return (await git(repoPath, ["rev-parse", "--verify", "--end-of-options", `${ref}^{commit}`])).trim();
  } catch (e) {
    throw new OtoroError("ref-not-found", `Cannot resolve "${ref}" in ${repoPath}`, { cause: String(e) });
  }
}

export async function hasCommit(repoPath: string, sha: string): Promise<boolean> {
  try {
    await git(repoPath, ["cat-file", "-e", `${sha}^{commit}`]);
    return true;
  } catch {
    return false;
  }
}

export interface TreeEntry {
  mode: string;
  type: "blob" | "tree" | "commit";
  sha: string;
  size: number;
  path: string;
}

export async function listTree(repoPath: string, commit: string): Promise<TreeEntry[]> {
  const out = await git(repoPath, ["ls-tree", "-r", "-z", "--long", "--full-tree", commit]);
  const entries: TreeEntry[] = [];
  for (const rec of out.split("\0")) {
    if (!rec) continue;
    const tab = rec.indexOf("\t");
    const [mode, type, sha, size] = rec.slice(0, tab).trim().split(/\s+/);
    entries.push({ mode, type: type as TreeEntry["type"], sha, size: size === "-" ? 0 : Number(size), path: rec.slice(tab + 1) });
  }
  return entries;
}

/** Stream many blobs through a single `git cat-file --batch` process. */
export async function readBlobs(repoPath: string, shas: string[], onBlob: (sha: string, content: Buffer) => void, signal?: AbortSignal): Promise<void> {
  if (shas.length === 0) return;
  if (signal?.aborted) throw new OtoroError("aborted", "Analysis was cancelled");
  await new Promise<void>((resolve, reject) => {
    const child = spawn("git", [...SAFE_CONFIG, "-C", repoPath, "cat-file", "--batch"], {
      env: { ...process.env, GIT_OPTIONAL_LOCKS: "0", GIT_TERMINAL_PROMPT: "0" },
    });
    const abort = () => {
      child.kill();
      reject(new OtoroError("aborted", "Analysis was cancelled"));
    };
    signal?.addEventListener("abort", abort, { once: true });
    let buf: Buffer = Buffer.alloc(0);
    let index = 0;
    let stderr = "";
    child.stderr.on("data", (d) => (stderr += d));
    child.stdout.on("data", (chunk: Buffer) => {
      buf = buf.length ? Buffer.concat([buf, chunk]) : chunk;
      for (;;) {
        const nl = buf.indexOf(10);
        if (nl < 0) return;
        const header = buf.subarray(0, nl).toString("utf8");
        const parts = header.split(" ");
        if (parts[1] === "missing") {
          buf = buf.subarray(nl + 1);
          index++;
          continue;
        }
        const size = Number(parts[2]);
        if (buf.length < nl + 1 + size + 1) return;
        const content = buf.subarray(nl + 1, nl + 1 + size);
        onBlob(parts[0], Buffer.from(content));
        buf = buf.subarray(nl + 1 + size + 1);
        index++;
      }
    });
    child.on("error", (e) => reject(e));
    child.on("close", (code) => {
      signal?.removeEventListener("abort", abort);
      if (signal?.aborted) return reject(new OtoroError("aborted", "Analysis was cancelled"));
      if (code !== 0 && index < shas.length) reject(new OtoroError("git-failed", stderr.trim() || `git cat-file exited ${code}`));
      else resolve();
    });
    child.stdin.end(shas.join("\n") + "\n");
  });
}

export async function readFileAt(repoPath: string, commit: string, path: string): Promise<string> {
  return git(repoPath, ["cat-file", "-p", `${commit}:${path}`], { maxBuffer: 32 * 1024 * 1024 });
}

export async function remoteUrl(repoPath: string): Promise<string | null> {
  try {
    const url = (await git(repoPath, ["config", "--get", "remote.origin.url"])).trim();
    return url ? url.replace(/\/\/[^@/]+@/, "//") : null; // never keep credentials
  } catch {
    return null;
  }
}
