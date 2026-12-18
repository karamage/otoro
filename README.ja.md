<div align="center">

<img src="docs/images/icon.svg" width="96" height="96" alt="大トロ (Otoro) ドメインオントロジーIDE アイコン" />

# 大トロ Otoro

**コードに埋もれた業務知識を、たどれる形に。**

大トロはTypeScriptのサービス群をGitオブジェクトから直接読み取り、業務概念・業務ルール・リポジトリ間のつながりを候補として提案するローカル完結型のドメインオントロジーIDE & MCPサーバーです。チームが確定した定義は、何度再解析しても消えません。

[![Website](https://img.shields.io/badge/docs-karamage.github.io%2Fotoro%2Fja-f2a0a6.svg)](https://karamage.github.io/otoro/ja/)
[![CI](https://github.com/karamage/otoro/actions/workflows/ci.yml/badge.svg)](https://github.com/karamage/otoro/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-a9c76e.svg)](LICENSE)
![Rust](https://img.shields.io/badge/built%20with-Rust-7db2e8.svg)
![MCP](https://img.shields.io/badge/MCP-stdio%20server-b892e0.svg)
![Local only](https://img.shields.io/badge/runs-100%25%20local-5cc2b5.svg)

**[日本語ページ](https://karamage.github.io/otoro/ja/)** &middot; **[English README](README.md)** &middot; **[English Website](https://karamage.github.io/otoro/)**

[はじめかた](#はじめかた) &middot; [できること](#できること) &middot; [MCP連携](#コーディングエージェントから使うmcp) &middot; [しくみ](#しくみ) &middot; [既存ツールとの違い](#既存ツールとの違い) &middot; [FAQ](#よくある質問)

![大トロのドメインモデル画面。TypeScriptサービスから抽出した業務概念を業務領域ごとに並べ、定義とコード根拠を表示](docs/images/ja-model.png)

</div>

## なぜ作ったか

マイクロサービスや複数リポジトリへ広がったコードベースでは、「注文確定とは何を指すのか」「どの業務ルールが守っているのか」「変えたらどのサービスに影響するのか」の答えが、ルート定義、ガード節、イベントのトピック、そして担当者の頭の中に散らばります。構成図は古くなり、Wikiは更新されず、コード検索で見つかるのは文字列であって業務の意味ではありません。

大トロは、ドメイン駆動設計（DDD）におけるユビキタス言語と実装のあいだをつなぐ小さなIDEです。

- **抽出する**: HTTPハンドラーやイベント購読からユースケース、ガード節から業務ルール、型からエンティティと値オブジェクト、トピックからドメインイベント、さらにリポジトリ同士を結ぶHTTPとイベントの契約を候補として取り出します。
- **人が決める**: 承認、改名、日本語・英語の別名追加、重複の統合、不要候補の却下を人の判断で行います。
- **覚えておく**: 再解析しても人の判断は上書きしません。確定した定義の根拠となるコードが変わると、その定義を「要再確認」にし、変更前と変更後の根拠を並べて見せます。
- **答える**: 業務概念を変えるとどのリポジトリのどこまで影響するのかを、経路ごとのファイルと行番号つきで示します。

すべて手元のマシンで動きます。大トロが読むのはGitオブジェクトだけです。解析対象のコードをチェックアウト・インストール・ビルド・実行することはなく、LLMのAPIキーも不要で、外部へは何も送りません。

## はじめかた

### macOS アプリ

**[macOS版 大トロをダウンロード（Apple Silicon、.dmg）](https://github.com/karamage/otoro/releases/latest)** · [リリース一覧](https://github.com/karamage/otoro/releases)

.dmg を開いて Otoro.app をアプリケーションフォルダへドラッグし、ランチャーで **Open Demo Workspace** を選びます。別途必要なのは `git` だけです。

大トロは Web IDE を埋め込んだ Rust のバイナリ1つで動きます。デスクトップアプリ、`otoro` CLI、MCP サーバーはすべて同じファイルです。
0.2 から Node.js ランタイムと日本語フォント（OS のものを使います）を同梱しなくなり、ダウンロードは約17分の1になりました。

| | 0.1.0（Node.js） | 0.2.1（Rust） |
| --- | ---: | ---: |
| .dmg のダウンロード | 68 MB | 3.9 MB |
| インストール後の Otoro.app | 164 MB | 7.5 MB |
| 実行中のプロセス | アプリ + Node.js サーバー | 1つ |

アプリに入っている CLI を使うには、`PATH` 上にリンクを張ります。

```sh
ln -s /Applications/Otoro.app/Contents/MacOS/otoro /usr/local/bin/otoro
```

### ソースから（macOS、Linux）

```sh
git clone https://github.com/karamage/otoro.git
cd otoro
npm ci && npm run build               # バイナリに埋め込む Web IDE をビルドします
cargo install --path crates/otoro     # otoro コマンドを入れます（macOS のウィンドウも使うなら --features desktop）
otoro demo                            # ~/.otoro/demo に5つのサンプルサービスを作り、IDEを開きます
```

ビルドには Rust（stable）と、Web IDE のビルド用に Node.js が要ります。実行時に必要なのは `PATH` 上の `git` だけです。

デモでは`storefront`・`orders`・`payments`・`warehouse`・`notifications`の5サービスを登録して解析し、人が行うようにいくつかの定義を確定します。そのあと`orders`のイベントのトピック名を変えるため、確定済みのつながりが「要再確認」に変わる様子を確認できます。

自分のリポジトリで使う手順は次のとおりです。

```sh
cd ~/work                                   # どこでも可。SQLiteワークスペースは ./.otoro に作られます
otoro init
otoro add ../storefront ../orders --host https://orders.internal --bus commerce
otoro analyze
otoro                                       # http://127.0.0.1:4649 が開きます
```

### macOS アプリのビルド

```sh
scripts/package-macos.sh            # dist-desktop/Otoro.app
scripts/package-macos.sh --dmg      # .dmg インストーラーも作る
otoro desktop --demo                # ソースビルド（cargo build --features desktop）からウィンドウを起動

# 配布用ビルド: Developer ID 署名 + 公証
OTORO_SIGN_IDENTITY="Developer ID Application: Your Name (TEAMID)" \
OTORO_NOTARY_PROFILE=<notarytool のキーチェーンプロファイル> \
  scripts/package-macos.sh --dmg
```

ウィンドウは `tao` + `wry`（WKWebView）製のネイティブシェルで、メニューバー、ワークスペース切替、フォルダ選択ダイアログ、JSON 書き出しと SQLite バックアップの保存ダイアログを備えています。ワークスペースは同じプロセスの中で、空いている localhost のポートから配信します。

## できること

### リポジトリ同士のつながりを地図にする

![大トロのリポジトリマップ画面。リポジトリ間のHTTP呼び出しとイベント契約、共有する業務概念を可視化](docs/images/ja-map.png)

矢印は2つのリポジトリ間のHTTPとイベントの契約をまとめたものです。実線は承認済み、破線は候補、黄色の点線は要再確認、ピンクの点線は同じ業務概念を実装しているリポジトリ同士を表します。矢印をクリックすると契約ごとの内訳とコード根拠を確認できます。

### レビューで説明できる横断影響範囲調査

![大トロの影響範囲調査画面。上流のHTTP呼び出し元と下流のイベント購読先を経路ごとのファイルと行番号つきで表示](docs/images/ja-impact.png)

「注文確定」や`confirmOrder`を起点に、承認済みのつながりをたどります。HTTPの呼び出し元、イベントの購読先、宣言された依存を1ホップごとの根拠つきで示します。未解決・未承認・要再確認の契約に依存している場合は「影響なし」と断定せず、その旨を表示します。

### 再解析しても消えない業務定義

![大トロの概念エディタ画面。人が書いた業務定義、解析器の提案、コミット固定のコード根拠を並べて表示](docs/images/ja-concept.png)

概念エディタでは、人が書いた定義と解析器の提案、根拠となるコードを並べて見られます。すべての変更は誰がなぜ行ったかとともに記録します。出自（直接抽出・推定・手動）、判断（候補・承認済み・却下）、鮮度（有効・要再確認）を別々に管理するため、コードの行が移動しただけで意味が変わった扱いにはなりません。

### 推測の山ではなく、レビュー待ちの列

![大トロのレビュー待ち画面。要再確認の確定項目を先頭に、接続候補と概念候補を根拠スコア順で表示](docs/images/ja-review.png)

要再確認になった項目を先頭に、接続候補、根拠の多い順の概念候補が続きます。キーボードでは`a`で承認、`r`で却下、`Enter`で詳細を開きます。

### そのほかの機能

- **⌘K横断検索**: 業務用語、別名（かな・漢字・英語・camelCase）、シンボル、HTTPパス、トピック、ファイルをまとめて検索できます。
- **コミット固定のコード表示**: 解析したコミットの原文をそのまま表示し、各行が支えている概念を左端に示します。過去コミットの代わりに現在の作業ツリーを見せることはありません。
- **分割表示・タブ・履歴移動**: 選択中要素のインスペクターと、日本語・英語のUI切替を備えています。
- **安全なJSON書き出し**: 原文・認証情報・絶対パスを含まない、スキーマバージョンつきJSONとして書き出せます。
- **1ファイルでのバックアップと復元**: ワークスペース全体を1ファイルに保存・復元できます。

## コーディングエージェントから使う（MCP）

`otoro mcp`は**Model Context Protocol（MCP / stdio）**でオントロジーを提供します。**Claude Code**や**Cursor**、**Windsurf**などのAIコーディングエージェントはコードを書き換える前に、用語の意味、適用される業務ルール、リポジトリをまたぐ変更の影響範囲を問い合わせられます。

### Claude Code

```sh
claude mcp add otoro -- otoro mcp -w /path/to/workspace/.otoro
```

### Cursor・Windsurf・汎用 `mcpServers` JSON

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

### 提供するMCPツール

| ツール | 答えること |
| --- | --- |
| `search_domain` | クエリに合う業務用語・別名（日英）・シンボル・HTTPパス・トピック |
| `get_concept` | 概念の定義・別名・業務ルール・実装・コード根拠 |
| `code_context` | 指定ファイルやシンボルが担っている概念とルール |
| `impact` | 概念やシンボルの呼び出し元・購読先・依存先（根拠つき） |
| `list_rules` | 業務ルールの一覧（概念や業務領域で絞り込み可） |
| `repository_map` | リポジトリとその間を結ぶHTTP・イベント契約 |
| `review_queue` | 要再確認と人の判断を待っている候補一覧 |
| `propose_concept`, `propose_relation` | 追加の提案。候補として登録され、承認するのは人だけです |

## しくみ

```
 Git オブジェクト (ls-tree, cat-file)       チェックアウト・ビルド・インストール・実行はしない
        │
        ▼
 ファイル単位の抽出 ───── blob SHA でキャッシュ ─────  TypeScript Compiler API、副作用なし
        │  シンボル・呼び出し・ルート・リクエスト・発行・購読・ガード・定数
        ▼
 リポジトリ内の結合          import と re-export を解決し、定数を URL テンプレートに畳み込む
        │
        ▼
 契約の照合                  HTTP: ホスト → サービス、メソッド + パステンプレート
        │                    イベント: 同じバス・同じトピック
        ▼
 提案の生成                  決定的で、理由を説明でき、日本語と英語に対応
        │
        ▼
 突き合わせ  ──────────────  人の判断が優先。根拠が変われば要再確認
        │
        ▼
 SQLite ワークスペース ──▶ Web IDE・CLI・MCP・JSON 書き出し
```

すべての事実はリポジトリ、コミット、パス、行範囲、空白の違いを無視した構文ハッシュを根拠として保持します。行が移動しても根拠は追従します。根拠のコードそのものが変わると、それに依存する概念・関係・接続が要再確認になり、新しいコードが古いコードの横に保存されます。

### TypeScript抽出器が認識するもの

| パターン | 例 |
| --- | --- |
| HTTPルート | Express / Koa風の`router.post("/orders/:id", handler)`、NestJSの`@Controller` + `@Post`、Next.jsの`app/**/route.ts`と`pages/api` |
| HTTPリクエスト | `fetch`、`$fetch`、`ofetch`、`axios`・`ky`・`http`クライアント、importした定数で組み立てたURL |
| ドメインイベント | bus・broker・pubsubらしい受け手への`publish`・`emit`、`subscribe`・`on`、ワイルドカードのトピック |
| 業務ルール | `if (条件) throw …`のガード節、`assert(…)`、`invariant(…)` |
| モデルの型 | exportされたクラス・インターフェース・型・enum（識別子があればエンティティ、不変なら値オブジェクト） |

静的に決められないもの（実行時に組み立てるURL、変数から来るトピックなど）は推測せず、理由とともに**未解決参照**に並べます。

## 既存ツールとの違い

| 観点 | Wiki・ドキュメント | コード検索 | 一般的なコードグラフ | 大トロ Otoro |
| --- | --- | --- | --- | --- |
| 業務用語・ユビキタス言語の管理 | 手動 | できない（文字列のみ） | 限定的 | **日英対応・人の承認つき** |
| コミット・行番号への根拠紐づけ | なし（古くなりやすい） | 検索時点のみ | あり | **blob SHA単位の構文ハッシュで追従** |
| リポジトリ間のHTTP・イベント契約照合 | 手描きの図 | 正規表現 | 単一リポジトリ中心 | **HTTPとイベントを決定的に照合** |
| 再解析時に人の判断を保持 | 対象外 | 対象外 | 再構築で上書き | **上書きせず変更箇所を要再確認へ** |
| AIコーディングエージェント連携（MCP） | 未検証の文章 | ノイズが多い | 構文情報のみ | **構造化オントロジーをMCPで提供** |

## 安全性

- `127.0.0.1`にだけバインドします。`Host`ヘッダーが異なるリクエストは拒否し（DNSリバインディング対策）、書き込みには独自ヘッダーを必須にし（CSRF対策）、UIは厳格なContent Security Policyで配信します。
- Gitはフック・`fsmonitor`・プロトコルヘルパーを無効にして呼び出します。リポジトリは読み取り専用で扱います。
- 秘密情報（`.env*`、鍵、認証情報）、依存パッケージ、生成物、シンボリックリンク、1 MBを超えるファイルは既定で除外し、除外理由を一覧で確認できます。
- テレメトリはありません。解析中にネットワークへ接続しません。

## CLI

```
otoro init                         ./.otoro にワークスペースを作る
otoro add <paths...>               リポジトリを登録（--host, --bus, --ref, --include, --exclude）
otoro analyze [repos...]           差分解析（--full ですべて抽出し直す）
otoro search <query>               用語・シンボル・パス・トピックを検索
otoro show <term>                  定義・ルール・実装・根拠を表示
otoro impact <term>                呼び出し元・購読先・依存先をたどる（--depth, --json）
otoro review                       判断待ちの一覧
otoro export -o ontology.json      スキーマバージョンつきで書き出す
otoro backup <file> / restore      1 ファイルでバックアップ・復元
otoro serve                        IDE を開く（既定のコマンド）
otoro mcp                          stdio で MCP サーバーを起動
```

## よくある質問

**LLMのAPIキーや外部サーバーへのコード送信は必要ですか？**
不要です。抽出、契約照合、変更検出はすべてTypeScript Compiler APIとローカルSQLiteによる決定的な静的解析で完結します。

**マルチレポ（マイクロサービス）とモノレポの両方で使えますか？**
使えます。複数の独立したGitリポジトリを登録することも、`--include`や`--exclude`で特定パスに絞って登録することもできます。

**`otoro analyze`を再実行すると、チームで書いた業務定義は消えますか？**
消えません。人の判断は解析結果と独立して保存します。行移動だけなら根拠が自動追従し、根拠コードが変わった場合のみ変更前後を並べて「要再確認」にします。

**AIコーディングエージェントが確定済みのオントロジーを勝手に書き換えることはありますか？**
ありません。`otoro mcp`経由のエージェントは確定済みの知識を参照でき、`propose_concept`や`propose_relation`で追加提案しても「候補」に入るだけです。承認するのは常に人です。

## 現状とこれから

大トロはまだ若いプロジェクトです。抽出・レビュー・記憶・追跡という中心の流れは一通り動き、受け入れテストで確認しています。今後の予定は次のとおりです。

- 対応言語の追加: Python、Go、Java / Kotlin
- コード以外の契約定義: OpenAPI、AsyncAPI、Kafka、gRPC
- 用語集の取り込みと書き出し、2つのコミット間のオントロジー差分
- 普段のエディタの行番号の横に概念を表示する拡張機能

提案やプルリクエストを歓迎します。[CONTRIBUTING.md](CONTRIBUTING.md)を参照してください。

## 開発

```sh
npm ci && npm run build      # Web IDE → dist/web（コンパイル時にバイナリへ埋め込みます）
cargo run -p otoro -- serve  # API と IDE（:4649、./.otoro を使用）
npm run dev                  # ホットリロードつきの Vite 開発サーバー（API へプロキシ）
cargo test --workspace       # 受け入れテストと単体テスト
cargo clippy --workspace --all-targets && cargo fmt --all
```

Cargo ワークスペースは4つのクレートからなります。解析エンジンは`crates/otoro-core`（UIやネットワークのコードを持ちません）、ローカルHTTP APIは`crates/otoro-server`、MCPサーバーは`crates/otoro-mcp`、`otoro`バイナリ（CLIとデスクトップウィンドウ）は`crates/otoro`です。ReactのUIは`web/`にあります。TypeScriptの構文解析には[oxc](https://oxc.rs)を使っています。

## 名前の由来

大トロはマグロでいちばん脂がのった、いちばん価値のある部位です。手間をかけてでも取り出したい部分という意味で、コードベースにとっての業務知識にあたります。

## ライセンス

[MIT](LICENSE)
