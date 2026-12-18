# Otoro の全面 Rust 移植 設計

- 日付: 2026-12-18
- 状態: 承認済み（設計提示時にユーザー承認）
- 参考: https://github.com/karamage/cc-harness-studio （Rust 単一バイナリ + React UI 埋め込み）

## 目的

macOS 配布物の容量と実行時の重さを減らす。

現状の v0.1.0 は `.app` が 164 MB、`.dmg` が 84 MB ある。
内訳は Node.js ランタイム 107 MB、`node_modules` 54 MB（うち `typescript` 24 MB）、Rust のシェル 1.2 MB、Web UI 約 9 MB。
バックエンドを Rust に移し、Node を同梱しない単一バイナリにする。

成功条件:

1. `.app` が 15 MB 以下、`.dmg` が 8 MB 以下（目標はそれぞれ 10 MB / 5 MB 前後）。
2. CLI、HTTP API、MCP、デスクトップの全機能が Rust の単一バイナリ `otoro` で動く。
3. 既存ワークスペース（`.otoro/otoro.db`）をそのまま開ける。
4. 既存の vitest 25 件に相当するテストが Rust で通る。
5. 同じデモワークスペースに対し、主要 API の JSON が TS 版と一致する（後述の許容差を除く）。

## 非目標

- Windows / Linux のデスクトップアプリ。CLI・サーバー・MCP は Linux でもビルドとテストを通すが、配布物は macOS のみ。
- React UI の作り直し。`web/` はそのまま使い、API の形を変えない。
- 解析能力の拡張。挙動は TS 版と同等にする。
- npm パッケージとしての配布。廃止する。

## 方式

TypeScript の構文解析は `oxc_parser`（oxc）で行う。

| 候補 | 判断 |
|---|---|
| oxc | 採用。TS/TSX を完全に解析でき、コメントとスパンが取れ、軽くて速い。`ts.createSourceFile` の走査をほぼ一対一で移せる。 |
| swc | 実績はあるが依存とバイナリが大きい。 |
| tree-sitter-typescript | C 依存が入り、型付き AST ではないため条件の否定や定数畳み込みが書きにくい。 |

## 構成

Cargo ワークスペースをリポジトリ直下に置く。

```
Cargo.toml                 (workspace)
crates/
  otoro-core/              解析・DB・オントロジー（src/core と src/demo の移植）
  otoro-server/            axum の HTTP API + SSE + 埋め込み UI（src/server の移植）
  otoro-mcp/               stdio MCP（src/mcp の移植、JSON-RPC を自前実装）
  otoro/                   clap の CLI + desktop サブコマンド（src/cli と desktop/ の統合）
web/                       React UI（変更は最小限）
```

### otoro-core

TS の `src/core` のモジュール単位をそのまま Rust のモジュールにする。

- `model`, `util`, `db`（rusqlite bundled。マイグレーション SQL は TS 版と同一）
- `git`（`git` コマンドを呼ぶ。`SAFE_CONFIG` と環境変数も同一。`cat-file --batch` によるまとめ読み）
- `analyzer::extract`（oxc）、`analyzer::link`
- `matcher`, `reconcile`, `proposals`, `impact`, `views`, `search`, `filter`, `records`, `exporter`, `workspace`
- `demo`（`src/demo` の移植。サンプルリポジトリの生成）

`Workspace` は同期 API にする。解析は呼び出し側のスレッドで走り、進捗はコールバック、キャンセルは `AtomicBool` で行う。
イベント購読（TS の `ws.on`）はリスナーの `Vec<Box<dyn Fn>>` で持つ。

### otoro-server

`src/server/http.ts` の全ルートを同じパス・メソッド・JSON 形状で提供する。
`/api/events` は SSE。静的ファイルは `rust-embed` で `dist/web` をバイナリに埋め込む。
SQLite 接続は `Mutex<Workspace>` で共有し、解析は `spawn_blocking` で実行する。

### otoro-mcp

`src/mcp/server.ts` の 9 ツールを、同じ名前・説明・入力スキーマで提供する。stdio の JSON-RPC 2.0（`initialize`, `tools/list`, `tools/call`）を自前で実装する。

### otoro（バイナリ）

`src/cli/index.ts` のサブコマンドを同じ名前・オプション・既定値で提供する（`serve` が既定）。
`desktop` サブコマンドで tao + wry のウィンドウを開き、同じプロセス内で axum を起動する。
`.app` から起動されたとき（引数なし、かつ実行ファイルが `.app/Contents/MacOS` 内）は `desktop` として動く。
今の `desktop/src` の menu・pages・workspace はそのまま移し、`backend.rs` の Node 子プロセス起動を in-process 起動に置き換える。

## 互換性

- DB スキーマ、マイグレーション、`SCHEMA_VERSION` は変えない。
- コード由来の ID（`hash()` = SHA-1 の先頭 16 桁）は TS 版と同じ入力・同じ順序で計算する。既存 DB のレビュー結果と ID が一致しなければならないため。
- 並べ替えの互換に注意する。TS の `localeCompare` を使う箇所は ICU の照合順になるため、Rust 側で同等の比較関数を用意して TS 版と出力を突き合わせる。`<` 比較は UTF-16 コード単位順なので、非 BMP 文字を含む場合のみ差が出ることを許容する。
- `EXTRACTOR_VERSION` は `ts-extract/5` から `oxc-extract/1` に上げる。ファクトキャッシュは作り直されるが、ID が同じなのでオントロジーは保たれる。
- `parseErrors` の文言は TypeScript と一致しない。行と列の一致のみを求める。

## 削除するもの

- `src/`, `bin/`, `test/*.ts`, `tsconfig*.json`, `vitest.config.ts`
- `package.json` のランタイム依存（`@modelcontextprotocol/server`, `commander`, `typescript`, `zod`）と Node 向け scripts。`web/` のビルド用 devDependencies は残す。
- `desktop/`（`crates/otoro` に統合）
- `scripts/package-macos.mjs`, `scripts/dev-desktop.mjs`（Rust 版のパッケージスクリプトに置き換え）

## 容量対策（UI）

- フォントは `.woff2` のみ同梱する（fontsource の `.woff` を除外）。
- release プロファイルは `lto = true`, `codegen-units = 1`, `strip = true`, `opt-level = "s"`, `panic = "abort"`。

## 検証

1. 移植テスト: `test/unit.test.ts` と `test/acceptance.test.ts` の全ケースを Rust の統合テストに移す。
2. 差分比較: 移行中は TS 版を正解として残し、デモワークスペースに対して次の出力を両実装で比較するスクリプトを置く。
   - 各サンプルファイルの extract 結果（`version` と `parseErrors.message` を除く）
   - `/api/map`, `/api/model`, `/api/review`, `/api/concepts`, `/api/connections`, `/api/impact?id=...`, `/api/search?q=...`
   差分がゼロになってから TS 版を削除する。
3. スモーク: `otoro demo --no-serve`、`otoro serve` でブラウザ表示、`otoro mcp` に `tools/list` と `tools/call` を送る、`.app` を起動して UI が出る。
4. 容量: `.app` と `.dmg` のサイズを計測して README に記載する。

## 配布と CI

- `scripts/package-macos.sh` で web ビルド → `cargo build --release` → `.app` 組み立て → 署名 → `.dmg` → 公証。署名と公証の手順は現行スクリプトを流用する。
- CI は `cargo fmt --check`, `cargo clippy`, `cargo test`（ubuntu, macOS）と web のビルド。
- README（英日）とサイトの導入手順を「`.dmg` のダウンロード」「`cargo install --git`」に書き換え、Node 要件を削除する。

## リスク

- extract の細部（`getText` の空白、JSDoc の本文抽出、オーバーロードのまとめ方、インライン handler の命名）の再現が最大のリスク。差分比較で潰す。
- `localeCompare` の照合順。ASCII 以外の識別子で順序が変わると ID ではなく表示順だけが変わる想定だが、差分比較で確認する。
