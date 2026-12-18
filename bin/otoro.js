#!/usr/bin/env node
// node:sqlite is stable enough for Otoro but still prints an ExperimentalWarning; hide only that one.
const emit = process.emitWarning;
process.emitWarning = function (warning, ...args) {
  const msg = typeof warning === "string" ? warning : warning?.message ?? "";
  if (/SQLite is an experimental feature/.test(msg)) return;
  return emit.call(process, warning, ...args);
};

const [major, minor] = process.versions.node.split(".").map(Number);
if (major < 22 || (major === 22 && minor < 13)) {
  console.error(`Otoro needs Node.js 22.13 or newer (found ${process.versions.node}).`);
  process.exit(1);
}

const { existsSync } = await import("node:fs");
const dist = new URL("../dist/cli/index.js", import.meta.url);
const mod = existsSync(dist) ? await import(dist.href) : await import(new URL("../src/cli/index.ts", import.meta.url).href);
await mod.main();
