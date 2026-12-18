# Graphify 調査メモ

[README に戻る](../README.ja.md) ｜ 調査日 2026-12-17

対象は [Graphify-Labs/graphify](https://github.com/Graphify-Labs/graphify/tree/08d047a1e1e3f6fb7369e866bc8e335aeb48feb3) の公開コード。ブランチ `v8`、コミット `08d047a1e1e3f6fb7369e866bc8e335aeb48feb3`、[パッケージ版 0.9.130](https://github.com/Graphify-Labs/graphify/blob/08d047a1e1e3f6fb7369e866bc8e335aeb48feb3/pyproject.toml#L1-L8) を参照した。ホスト版の機能や性能は評価範囲外。

## 1. 結論

Graphify のリポジトリ別解析、未解決参照の保存、統合時の再照合を参考にする。大トロでは、それに加えて **HTTP とイベントの契約照合**、**業務概念の定義とレビュー履歴の永続化**を実装する。Graphify の採用自体は未決定。初版では解析器の交換ができるよう、解析結果と人が管理するオントロジーを別々に保存する。

## 2. 調査で確認した設計

| 着眼点 | 公開コードで確認した動作 | 大トロへの反映案 |
|---|---|---|
| 構造の抽出 | [設計](https://github.com/Graphify-Labs/graphify/blob/08d047a1e1e3f6fb7369e866bc8e335aeb48feb3/ARCHITECTURE.md) と [extract](https://github.com/Graphify-Labs/graphify/blob/08d047a1e1e3f6fb7369e866bc8e335aeb48feb3/graphify/extract.py#L13227-L13278) ではファイルごとの抽出後に参照を解決する。未変更ファイルの情報も解決に使える | 解析ルートを明示し、差分解析でも変更のない相手を照合対象に含める |
| 根拠と互換性 | [validate](https://github.com/Graphify-Labs/graphify/blob/08d047a1e1e3f6fb7369e866bc8e335aeb48feb3/graphify/validate.py#L1-L105) は出典、参照先、抽出・推定・曖昧の区分などを検証する。[export](https://github.com/Graphify-Labs/graphify/blob/08d047a1e1e3f6fb7369e866bc8e335aeb48feb3/graphify/export.py#L615-L640) は形式と生成元の版を保存する | 出典にコミットと範囲を追加する。推定方法と人による承認を独立して記録する |
| 一括統合 | [merge-graphs](https://github.com/Graphify-Labs/graphify/blob/08d047a1e1e3f6fb7369e866bc8e335aeb48feb3/graphify/cli.py#L4065-L4174) はリポジトリ単位で ID を分け、方向情報を保持しつつ単純無向グラフに揃えて合成する | 表示名の変更に耐える永続 ID を使う。同じ二点間の複数の関係と方向をそのまま保存する |
| 継続的な更新 | [global_add](https://github.com/Graphify-Labs/graphify/blob/08d047a1e1e3f6fb7369e866bc8e335aeb48feb3/graphify/global_graph.py#L96-L192) は入力ハッシュでスキップを判定し、対象の旧データを除いてから差し替え、メンバー呼び出しを再解決する | 更新単位をリポジトリとし、他リポジトリに残った参照も再評価する。人の判断は差し替え対象から外す |
| 型の一致 | [cross_repo_types](https://github.com/Graphify-Labs/graphify/blob/08d047a1e1e3f6fb7369e866bc8e335aeb48feb3/graphify/cross_repo_types.py#L32-L75) は名前空間と名前が一致する別リポジトリの型宣言に推定の `same_type_as` を付け、両方の宣言を残す | 同名の型を業務上同一と決めつけない。片側だけ変わったときも両方の定義を比較できるようにする |
| 未解決の呼び出し | [cross_repo_calls](https://github.com/Graphify-Labs/graphify/blob/08d047a1e1e3f6fb7369e866bc8e335aeb48feb3/graphify/cross_repo_calls.py#L242-L368) は保留中の受信型・メソッド名などを使い、言語と候補数を検査して推定の呼び出しを再生成する。言語別の例外もある | HTTP の宛先や購読先がまだ未登録でも参照を残す。候補が複数なら選択の根拠を利用者に提示する |
| 影響調査 | [affected](https://github.com/Graphify-Labs/graphify/blob/08d047a1e1e3f6fb7369e866bc8e335aeb48feb3/graphify/affected.py#L383-L482) は対象の関係を選んで依存元をたどる | 呼び出し元とイベント配信先ではたどる方向が異なる。関係別に探索方向を定義する |

一括統合と継続更新には差がある。確認した版の `merge-graphs` は共有型とメンバー呼び出しの両方を照合する。`global_add` はこのうちメンバー呼び出しの照合を直接呼ぶ。大トロでは初回と更新で同じ照合処理を使い、登録順に依存しないことを検証する。

## 3. 横断処理のテスト

一時ディレクトリで Python 3.13.1、NetworkX 3.6.1、pytest 9.1.1、tree-sitter 0.25.2 と各言語の文法パッケージを使い、以下の上流テストを実行した。

- [グラフ統合](https://github.com/Graphify-Labs/graphify/blob/08d047a1e1e3f6fb7369e866bc8e335aeb48feb3/tests/test_merge_graphs_cli.py) で同名ディレクトリ、方向の保持、削除後の統合などを確認。
- [共有型](https://github.com/Graphify-Labs/graphify/blob/08d047a1e1e3f6fb7369e866bc8e335aeb48feb3/tests/test_cross_repo_shared_types.py) で異なる名前空間や片側の定義変更を確認。
- [メンバー呼び出し](https://github.com/Graphify-Labs/graphify/blob/08d047a1e1e3f6fb7369e866bc8e335aeb48feb3/tests/test_cross_repo_member_calls.py) と [外部型の誤接続防止](https://github.com/Graphify-Labs/graphify/blob/08d047a1e1e3f6fb7369e866bc8e335aeb48feb3/tests/test_cross_repo_external_call_guards.py) で曖昧な候補、再実行、呼び出し先の消滅、言語の不一致などを確認。

**結果は 77 件成功、失敗・スキップ各 0 件、警告 13 件。** 同一プロセスで解析ルートを切り替えるとキャッシュの高速化が効かなくなる場合があるという[警告](https://github.com/Graphify-Labs/graphify/blob/08d047a1e1e3f6fb7369e866bc8e335aeb48feb3/graphify/cache.py#L400-L418)が出た。Graphify を組み込む場合はリポジトリごとに解析プロセスを分ける。上流の全テストや大トロのテストを実行した数値ではない。

## 4. 小規模実験「注文確定から在庫引当まで」

以下は調査用に作成した架空の TypeScript 断片。各ディレクトリを独立した解析ルートとし、ネットワークやサービスへの接続、コードの実行は行っていない。

**storefront/index.ts**

```ts
export async function checkout() {
  await fetch("https://orders.example.test/orders/confirm", {method: "POST"});
}
```

**orders/index.ts**

```ts
export class Order {
  constructor(public paid: boolean) {}
}
export function confirmOrder(order: Order) {
  if (!order.paid) throw new Error("payment required");
  bus.publish("orders.confirmed.v1", order);
}
router.post("/orders/confirm", confirmOrder);
```

**warehouse/index.ts**

```ts
export function reserveStock(event: unknown) {
  inventory.reserve(event);
}
bus.subscribe("orders.confirmed.v1", reserveStock);
```

### 手順と結果

1. ルート別のプロセスで `extract([root / "index.ts"], cache_root=root / "graphify-out", root=root, parallel=False)` を呼ぶ。
2. 上流の[テスト用出力処理](https://github.com/Graphify-Labs/graphify/blob/08d047a1e1e3f6fb7369e866bc8e335aeb48feb3/tests/test_cross_repo_member_calls.py#L465-L495)にならい、各結果の `nodes` と `edges` をそれぞれ `nodes` と `links` に入れ、`directed=false`、`multigraph=false`、`graph={}` として JSON に保存する。
3. `python3 -m graphify merge-graphs` に 3 ファイルを渡す。両端の ID の `::` より前が異なる辺を横断関係として数える。

| 観測項目 | 結果 |
|---|---|
| ノード | 8 件。ファイル 3、関数 3、クラス 1、コンストラクタ 1 |
| 関係 | 5 件。`contains` 2、`method` 1、`indirect_call` 2 |
| リポジトリ間の関係 | 0 件。この入力と抽出手順では HTTP とイベントの対応を得られなかった |

この結果は上記の断片と抽出経路に限る。LLM による意味抽出は試していない。大トロの仕様では、ホストとサービスの対応、バスの識別子を設定した上で、上記から **HTTP 1 件とイベント 1 件**を提案できることを目標にする。支払条件の意味は別途レビューする。
