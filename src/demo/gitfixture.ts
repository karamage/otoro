import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

const ENV = {
  ...process.env,
  GIT_AUTHOR_NAME: "Otoro Demo",
  GIT_AUTHOR_EMAIL: "demo@otoro.invalid",
  GIT_COMMITTER_NAME: "Otoro Demo",
  GIT_COMMITTER_EMAIL: "demo@otoro.invalid",
  GIT_AUTHOR_DATE: "2026-12-17T09:00:00+09:00",
  GIT_COMMITTER_DATE: "2026-12-17T09:00:00+09:00",
};

export function git(dir: string, ...args: string[]): string {
  return execFileSync("git", ["-c", "core.hooksPath=/dev/null", "-c", "commit.gpgsign=false", "-C", dir, ...args], { env: ENV, encoding: "utf8" }).trim();
}

/** Create (or update) a Git repository with the given files and commit them. */
export function commitFiles(dir: string, files: Record<string, string | null>, message = "update"): string {
  mkdirSync(dir, { recursive: true });
  // Check this exact directory: never commit into an enclosing repository.
  if (!existsSync(join(dir, ".git"))) git(dir, "init", "-q", "-b", "main");
  for (const [path, content] of Object.entries(files)) {
    const full = join(dir, path);
    if (content === null) {
      git(dir, "rm", "-q", "--", path);
      continue;
    }
    mkdirSync(dirname(full), { recursive: true });
    writeFileSync(full, content);
    git(dir, "add", "--", path);
  }
  git(dir, "commit", "-q", "--allow-empty", "-m", message);
  return git(dir, "rev-parse", "HEAD");
}
