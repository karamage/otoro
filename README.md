<div align="center">

<img src="web/public/favicon.svg" width="72" alt="" />

# 大トロ Otoro

**The domain knowledge buried in your repositories, made traceable.**

Otoro reads your TypeScript services, proposes the business concepts, rules and cross-service links it finds,
and keeps the definitions your team confirms alive across every re-analysis.

[![CI](https://github.com/karamage/otoro/actions/workflows/ci.yml/badge.svg)](https://github.com/karamage/otoro/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-a9c76e.svg)](LICENSE)
![Node](https://img.shields.io/badge/node-%E2%89%A5%2022.13-7db2e8.svg)
![Local only](https://img.shields.io/badge/runs-100%25%20local-f2a0a6.svg)

[日本語](README.ja.md)

![Domain model: business concepts as wooden tags, grouped by bounded context](docs/images/en-model.png)

</div>

## Why

In a codebase that has grown across several services, the answers to "what does *confirm an order* actually mean,
which rules guard it, and who breaks if I change it?" are spread across route files, guard clauses, event topics and
people's heads. Diagrams drift; wikis rot; code search finds strings, not meaning.

Otoro is a small IDE for that layer of knowledge:

- It **extracts** candidates from code: use cases from HTTP handlers and event subscribers, business rules from guard
  clauses, entities and value objects from types, domain events from topics, and the HTTP and event contracts that
  connect your repositories.
- A person **reviews** them. Accept, rename, give a Japanese or English name, merge duplicates, reject noise.
- It **remembers**. Re-analysis never overwrites a human decision. When the code under a confirmed definition changes,
  that definition is flagged *needs review* (要再確認) with the old and new evidence side by side.
- It **answers**: what does this concept reach across repositories, with a file-and-line path for every hop?

Everything runs on your machine. Otoro reads Git objects only: it never checks out, builds, installs or runs the code it
analyzes, and nothing is sent anywhere.

## Quick start

```sh
git clone https://github.com/karamage/otoro.git
cd otoro
npm install
npm run build
npm run demo          # creates five sample services under ~/.otoro/demo and opens the IDE
```

The demo registers five small services (storefront, orders, payments, warehouse, notifications), analyzes them, accepts
a few definitions the way a person would, and then renames an event topic in one service so you can see a confirmed
connection turn into *needs review*.

To use the `otoro` command anywhere, install it from the clone with `npm install -g .`. Then, on your own code:

```sh
cd ~/work                                   # any directory: the workspace lives in ./.otoro
otoro init
otoro add ../storefront ../orders --host https://orders.internal --bus commerce
otoro analyze
otoro                                       # opens http://127.0.0.1:4649
```

Requires Node.js 22.13 or later and `git` on your `PATH`. There are no native dependencies (Otoro uses `node:sqlite`).

## What you get

### A map of how your repositories talk

![Repository map: arrows count HTTP calls and events between repositories; dotted lines show shared concepts](docs/images/en-map.png)

Each arrow aggregates the HTTP and event contracts between two repositories. Solid lines are confirmed, dashed lines are
candidates, amber dotted lines need review, and pink dotted lines connect repositories that implement the same business
concept. Click an arrow for its contract-by-contract breakdown.

### Impact you can defend in a review

![Impact analysis: callers upstream and subscribers downstream, each hop with file and line](docs/images/en-impact.png)

Start from a business term ("注文確定" or `confirmOrder`) and Otoro walks the confirmed graph: callers over HTTP,
subscribers over events, and declared dependencies, with the evidence for every hop. When something it relies on is
unresolved, unreviewed or stale, it says so instead of reporting "no impact".

### Definitions that survive re-analysis

![Concept editor: the person's definition next to the analyzer's proposal and the evidence in code](docs/images/en-concept.png)

The concept editor puts what a person wrote next to what the analyzer proposed and the code it came from. Every change
is recorded with who made it and why. Origin (*extracted*, *inferred*, *manual*), decision (*candidate*, *accepted*,
*rejected*) and freshness (*valid*, *needs review*) are tracked separately, so "the code moved" never silently becomes
"the meaning changed".

### A review queue instead of a wall of guesses

![Review queue: items needing re-review first, then connection and concept candidates with scores](docs/images/en-review.png)

Items that need re-review come first, then connection candidates, then concept candidates ranked by how much evidence
supports them. Keyboard: `a` accepts, `r` rejects, `Enter` opens.

### Also

- **⌘K search** across business terms, aliases (Japanese kana and kanji, camelCase), symbols, HTTP paths, topics and files.
- **Code view** at the exact analyzed commit, with the concepts each line supports in the gutter. Otoro never substitutes
  the current file for a historical one.
- **Split view, tabs, back and forward**, an inspector for whatever is selected, and a bilingual UI (日本語 / English).
- **Export** the ontology as schema-versioned JSON with no source text, credentials or absolute paths.
- **Backup and restore** of the workspace in one file.

## For coding agents (MCP)

`otoro mcp` serves the ontology over the Model Context Protocol on stdio, so an agent can ask what a term means, which
rules apply and what a change would reach before it edits code.

```sh
claude mcp add otoro -- otoro mcp -w /path/to/workspace/.otoro
```

| Tool | What it answers |
| --- | --- |
| `search_domain` | Business terms, aliases, symbols, paths and topics matching a query |
| `get_concept` | Definition, aliases, rules, implementations and evidence of one concept |
| `code_context` | Which concepts and rules a file or symbol carries |
| `impact` | Callers, subscribers and dependents of a concept or symbol, with evidence |
| `list_rules` | Business rules, optionally for one concept or context |
| `repository_map` | Repositories and the contracts between them |
| `review_queue` | What still needs a human decision |
| `propose_concept`, `propose_relation` | Suggest additions. They arrive as candidates; only a person accepts them |

## How it works

```
 Git objects (ls-tree, cat-file)          never checkout, build, install or run
        │
        ▼
 per-file extraction  ──── cached by blob SHA ───────────  TypeScript compiler API, pure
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

Each fact keeps its evidence: repository, commit, path, line range and a whitespace-insensitive syntax hash. When a line
moves, the evidence follows it. When the code under it changes, the owning concept, relation or connection becomes
*needs review* and the new code is stored next to the old for comparison.

### What the TypeScript extractor recognizes

| Pattern | Examples |
| --- | --- |
| HTTP routes | Express / Koa-style `router.post("/orders/:id", handler)`, NestJS `@Controller` + `@Post`, Next.js `app/**/route.ts` and `pages/api` |
| HTTP requests | `fetch`, `$fetch`, `ofetch`, `axios` / `ky` / `http` clients, URLs built from imported constants |
| Events | `bus.publish(topic)` / `emit`, `subscribe` / `on` on bus-, broker- and pubsub-like receivers, wildcard topics |
| Business rules | `if (cond) throw …` guard clauses, `assert(…)`, `invariant(…)` |
| Model types | Exported classes, interfaces, types and enums (entity when it has an identity, value object when immutable) |

Patterns that cannot be resolved statically (a URL computed at runtime, a topic from a variable) are listed under
**Unresolved** with the reason, never guessed.

## Safety

- Binds to `127.0.0.1` only. Requests with a foreign `Host` header are refused (DNS rebinding), writes require a custom
  header (CSRF), and the UI is served with a strict Content Security Policy.
- Git is invoked with hooks, fsmonitor and protocol helpers disabled. Repositories are opened read-only.
- Secrets (`.env*`, keys, credentials), dependencies, generated output, symlinks and files over 1 MB are excluded by
  default, and every exclusion is listed with its reason.
- No telemetry. No network access during analysis.

## CLI

```
otoro init                         create a workspace in ./.otoro
otoro add <paths...>               register repositories (--host, --bus, --ref, --include, --exclude)
otoro analyze [repos...]           incremental analysis (--full to re-extract everything)
otoro search <query>               search terms, symbols, paths and topics
otoro show <term>                  definition, rules, implementations and evidence
otoro impact <term>                trace callers, subscribers and dependents (--depth, --json)
otoro review                       what still needs a decision
otoro export -o ontology.json      schema-versioned export
otoro backup <file> / restore      one-file backup
otoro serve                        open the IDE (default command)
otoro mcp                          MCP server on stdio
```

## Status and roadmap

Otoro is young. The core loop (extract, review, remember, trace) works end to end and is covered by acceptance tests
that follow the [product specification](SPEC.md). Next:

- More languages: Python, Go, Java / Kotlin
- Contract sources beyond code: OpenAPI, AsyncAPI, Kafka and gRPC definitions
- Import and export of glossaries; diffs of the ontology between two commits
- An editor extension that shows concepts in the gutter of your own editor

Ideas and pull requests are welcome; see [CONTRIBUTING.md](CONTRIBUTING.md).

## Development

```sh
npm install
npm run dev            # API server on :4649 (uses ./.otoro)
npm run dev:web        # Vite dev server with hot reload, proxied to the API
npm test               # acceptance and unit tests
npm run typecheck
```

The engine is in `src/core` (no dependency on the UI), the HTTP API in `src/server`, the CLI in `src/cli`, the MCP
server in `src/mcp` and the React UI in `web/`.

## Why "Otoro"?

大トロ is the fattiest, most prized cut of tuna: the part worth the trouble of getting to. Business knowledge is the
otoro of a codebase.

## License

[MIT](LICENSE)
