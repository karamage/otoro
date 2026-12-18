#!/usr/bin/env node
/**
 * Launch the Rust desktop shell in development mode against the local repo.
 * Pass through CLI flags like --demo, --workspace <dir>, or --dev-url http://localhost:5173
 */
import { execFileSync } from "node:child_process";
import { existsSync } from "node:fs";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(fileURLToPath(new URL("..", import.meta.url)));
const hostMachine = (() => {
  try {
    return execFileSync("uname", ["-m"], { encoding: "utf8" }).trim();
  } catch {
    return process.arch;
  }
})();
const rustArch = hostMachine === "arm64" ? "aarch64-apple-darwin" : "x86_64-apple-darwin";

function capture(cmd, cmdArgs) {
  try {
    return execFileSync(cmd, cmdArgs, { cwd: root, encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] }).trim();
  } catch {
    return "";
  }
}

function parseRustMinor(verLine) {
  const m = /rustc\s+(\d+)\.(\d+)/.exec(verLine);
  return m ? [Number(m[1]), Number(m[2])] : null;
}

function resolveCargoPrefix() {
  if (process.env.RUSTUP_TOOLCHAIN) return [];
  const defaultVer = parseRustMinor(capture("rustc", ["--version"]));
  if (defaultVer && (defaultVer[0] > 1 || (defaultVer[0] === 1 && defaultVer[1] >= 85))) return [];
  const toolchains = capture("rustup", ["toolchain", "list"])
    .split("\n")
    .map((l) => l.split(/\s+/)[0])
    .filter(Boolean);
  for (const tc of [`stable-${rustArch}`, "stable", ...toolchains.filter((t) => t.includes(rustArch))]) {
    if (!toolchains.includes(tc)) continue;
    const v = parseRustMinor(capture("rustc", [`+${tc}`, "--version"]));
    if (v && (v[0] > 1 || (v[0] === 1 && v[1] >= 85))) return [`+${tc}`];
  }
  return [];
}

if (!existsSync(join(root, "dist", "web", "index.html"))) {
  execFileSync(join(root, "node_modules", ".bin", "tsc"), ["-p", "tsconfig.build.json"], { cwd: root, stdio: "inherit" });
  execFileSync(join(root, "node_modules", ".bin", "vite"), ["build", "web"], { cwd: root, stdio: "inherit" });
}

const cargoPrefix = resolveCargoPrefix();
const passThrough = process.argv.slice(2);
execFileSync(
  "cargo",
  [...cargoPrefix, "run", "--manifest-path", join(root, "desktop", "Cargo.toml"), "--", ...passThrough],
  { cwd: root, stdio: "inherit" },
);
