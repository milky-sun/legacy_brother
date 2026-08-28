# 内部ページ機構（about: の生成・リンク解決・傍受） [2026-8-29-internal-pages]

> 状態: 設2 設計議論中（欠陥の実測は完了・修理方針は独立設計レビューへ） · 最終更新: 2026-08-29 · SoT: このdoc
> **昇格予約**: 実装・検証済で ①[`architecture/01 §URL 解決`](../architecture/01_engine_pipeline.md) の**リンク契約**へ「内部生成ページ（基底パース不能）は href を素通しする」を追記 ②[`architecture/00 §クレート構成`](../architecture/00_overview.md) の crate 一覧へ `pagemin` を追記 ③本 doc を撤去。
> **核心**: shell が自前生成して描く「内部ページ」（エラーページ・`about:network`・`about:cookies`・egress 同意）は、**engine のリンク解決契約の穴に落ちていて決定リンクがクリックできない**。この穴を engine 側で塞ぎ、ページ生成を **shell 共通の no_std crate `pagemin`** に集約する。
> 前提 doc: [`architecture/01`](../architecture/01_engine_pipeline.md)（URL 解決・リンク領域）・[`roadmap/21 §5`](21_site_policy.md)（egress 同意の 5 択）・[`roadmap/23`](23_request_spec.md)（再送リンク）。

## 1. 欠陥（実測・2026-08-29） [2026-8-29-internal-pages]

`urlmin::Url::parse` は `"://"` を必須とする。∴ `about:egress` のような **authority を持たない内部 URL は
パース不能**で、engine の link 収集は基底 `None` になる。`resolve_href` は基底 `None` のとき
`Url::parse(href)` しか試さないため、`about:egress/allow` も（`://` が無く）`None` になり、
`make_link` が `?` で**リンクごと落とす**。

repo 外に engine を path 依存させた使い捨てプローブでの実測:

| `parse_html` の基底 | `<a href="about:egress/allow">` の帰結 |
|---|---|
| `about:egress` | **`Frame.links` が 0 本**（リンクが消える） |
| `http://internal.invalid/egress` | `http://internal.invalid/about:egress/allow`（誤った絶対化） |
| `about://egress`（authority あり） | パース可能・href は verbatim に残る |

**影響（host・実装済みと称してきた UI 導線）**:

- `about:egress` の同意 5 択（[`roadmap/21 §5`](21_site_policy.md)）
- `about:network` の再送リンク `about:request/*`（[`roadmap/23 §4.4`](23_request_spec.md)）
- `about:cookies` の per-host 可否リンク `about:cookie/*`（[`roadmap/21 §4`](21_site_policy.md)）

いずれも**アドレスバー直打ちでしか到達できなかった**（キーボード導線はページを開くだけ）。
Android は tap しか入力手段が無いため、この穴のままでは同意 UI が原理的に成立しない。

## 2. 修理方針 [2026-8-29-internal-pages]

**採用（A）＝`engine::make_link` で「基底がパース不能なら href を素通し」する。**

- 実測で成立（基底 `about:egress` で links=2・href は verbatim）。**綴りの変更ゼロ**で既存 3 ページの
  リンクが同時に生き返る。
- 適用は `make_link` のみ（`resolve_href` 自体は無改変）＝画像・動画の解決は挙動不変。
- 実 Web ページ（基底パース可能）はこの経路を通らない＝挙動不変。基底パース不能は内部生成ページに限られる。

**却下（B）＝決定リンクの綴りを `about://egress/<decision>` にする**（core 改変ゼロ・実測でも成立）:
「内部ページに `about:foo/bar` と書くとリンクが黙って消える」トラップが**生きたまま**残り、次に内部ページを
足す作者が同じ穴に落ちる。本プロジェクトが繰り返し正典化してきた *silently ineffective* の再生産になる
（[`DEVELOPMENT §4.1`](../DEVELOPMENT.md)）。加えて既存 3 ページの href と shell の傍受 prefix を全部
書き換える必要があり、(A) より変更点が多い。

**再発防止**: ①engine 単体テストで契約を固定（基底パース不能ページの href は verbatim）
②内部ページを描いて**リンクが hit できる**ことを見るテスト（「描ける」ではなく「押せる」を固定）。

## 3. `pagemin`（shell 共通の内部ページ crate） [2026-8-29-internal-pages]

🔗依存: render-pipeline（`engine::escape_html`）; request-spec（`RequestSpec`/`to_curl`）

内部ページの HTML 生成と決定リンクのパースを **1 箇所**に集約する no_std crate。host（shell-host・Rust）と
Android（hal-android・Rust）の**両 shell が同じページを描く**ため、文言・選択肢・受け付ける綴りが drift しない。

- 第 1 弾（closure `egress-consent-android`）: `egress_consent_page`・`source_label`・`error_page_html`
  （**shell-host と hal-android で既に重複していた**）・`EGRESS_PREFIX`＋`EgressDecision::parse_suffix`
  （未知の綴りは `Cancel`＝安全側）。
- 第 2 弾（Android の診断 UI closure）: `network_page`・`cookies_page`。shell 固有型（`Bookmark`・
  `HistoryRecord`）に依存する `bookmarks_page`/`history_page` は、型の置き場を決めてから。
- 依存方向は `pagemin → engine / httpmin` で、shell-host・hal-android はどちらも既に engine 依存＝
  **新規の依存辺はゼロ**・逆流も循環も無い。

## 4. 検証計画 [2026-8-29-internal-pages]

1. engine 単体: 基底パース不能ページの href が verbatim・実 Web ページ（基底あり）は従来どおり絶対化。
2. pagemin 単体: 各ページの生成（決定リンクの綴り・エスケープ）・`parse_suffix` の全分岐と未知→Cancel。
3. shell-host: 既存テストが残差ゼロで通る（移設の立証）。
4. hal-android: 同意ページを render して**5 本のリンクが hit できる**。
5. 実機（KYV43）: 同意 5 択をタップして踏み切る（[`implement/35 §4`](../../implement/35_egress_consent_android_plan.md)）。

## 5. backlog（本 doc の範囲外） [2026-8-29-internal-pages]

- `urlmin` に opaque scheme（`scheme:opaque-part`）を導入する案——`resolve` 契約の再設計が必要で、
  cache キー・cookie domain・egress 分類（すべて `Url` を受ける）へ波及する。今回は不要（§2-A で足りる）。
- 内部ページの体裁（CSS・ボタン風の見た目）。現状は素の `<ul><li><a>`。
- `about:` ページの一覧（`about:about`）とヘルプ。
