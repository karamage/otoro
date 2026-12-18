#!/usr/bin/env node
/**
 * Build and package Otoro as a native macOS .app bundle (and optional .dmg).
 *
 * Usage:
 *   node scripts/package-macos.mjs [--dmg] [--bundle-node] [--skip-web] [--offline]
 *
 * Distribution signing (optional, via environment):
 *   OTORO_SIGN_IDENTITY   codesign identity, e.g. "Developer ID Application: Name (TEAMID)".
 *                         Signs with the hardened runtime and a secure timestamp.
 *                         Without it the bundle is ad-hoc signed (local use only).
 *   OTORO_NOTARY_PROFILE  notarytool keychain profile (xcrun notarytool store-credentials).
 *                         With --dmg, submits the .dmg for notarization and staples the ticket.
 *
 * Output:
 *   dist-desktop/Otoro.app
 *   dist-desktop/Otoro-<version>-<arch>.dmg   (with --dmg)
 */
import { execFileSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

if (process.platform !== "darwin") {
  console.error("This packaging script targets macOS (darwin).");
  process.exit(1);
}

const root = resolve(fileURLToPath(new URL("..", import.meta.url)));
const args = new Set(process.argv.slice(2));
const makeDmg = args.has("--dmg");
const bundleNode = args.has("--bundle-node") || process.env.OTORO_BUNDLE_NODE === "1";
const skipWeb = args.has("--skip-web");
const skipCargo = args.has("--skip-cargo");
const offline = args.has("--offline");
const signIdentity = process.env.OTORO_SIGN_IDENTITY || "";
const notaryProfile = process.env.OTORO_NOTARY_PROFILE || "";
if (notaryProfile && !signIdentity) {
  console.error("OTORO_NOTARY_PROFILE requires OTORO_SIGN_IDENTITY (notarization needs a Developer ID signature).");
  process.exit(1);
}

const pkg = JSON.parse(readFileSync(join(root, "package.json"), "utf8"));
const version = pkg.version;
const hostMachine = (() => {
  try {
    return execFileSync("uname", ["-m"], { encoding: "utf8" }).trim();
  } catch {
    return process.arch;
  }
})();
const macArch = hostMachine === "arm64" ? "arm64" : "x64";
const rustArch = macArch === "arm64" ? "aarch64-apple-darwin" : "x86_64-apple-darwin";

function run(cmd, cmdArgs, opts = {}) {
  console.log(`→ ${cmd} ${cmdArgs.join(" ")}`);
  return execFileSync(cmd, cmdArgs, { cwd: root, stdio: "inherit", ...opts });
}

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
  if (defaultVer && (defaultVer[0] > 1 || (defaultVer[0] === 1 && defaultVer[1] >= 85))) {
    return [];
  }
  const toolchains = capture("rustup", ["toolchain", "list"])
    .split("\n")
    .map((l) => l.split(/\s+/)[0])
    .filter(Boolean);
  const preferred = [`stable-${rustArch}`, "stable", ...toolchains.filter((t) => t.includes(rustArch))];
  for (const tc of preferred) {
    if (!toolchains.includes(tc)) continue;
    const v = parseRustMinor(capture("rustc", [`+${tc}`, "--version"]));
    if (v && (v[0] > 1 || (v[0] === 1 && v[1] >= 85))) {
      console.log(`Using Rust toolchain +${tc} (rustc ${v[0]}.${v[1]})`);
      return [`+${tc}`];
    }
  }
  return [];
}

function buildIcns(outPath) {
  const srcPng = join(root, "docs", "images", "icon-512.png");
  if (!existsSync(srcPng)) {
    throw new Error(`Missing source icon PNG: ${srcPng}`);
  }
  const workDir = join(tmpdir(), `otoro-icon-${process.pid}`);
  const iconset = join(workDir, "Otoro.iconset");
  rmSync(workDir, { recursive: true, force: true });
  mkdirSync(iconset, { recursive: true });

  const sizes = [
    [16, "icon_16x16.png"],
    [32, "icon_16x16@2x.png"],
    [32, "icon_32x32.png"],
    [64, "icon_32x32@2x.png"],
    [128, "icon_128x128.png"],
    [256, "icon_128x128@2x.png"],
    [256, "icon_256x256.png"],
    [512, "icon_256x256@2x.png"],
    [512, "icon_512x512.png"],
    [1024, "icon_512x512@2x.png"],
  ];
  for (const [px, name] of sizes) {
    execFileSync("sips", ["-z", String(px), String(px), srcPng, "--out", join(iconset, name)], { stdio: "ignore" });
  }
  execFileSync("iconutil", ["-c", "icns", iconset, "-o", outPath], { stdio: "inherit" });
  rmSync(workDir, { recursive: true, force: true });
}

function copyProdDependencies(destAppDir) {
  const lock = JSON.parse(readFileSync(join(root, "package-lock.json"), "utf8"));
  const prodPaths = Object.entries(lock.packages ?? {})
    .filter(([k, v]) => k.startsWith("node_modules/") && !v.dev)
    .map(([k]) => k);

  for (const rel of prodPaths) {
    const src = join(root, rel);
    const dst = join(destAppDir, rel);
    if (!existsSync(src)) continue;
    mkdirSync(dirname(dst), { recursive: true });
    cpSync(src, dst, { recursive: true, dereference: true });
  }
}

function infoPlist(ver) {
  return `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>ja</string>
  <key>CFBundleDisplayName</key>
  <string>Otoro</string>
  <key>CFBundleExecutable</key>
  <string>otoro-desktop</string>
  <key>CFBundleIconFile</key>
  <string>Otoro</string>
  <key>CFBundleIdentifier</key>
  <string>io.github.karamage.otoro</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>Otoro</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>${ver}</string>
  <key>CFBundleVersion</key>
  <string>${ver}</string>
  <key>LSMinimumSystemVersion</key>
  <string>12.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>NSRequiresAquaSystemAppearance</key>
  <false/>
</dict>
</plist>
`;
}

// 1. Build core & web UI
if (!skipWeb) {
  run(join(root, "node_modules", ".bin", "tsc"), ["-p", "tsconfig.build.json"]);
  run(join(root, "node_modules", ".bin", "vite"), ["build", "web"]);
}

// 2. Build Rust desktop release binary
if (!skipCargo) {
  const cargoPrefix = resolveCargoPrefix();
  const cargoArgs = [...cargoPrefix, "build", "--release", "--manifest-path", join(root, "desktop", "Cargo.toml")];
  if (offline) cargoArgs.push("--offline");
  run("cargo", cargoArgs);
}

const rustBin = join(root, "desktop", "target", "release", "otoro-desktop");
if (!existsSync(rustBin)) {
  throw new Error(`Missing built Rust binary: ${rustBin}`);
}

// 3. Assemble Otoro.app
const outDir = join(root, "dist-desktop");
const appBundle = join(outDir, "Otoro.app");
const contentsDir = join(appBundle, "Contents");
const macosDir = join(contentsDir, "MacOS");
const resourcesDir = join(contentsDir, "Resources");
const appResourcesDir = join(resourcesDir, "app");

rmSync(appBundle, { recursive: true, force: true });
mkdirSync(macosDir, { recursive: true });
mkdirSync(appResourcesDir, { recursive: true });

writeFileSync(join(contentsDir, "Info.plist"), infoPlist(version));
cpSync(rustBin, join(macosDir, "otoro-desktop"));
buildIcns(join(resourcesDir, "Otoro.icns"));

// Copy Otoro backend + built web UI + production node_modules
cpSync(join(root, "package.json"), join(appResourcesDir, "package.json"));
cpSync(join(root, "bin"), join(appResourcesDir, "bin"), { recursive: true });
for (const sub of ["cli", "core", "demo", "mcp", "server", "web"]) {
  const src = join(root, "dist", sub);
  if (existsSync(src)) {
    cpSync(src, join(appResourcesDir, "dist", sub), { recursive: true });
  }
}
copyProdDependencies(appResourcesDir);

if (bundleNode) {
  const nodeBinDir = join(resourcesDir, "bin");
  mkdirSync(nodeBinDir, { recursive: true });
  cpSync(process.execPath, join(nodeBinDir, "node"), { dereference: true });
  console.log(`Bundled Node runtime (${process.version}) from ${process.execPath}`);
}

// 4. Code sign. Inside-out: nested executables first, then the bundle itself.
if (signIdentity) {
  const distSign = ["--force", "--options", "runtime", "--timestamp", "--sign", signIdentity];
  const bundledNode = join(resourcesDir, "bin", "node");
  if (existsSync(bundledNode)) {
    const nodeEntitlements = join(root, "desktop", "macos", "node.entitlements");
    run("codesign", [...distSign, "--entitlements", nodeEntitlements, bundledNode]);
  }
  run("codesign", [...distSign, join(macosDir, "otoro-desktop")]);
  run("codesign", [...distSign, appBundle]);
  run("codesign", ["--verify", "--deep", "--strict", "--verbose=2", appBundle]);
} else {
  // Ad-hoc sign so macOS executes the bundle cleanly locally
  run("codesign", ["--force", "--deep", "--sign", "-", appBundle]);
}

// 5. Optional DMG creation
let dmgPath = null;
if (makeDmg) {
  dmgPath = join(outDir, `Otoro-${version}-${macArch}.dmg`);
  rmSync(dmgPath, { force: true });
  const stage = join(tmpdir(), `otoro-dmg-${process.pid}`);
  rmSync(stage, { recursive: true, force: true });
  mkdirSync(stage, { recursive: true });
  cpSync(appBundle, join(stage, "Otoro.app"), { recursive: true });
  execFileSync("ln", ["-s", "/Applications", join(stage, "Applications")]);
  run("hdiutil", ["create", "-volname", "Otoro", "-srcfolder", stage, "-ov", "-format", "UDZO", dmgPath]);
  rmSync(stage, { recursive: true, force: true });

  if (signIdentity) {
    run("codesign", ["--force", "--timestamp", "--sign", signIdentity, dmgPath]);
  }
  if (notaryProfile) {
    run("xcrun", ["notarytool", "submit", dmgPath, "--keychain-profile", notaryProfile, "--wait"]);
    run("xcrun", ["stapler", "staple", dmgPath]);
    run("xcrun", ["stapler", "validate", dmgPath]);
    run("spctl", ["--assess", "--type", "open", "--context", "context:primary-signature", "--verbose=2", dmgPath]);
  }
}

const appSize = capture("du", ["-sh", appBundle]).split(/\s+/)[0];
console.log(`\n✓ Built ${appBundle} (${appSize})`);
if (dmgPath) {
  const dmgSize = capture("du", ["-sh", dmgPath]).split(/\s+/)[0];
  console.log(`✓ Built ${dmgPath} (${dmgSize})`);
}
