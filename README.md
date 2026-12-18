<div align="center">

<img src="docs/images/icon.svg" width="96" height="96" alt="Otoro (大トロ) domain ontology IDE icon" />

# 大トロ Otoro

**Local-first domain ontology IDE & MCP server for TypeScript repositories.**

Otoro statically reads your TypeScript microservices from Git, proposes the business concepts, business rules,
and cross-repository HTTP/event links it finds, and keeps the definitions your team confirms alive across every re-analysis.

[![Website](https://img.shields.io/badge/docs-karamage.github.io%2Fotoro-f2a0a6.svg)](https://karamage.github.io/otoro/)
[![CI](https://github.com/karamage/otoro/actions/workflows/ci.yml/badge.svg)](https://github.com/karamage/otoro/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-a9c76e.svg)](LICENSE)
![Rust](https://img.shields.io/badge/built%20with-Rust-7db2e8.svg)
![MCP](https://img.shields.io/badge/MCP-stdio%20server-b892e0.svg)
![Local only](https://img.shields.io/badge/runs-100%25%20local-5cc2b5.svg)

**[Website](https://karamage.github.io/otoro/)** &middot; **[日本語 README](README.ja.md)** &middot; **[日本語ページ](https://karamage.github.io/otoro/ja/)**

[Quick start](#quick-start) &middot; [Features](#what-you-get) &middot; [MCP for AI agents](#for-coding-agents-mcp) &middot; [How it works](#how-it-works) &middot; [Comparison](#how-otoro-compares) &middot; [FAQ](#faq)

![Otoro domain ontology IDE showing TypeScript domain model concepts grouped by bounded context with live code evidence](docs/images/en-model.png)

</div>

## Why Otoro

In a codebase that has grown across several services or packages, the answers to *"what does confirm an order actually mean,
which business rules guard it, and which repositories break if I change it?"* are spread across route files, guard clauses,
event topics, and people's heads. Architecture diagrams drift, wikis rot, and code search finds strings rather than domain meaning.

Otoro is a dedicated, local-first **Domain-Driven Design (DDD) and domain ontology IDE** for that layer of knowledge:

- **Extract**: Statically analyzes TypeScript repositories from Git objects to propose use cases from HTTP handlers and event subscribers,
  business rules from guard clauses, entities and value objects from exported types, domain events from topics, and the HTTP and event contracts connecting services.
- **Review**: A person stays in charge. Accept, rename, add English and Japanese aliases (ubiquitous language), merge duplicates, or reject noise.
- **Remember**: Re-analysis never overwrites a human decision. When the code under a confirmed definition changes,
  that definition is flagged *needs review* (`要再確認`) with the old and new evidence side by side.
- **Trace**: Answer what a business concept reaches across repositories, with exact commit, file, and line evidence for every hop — in the Web IDE, CLI, or over MCP.

Everything runs on your machine. Otoro reads Git objects only: it never checks out, installs, builds, or runs the code it analyzes,
requires no LLM API key, and sends nothing over the network.

## Quick start

### macOS app

**[Download Otoro for macOS (Apple Silicon, .dmg)](https://github.com/karamage/otoro/releases/latest)** · [All releases](https://github.com/karamage/otoro/releases)

Open the .dmg, drag Otoro.app to Applications, and choose **Open Demo Workspace** in the launcher. Only `git` is required.

Otoro is a single Rust binary with the Web IDE embedded: the same file is the desktop app, the `otoro` CLI, and the MCP server.
Since 0.2 it bundles neither a Node.js runtime nor Japanese fonts (it uses the system's), which cut the download to about a seventeenth:

| | 0.1.0 (Node.js) | 0.2.1 (Rust) |
| --- | ---: | ---: |
| .dmg download | 68 MB | 3.9 MB |
| Otoro.app on disk | 164 MB | 7.5 MB |
| Processes while running | app + Node.js server | one |

To use the CLI from the app, link it onto your `PATH`:

```sh
ln -s /Applications/Otoro.app/Contents/MacOS/otoro /usr/local/bin/otoro
```

### From source (macOS, Linux)

```sh
git clone https://github.com/karamage/otoro.git
cd otoro
npm ci && npm run build               # builds the Web IDE that the binary embeds
cargo install --path crates/otoro     # installs the otoro command (add --features desktop for the macOS window)
otoro demo                            # creates five sample TypeScript services under ~/.otoro/demo and opens the IDE
```

Building needs Rust (stable) and Node.js (only to build the Web IDE). Running needs nothing but `git` on your `PATH`.

The demo registers five small services (`storefront`, `orders`, `payments`, `warehouse`, `notifications`), analyzes them, accepts
a few definitions the way an engineer would, and then renames an event topic in `orders` so you can see a confirmed
cross-repository connection turn into *needs review*.

Then run it on your own repositories:

```sh
cd ~/work                                   # any directory: the SQLite workspace lives in ./.otoro
otoro init
otoro add ../storefront ../orders --host https://orders.internal --bus commerce
otoro analyze
otoro                                       # opens http://127.0.0.1:4649
```

### Building the macOS app

```sh
scripts/package-macos.sh            # dist-desktop/Otoro.app
scripts/package-macos.sh --dmg      # and a .dmg installer
otoro desktop --demo                # run the window from a source build (cargo build --features desktop)

# Release build: Developer ID signing + notarization
OTORO_SIGN_IDENTITY="Developer ID Application: Your Name (TEAMID)" \
OTORO_NOTARY_PROFILE=<notarytool-keychain-profile> \
  scripts/package-macos.sh --dmg
```

The window is a native `tao` + `wry` (WKWebView) shell with a menu bar, a workspace switcher, folder pickers, and Save dialogs
for JSON export and SQLite backups. It serves the workspace in-process on an ephemeral localhost port.

## What you get

### Cross-repository service map

![Otoro repository map aggregating HTTP calls, event topics, and shared business concepts across microservices](docs/images/en-map.png)

Each edge aggregates the HTTP and event contracts between two repositories. Solid lines are confirmed, dashed lines are
candidates, amber dotted lines need review, and pink dotted lines connect repositories that implement the same business
concept. Click an edge for its contract-by-contract breakdown down to source lines.

### Cross-repository impact analysis you can defend in review

![Otoro impact analysis showing upstream HTTP callers and downstream event subscribers with file and line evidence](docs/images/en-impact.png)

Start from a business term (`注文確定` or `confirmOrder`) and Otoro walks the confirmed dependency graph: upstream HTTP callers,
downstream event subscribers, and declared dependencies, with exact file-and-line evidence for every hop. When something it relies on is
unresolved, unreviewed, or stale, it warns explicitly instead of falsely reporting "no impact".

### Human-reviewed definitions that survive re-analysis

![Otoro concept editor showing human-written domain definition next to analyzer proposal and commit-pinned code evidence](docs/images/en-concept.png)

The concept editor puts what your team wrote next to what the analyzer proposed and the exact code it came from. Every change
is recorded with who made it and why. Origin (*extracted*, *inferred*, *manual*), decision (*candidate*, *accepted*,
*rejected*), and freshness (*valid*, *needs review*) are tracked independently, so "the code moved" never silently becomes
"the meaning changed".

### A prioritized review queue instead of a wall of guesses

![Otoro review queue listing stale definitions needing re-review first, followed by connection and concept candidates](docs/images/en-review.png)

Items that need re-review come first, then cross-service connection candidates, then concept candidates ranked by supporting evidence.
Keyboard shortcuts: `a` accepts, `r` rejects, `Enter` opens.

### Additional IDE capabilities

- **⌘K semantic search** across business terms, bilingual aliases (Japanese kana/kanji, English, camelCase), symbols, HTTP paths, event topics, and files.
- **Commit-pinned code view** at the exact analyzed Git commit, with the concepts each line supports in the gutter. Otoro never substitutes the current working tree for a historical commit.
- **Split view, tabs, history navigation**, contextual inspector, and bilingual UI (`日本語` / `English`).
- **Safe JSON export**: schema-versioned ontology JSON with no source text, credentials, or absolute paths.
- **Single-file backup and restore** of the entire SQLite workspace.

## For coding agents (MCP)

`otoro mcp` exposes your reviewed domain ontology over the **Model Context Protocol (MCP)** on stdio.
AI coding agents such as **Claude Code**, **Cursor**, **Windsurf**, and custom MCP clients can check what a domain term means,
which business rules apply, and what a change would affect across repositories before editing code.

### Claude Code

```sh
claude mcp add otoro -- otoro mcp -w /path/to/workspace/.otoro
```

### Cursor, Windsurf, or generic `mcpServers` JSON

```json
{
  "mcpServers": {
    "otoro": {
      "command": "otoro",
      "args": ["mcp", "-w", "/path/to/workspace/.otoro"]
    }
  }
}
```

### Available MCP tools

| Tool | What it answers |
| --- | --- |
| `search_domain` | Business terms, aliases (EN / JA), symbols, HTTP paths, and event topics matching a query |
| `get_concept` | Definition, aliases, rules, implementations, and source evidence of one concept |
| `code_context` | Which business concepts and guard rules a file or symbol carries |
| `impact` | Upstream callers, downstream subscribers, and dependents of a concept or symbol, with evidence |
| `list_rules` | Business rules, optionally filtered by concept or bounded context |
| `repository_map` | Registered repositories and the HTTP / event contracts between them |
| `review_queue` | Stale items and candidates awaiting a human decision |
| `propose_concept`, `propose_relation` | Suggest additions as reviewable candidates; only a human accepts them |

## How it works

```
 Git objects (ls-tree, cat-file)          never checkout, build, install, or run
        │
        ▼
 per-file extraction  ──── cached by blob SHA ───────────  TypeScript Compiler API, pure
        │  symbols, calls, routes, requests, publishes, subscribes, guards, constants
        ▼
 repository linking         imports, re-exports, constant folding into URL templates
        │
        ▼
 contract matching          HTTP: host → service, method + path template
        │                   events: same bus, same topic
        ▼
 proposals                  deterministic, explainable, localized (ja / en)
        │
        ▼
 reconciliation  ─────────  human decisions win; changed evidence → needs review
        │
        ▼
 SQLite workspace  ──▶  Web IDE · CLI · MCP · JSON export
```

Each fact keeps its evidence: repository, commit, path, line range, and a whitespace-insensitive syntax hash. When a line
moves, the evidence follows it. When the code under it changes, the owning concept, relation, or connection becomes
*needs review* and the new code is stored next to the old for side-by-side comparison.

### What the TypeScript extractor recognizes

| Pattern | Examples |
| --- | --- |
| HTTP routes | Express / Koa `router.post("/orders/:id", handler)`, NestJS `@Controller` + `@Post`, Next.js `app/**/route.ts` and `pages/api` |
| HTTP requests | `fetch`, `$fetch`, `ofetch`, `axios`, `ky`, `http` clients, URLs built from imported constants |
| Domain events | `bus.publish(topic)` / `emit`, `subscribe` / `on` on bus-, broker-, and pubsub-like receivers, wildcard topics |
| Business rules | `if (cond) throw …` guard clauses, `assert(…)`, `invariant(…)` |
| Model types | Exported classes, interfaces, type aliases, and enums (entity when it has an identity, value object when immutable) |

Patterns that cannot be resolved statically (a runtime-computed URL, a topic from a variable) are listed under
**Unresolved** with the reason rather than guessed.

## How Otoro compares

| Capability | Wikis & Docs | Code Search | Raw Code Graphs | 大トロ Otoro |
| --- | --- | --- | --- | --- |
| Business terms & ubiquitous language | Manual | No (strings only) | Limited | **Bilingual, human-curated** |
| Pinned to exact Git commit & line evidence | No (drifts) | Current snapshot | Yes | **Syntax-hashed per blob SHA** |
| Cross-repo HTTP & event contract matching | Manual diagrams | Regex | Mostly single-repo | **Deterministic HTTP & event matching** |
| Preserves human decisions on re-analysis | N/A | N/A | Overwritten on rebuild | **Never overwritten; flags drift** |
| AI coding agent integration (MCP) | Unverified prose | Noisy grep | Syntax-level only | **Structured domain ontology tools** |

## Safety and privacy

- **Hardened localhost server**: Binds to `127.0.0.1` only. Rejects foreign `Host` headers (DNS rebinding protection), requires a custom header for writes (CSRF protection), and serves the UI with a strict Content Security Policy.
- **Read-only Git**: Git is invoked with hooks, `fsmonitor`, and protocol helpers disabled. Repositories are never checked out or modified.
- **Automatic exclusions**: Secrets (`.env*`, keys, credentials), dependencies, generated output, symlinks, and files over 1 MB are excluded by default, and every exclusion is listed with its reason.
- **Zero telemetry**: No outbound network access during analysis, and no cloud account or LLM API key required.

## CLI reference

```
otoro init                         create a workspace in ./.otoro
otoro add <paths...>               register repositories (--host, --bus, --ref, --include, --exclude)
otoro analyze [repos...]           incremental analysis (--full to re-extract everything)
otoro search <query>               search terms, symbols, paths, and topics
otoro show <term>                  definition, rules, implementations, and evidence
otoro impact <term>                trace callers, subscribers, and dependents (--depth, --json)
otoro review                       list items awaiting a human decision
otoro export -o ontology.json      schema-versioned JSON export
otoro backup <file> / restore      one-file workspace backup and restore
otoro serve                        open the Web IDE (default command)
otoro mcp                          start the MCP server on stdio
```

## FAQ

**Does Otoro need an LLM API key or send code to external servers?**
No. Extraction, contract matching, and drift detection are 100% deterministic static analysis running locally on your machine using the TypeScript Compiler API and local SQLite.

**Does Otoro work with both polyrepos (microservices) and monorepos?**
Yes. You can register multiple separate Git repositories or scope specific paths within repositories using `--include` and `--exclude`.

**Will running `otoro analyze` again erase definitions our team wrote?**
Never. Human decisions are stored independently of extracted facts. If lines shift without semantic change, evidence follows automatically; if the code behind a confirmed concept changes, it is flagged *needs review* with a side-by-side diff.

**Can AI coding agents modify the confirmed ontology directly?**
No. Agents using `otoro mcp` can read confirmed definitions and call `propose_concept` or `propose_relation`, which only enqueue candidates for a human to review and accept.

## Status and roadmap

Otoro is young. The core loop (extract, review, remember, trace) works end to end and is covered by acceptance tests.
Planned next:

- Additional languages: Python, Go, Java / Kotlin
- Contract sources beyond code: OpenAPI, AsyncAPI, Kafka, and gRPC definitions
- Glossary import/export and ontology diffs between two Git commits
- Editor extension surfacing domain concepts directly in your editor gutter

Ideas and pull requests are welcome; see [CONTRIBUTING.md](CONTRIBUTING.md).

## Development

```sh
npm ci && npm run build      # Web IDE → dist/web (embedded at compile time)
cargo run -p otoro -- serve  # API and IDE on :4649 (uses ./.otoro)
npm run dev                  # Vite dev server with hot reload, proxied to the API
cargo test --workspace       # acceptance and unit tests
cargo clippy --workspace --all-targets && cargo fmt --all
```

The workspace has four crates: the analysis engine in `crates/otoro-core` (no UI or network code), the local HTTP API in
`crates/otoro-server`, the MCP server in `crates/otoro-mcp`, and the `otoro` binary (CLI and desktop window) in `crates/otoro`.
The React Web IDE lives in `web/`. TypeScript is parsed with [oxc](https://oxc.rs).

## Why "Otoro"?

大トロ is the fattiest, most prized cut of tuna: the part worth the trouble of getting to. Business knowledge is the
otoro of a codebase.

## License

[MIT](LICENSE)
