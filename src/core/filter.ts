/**
 * File selection (SPEC §5.4): only supported files inside the target directories are read.
 * Secrets, environment files, generated output, dependencies and symlinks are excluded by
 * default, and every exclusion keeps its reason so a person can check it.
 */
import type { TreeEntry } from "./git.ts";

export type ExclusionReason =
  | "symlink"
  | "submodule"
  | "secret"
  | "dependency"
  | "generated"
  | "declaration"
  | "test"
  | "too-large"
  | "user-rule"
  | "outside-target"
  | "unsupported-language";

export interface FileSelection {
  files: TreeEntry[];
  excluded: { path: string; reason: ExclusionReason; detail?: string }[];
  /** Counts for noisy reasons that are not listed path by path. */
  summary: Partial<Record<ExclusionReason, number>>;
}

const SUPPORTED = /\.(ts|tsx|mts|cts)$/;
const SECRET = /(^|\/)(\.env(\..*)?|.*\.(pem|key|p12|pfx|keystore|jks)|id_(rsa|dsa|ecdsa|ed25519)(\.pub)?|\.npmrc|\.netrc|credentials(\.json)?|secrets?\.(json|ya?ml|ts))$/i;
const DEPENDENCY = /(^|\/)(node_modules|bower_components|vendor|jspm_packages|\.pnpm-store|\.yarn)\//;
const GENERATED = /(^|\/)(dist|build|out|coverage|\.next|\.nuxt|\.turbo|\.cache|\.output|generated|__generated__|\.git)\/|\.min\.[a-z]+$|\.generated\.[a-z]+$/;
const TEST = /(^|\/)(__tests__|__mocks__|__fixtures__|e2e)\/|\.(test|spec|stories|bench)\.(ts|tsx|mts|cts)$/;
export const MAX_FILE_BYTES = 1024 * 1024;

export function globToRegExp(glob: string): RegExp {
  let re = "";
  for (let i = 0; i < glob.length; i++) {
    const c = glob[i];
    if (c === "*") {
      if (glob[i + 1] === "*") {
        const slash = glob[i + 2] === "/";
        re += slash ? "(?:.*/)?" : ".*";
        i += slash ? 2 : 1;
      } else re += "[^/]*";
    } else if (c === "?") re += "[^/]";
    else if ("\\^$+.()|{}[]".includes(c)) re += "\\" + c;
    else re += c;
  }
  // A pattern without a slash matches at any depth; a trailing "/" means a directory.
  if (glob.endsWith("/")) return new RegExp(`(^|/)${re}`);
  if (!glob.includes("/")) return new RegExp(`(^|/)${re}(/|$)`);
  return new RegExp(`^${re.replace(/^\//, "")}(/|$)`);
}

export function selectFiles(entries: TreeEntry[], include: string[], exclude: string[]): FileSelection {
  const sel: FileSelection = { files: [], excluded: [], summary: {} };
  const userRules = exclude.map((g) => ({ g, re: globToRegExp(g) }));
  const roots = include.map((d) => d.replace(/^\.?\/+|\/+$/g, "")).filter(Boolean);
  const bump = (r: ExclusionReason) => (sel.summary[r] = (sel.summary[r] ?? 0) + 1);
  const note = (path: string, reason: ExclusionReason, detail?: string) => {
    sel.excluded.push({ path, reason, detail });
    bump(reason);
  };

  for (const e of entries) {
    const p = e.path;
    if (roots.length && !roots.some((r) => p === r || p.startsWith(r + "/"))) {
      bump("outside-target");
      continue;
    }
    if (e.mode === "120000") {
      note(p, "symlink");
      continue;
    }
    if (e.type === "commit") {
      note(p, "submodule");
      continue;
    }
    if (e.type !== "blob") continue;
    if (SECRET.test(p)) {
      note(p, "secret");
      continue;
    }
    if (DEPENDENCY.test(p)) {
      if (SUPPORTED.test(p)) bump("dependency");
      continue;
    }
    if (GENERATED.test(p)) {
      if (SUPPORTED.test(p)) note(p, "generated");
      continue;
    }
    const rule = userRules.find((r) => r.re.test(p));
    if (rule) {
      note(p, "user-rule", rule.g);
      continue;
    }
    if (!SUPPORTED.test(p)) {
      bump("unsupported-language");
      continue;
    }
    if (TEST.test(p)) {
      note(p, "test");
      continue;
    }
    if (/\.d\.[mc]?ts$/.test(p)) {
      note(p, "declaration");
      continue;
    }
    if (e.size > MAX_FILE_BYTES) {
      note(p, "too-large", `${e.size} bytes`);
      continue;
    }
    sel.files.push(e);
  }
  sel.files.sort((a, b) => (a.path < b.path ? -1 : 1));
  return sel;
}
