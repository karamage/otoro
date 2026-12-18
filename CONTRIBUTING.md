# Contributing to Otoro

Thank you for taking the time. Otoro is small enough that one focused pull request can make a real difference,
especially for new extraction patterns.

## Getting started

```sh
npm install
npm run build
npm test
npm run demo -- --dir /tmp/otoro-demo --reset
```

Node.js 22.13 or later and `git` are required.

## Where things live

| Path | What it does |
| --- | --- |
| `src/core/analyzer/extract.ts` | Pure per-file extraction with the TypeScript compiler API. Start here for new patterns. |
| `src/core/analyzer/link.ts` | Resolves imports and constants inside one repository; builds endpoints and symbol IDs. |
| `src/core/matcher.ts` | Matches HTTP and event contracts across repositories. |
| `src/core/proposals.ts` | Turns facts into concept and relation candidates (with localized explanations). |
| `src/core/reconcile.ts` | Merges new proposals with human decisions; marks changed evidence as needing review. |
| `src/core/workspace.ts` | The facade used by the server, CLI and MCP server. |
| `src/server/http.ts` | Local HTTP API and server-sent events. |
| `web/src` | React UI (React Flow + ELK for graphs). |
| `test/acceptance.test.ts` | End-to-end acceptance criteria (AC-01 to AC-12). Keep these green. |

## Adding an extraction pattern

1. Add a failing case to `test/unit.test.ts` with the smallest code sample that shows the pattern.
2. Teach `extract.ts` to recognize it. Extraction must stay pure: no file system access, no evaluation of user code.
3. If the pattern changes what is extracted from existing code, bump `EXTRACTOR_VERSION` so caches are refreshed.
4. If a value cannot be known statically, record it as unresolved with a reason rather than guessing.

## Principles

- **Never run the analyzed code.** Read Git objects only; never check out, build, install or execute.
- **Human decisions win.** Re-analysis may propose, flag or re-propose, but must not overwrite an accepted or rejected item.
- **Every fact has evidence.** Repository, commit, path and line range, so a reader can verify it.
- **Say "unknown" instead of "nothing".** Impact analysis reports what it could not resolve.

## Commit and pull request style

Small, focused pull requests with a short explanation of the user-visible change are easiest to review.
Please run `npm run typecheck` and `npm test` before opening one.
