# Contributing to Otoro

Thank you for taking the time. Otoro is small enough that one focused pull request can make a real difference,
especially for new extraction patterns.

## Getting started

```sh
npm ci && npm run build                 # the Web IDE, embedded into the binary at compile time
cargo test --workspace
cargo run -p otoro -- demo --dir /tmp/otoro-demo --reset
```

Rust (stable), Node.js (for the Web IDE build only) and `git` are required.

## Where things live

| Path | What it does |
| --- | --- |
| `crates/otoro-core/src/analyzer/extract.rs` | Pure per-file extraction with the oxc TypeScript parser. Start here for new patterns. |
| `crates/otoro-core/src/analyzer/link.rs` | Resolves imports and constants inside one repository; builds endpoints and symbol IDs. |
| `crates/otoro-core/src/matcher.rs` | Matches HTTP and event contracts across repositories. |
| `crates/otoro-core/src/proposals.rs` | Turns facts into concept and relation candidates (with localized explanations). |
| `crates/otoro-core/src/reconcile.rs` | Merges new proposals with human decisions; marks changed evidence as needing review. |
| `crates/otoro-core/src/workspace.rs` | The facade used by the server, CLI and MCP server. |
| `crates/otoro-server` | Local HTTP API and server-sent events (axum). |
| `crates/otoro-mcp` | MCP server on stdio. |
| `crates/otoro` | The `otoro` binary: CLI and, with `--features desktop`, the macOS window. |
| `web/src` | React UI (React Flow + ELK for graphs). |
| `crates/otoro-core/tests/acceptance.rs` | End-to-end acceptance criteria (AC-01 to AC-12). Keep these green. |

## Adding an extraction pattern

1. Add a failing case to `crates/otoro-core/tests/unit.rs` with the smallest code sample that shows the pattern.
2. Teach `extract.rs` to recognize it. Extraction must stay pure: no file system access, no evaluation of user code.
3. If the pattern changes what is extracted from existing code, bump `EXTRACTOR_VERSION` so caches are refreshed.
4. If a value cannot be known statically, record it as unresolved with a reason rather than guessing.

## Principles

- **Never run the analyzed code.** Read Git objects only; never check out, build, install or execute.
- **Human decisions win.** Re-analysis may propose, flag or re-propose, but must not overwrite an accepted or rejected item.
- **Every fact has evidence.** Repository, commit, path and line range, so a reader can verify it.
- **Say "unknown" instead of "nothing".** Impact analysis reports what it could not resolve.

## Commit and pull request style

Small, focused pull requests with a short explanation of the user-visible change are easiest to review.
Please run `cargo fmt --all`, `cargo clippy --workspace --all-targets` and `cargo test --workspace` (and `npm run typecheck` for UI changes) before opening one.
