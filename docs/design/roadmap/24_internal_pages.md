# 内部ページ機構（about: の生成・リンク解決・傍受） [2026-8-29-egress-consent-android]

> 状態: 実3 検証済（§2 の engine 修理＝commit `3906604`＋テスト 2 本／`pagemin` 第 1 弾＝`cd37cef`・移設 `1ae6060`／Android 配線＝`890622a`・レビュー回収 `5f60c88`。**実機 KYV43 で内部ページの 5 択タップまで検証済**） · 最終更新: 2026-08-29 · SoT: このdoc
> **昇格予約**: 実装・検証済で ①[`architecture/01 §URL 解決`](../architecture/01_engine_pipeline.md) の**リンク契約**へ「内部生成ページ（基底パース不能）の `about:` href は verbatim に通す」を追記し、同 doc の「辿るのは http/https/file のみ」条項に「基底パース可能なページに適用。内部生成ページの `about:` 内部リンクは shell が傍受する例外」を明記 ②[`architecture/00 §クレート構成`](../architecture/00_overview.md) の crate 一覧へ `pagemin` を追記 ③[`GLOSSARY`](../GLOSSARY.md) の closure 台帳へ実施 closure（`egress-consent-android`／`internal-pages-shared`／`android-diagnostics`＝**追記済**）を載せ `pagemin` の在処を記す ④本 doc を撤去。
> **核心**: shell が自前生成して描く「内部ページ」（エラーページ・`about:network`・`about:cookies`・egress 同意）は、**engine のリンク解決契約の穴に落ちていて決定リンクがクリックできない**。この穴を engine 側で塞ぎ、ページ生成を **shell 共通の no_std crate `pagemin`** に集約する。
> 前提 doc: [`architecture/01`](../architecture/01_engine_pipeline.md)（URL 解決・リンク領域）・[`roadmap/21 §5`](21_site_policy.md)（egress 同意の 5 択）・[`roadmap/23`](23_request_spec.md)（再送リンク）。

## 1. 欠陥（実測・2026-08-29） [2026-8-29-egress-consent-android]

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

## 2. 修理方針 [2026-8-29-egress-consent-android]

**採用＝`engine::make_link` で「基底がパース不能 かつ href が `about:` 前置なら verbatim に通す」**（実装済＝commit `3906604`）。

- 実測で成立（基底 `about:egress` で links=2・href は `about:egress/allow` の verbatim）。**綴りの変更ゼロ**で
  既存 3 ページのリンクが同時に生き返る。
- 適用は `make_link` の navigate 枝のみ（`resolve_href` 自体は無改変）＝画像・動画の解決は挙動不変。
- **`about:` 前置に限定する理由（重要）**: [`architecture/01 §URL 解決`](../architecture/01_engine_pipeline.md) は
  「**辿るのは http / https / file のみ**（`mailto:`・`javascript:` 等の他スキームは無視）」を確定契約として
  持ち、その enforce の一端が現在の `Url::parse` フォールバックである。無条件に素通しすると内部ページ上で
  空 href・`javascript:`・`mailto:` まで `LinkArea` に載り、**契約 doc と実装が矛盾する**（`find_href` は
  リソース側と違って `data:`/`javascript:` を弾かない）。`about:` 限定なら scheme allowlist を壊さずに
  内部ページの穴だけを塞げる。
- **実 Web ページは経路を通らない**: 実文書の `final_url` は httpmin がパース済み `Url` の Display で
  組むため必ず再パース可能（`file://` も round-trip する）。∴ 基底 `None` になるのは **shell が自前生成して
  `parse_html` へ渡すページ**（内部ページ・エラーページ）に限られる。⚠️ ただし「`about:` に限られる」では
  ない——エラーページは**アドレスバーに打たれた生文字列**をそのまま基底に受け得る（host・Android 双方）。
  `about:` 限定フォールバックならその場合も従来どおり（相対 href は落ちる）で挙動不変。

**却下＝決定リンクの綴りを `about://egress/<decision>` にする**（core 改変ゼロ・実測でも byte 一致で成立）:

- 主軸の理由＝**engine 側で契約として明文化できないこと**。綴り規約は「内部ページを pagemin 経由で
  作る限り」しか守られず、**pagemin を経由しない将来の内部ページ**（別 shell・別用途・素の `parse_html`）に
  効かない。採用案は「内部生成ページの `about:` href は生きる」を **engine の契約として固定**でき、
  テストで守れる。
- 副次的に、既存 3 ページの href と shell の傍受 prefix（3 箇所）を全部書き換える必要があり変更点が多い。
  ※「トラップが残る」だけでは理由として弱い——ページ生成が `pagemin` 1 箇所に集約されれば手書きの
  余地は減るため。∴ 主軸は上記。

**再発防止**: ①engine 単体テストで契約を固定（基底パース不能ページの `about:` href は verbatim・
`javascript:`/空 href は従来どおり落ちる・実 Web ページは従来どおり絶対化）②内部ページを描いて
**リンクが hit できる**ことを見るテスト（「描ける」ではなく「押せる」を固定）。

**⚠️ 残余（今回やらない）**: 同一ページアンカー枝（`#foo`）は基底 `None` のときリンクを落とし続ける。
根拠コメント「同条件では navigate リンクも全滅するため対称」は本修理で**成立しなくなる**ため、
コメントを実態へ直し、`#` アンカーを持つ内部ページの対応は §5 backlog に残す（`make_link` は
`&Option<Url>` しか受けず生 `final_url` を持たないため署名変更が要る＝今回の範囲外）。

## 3. `pagemin`（shell 共通の内部ページ crate） [2026-8-29-egress-consent-android][2026-8-29-internal-pages-shared]

🔗依存: render-pipeline（`engine::escape_html`）; request-spec（`RequestSpec`/`to_curl`/`strip`/`apply_edit`）; http-state（`RequestRecord`/`CookieView`/`CookiePolicy`）; url（`Url::parse`＝操作キー抽出）

内部ページの HTML 生成と決定リンクのパースを **1 箇所**に集約する no_std crate。host（shell-host・Rust）と
Android（hal-android・Rust）の**両 shell が同じページを描く**ため、文言・選択肢・受け付ける綴りが drift しない。

- 第 1 弾（closure `egress-consent-android`）: `egress_consent_page`・`source_label`・`error_page_html`
  （**shell-host と hal-android で既に重複していた**）・`EGRESS_PREFIX`＋`EgressDecision::parse_suffix`
  （未知の綴りは `Cancel`＝安全側）。
- 第 2 弾（closure `internal-pages-shared`・2026-08-29 実施）: `network_page`・`cookies_page`＋
  **決定リンクの解釈と適用**（`ResendKind`/`parse_resend`/`apply_resend`・`parse_cookie_decision`/
  `COOKIE_POLICY_CHOICES`）＋一覧 URL と傍受 prefix の定数（`NETWORK_PAGE_URL`/`REQUEST_PREFIX`/
  `COOKIES_PAGE_URL`/`COOKIE_PREFIX`）＋操作キー抽出（`policy_host`）＋`merge_policy_hosts`。
  **ページ 1 つにつき 1 モジュール**（`egress`/`network`/`cookies`）に整理し、各モジュールが
  **URL 定数・HTML 生成・決定リンクのパース**を一緒に持つ形にした（生成と解釈が離れると片方だけ
  変わって silently ineffective になる）。移設は関数単位 diff で残差ゼロを立証、唯一の非機械的変更
  （cookie 決定リンクを `CookiePolicy::token()` から組む）は byte 同一をテストで固定。
  Android 側の配線は closure `android-diagnostics`（[`implement/36`](../../implement/36_android_diagnostics_plan.md)）。
- 第 3 弾（closure `shell-state-core`／`android-shell-state`・2026-08-29 実施）: `bookmarks_page`／
  `history_page`（＋確認ページ `history_clear_confirm_page`）と決定リンク（`about:bookmark/add`・
  `about:bookmark/remove/<idx>`・`about:history/clear`）。**「型の置き場」は新 no_std crate `shellmin`**
  （`Bookmark`/`HistoryRecord`/`ResourcePolicy`＝shell が持つ永続状態のモデル）で、`pagemin → shellmin` の
  辺を 1 本足した。⚠️ **確認ページは決定 prefix の下に置かない**（`about:history-clear` はページ・
  `about:history/clear` が決定）——確認ページを決定にすると傍受ハンドラが自分自身へ再ナビして
  無限再帰する（[`implement/37 §8.1`](../../implement/37_shell_state_android_plan.md)）。
  操作キー抽出（旧 `pagemin::policy_host`）は `shellmin::site_key` へ一本化した。
- 依存方向は `pagemin → engine / httpmin / fetchmin / urlmin / shellmin`。shell-host・hal-android はどちらも
  この 4 つへ既に（直接または再エクスポート経由で）依存しているので **新規の依存辺は増えない**
  （新規辺は `shell-host → pagemin`・`hal-android → pagemin` の 2 本のみ）。逆流も循環も無い。

## 4. 検証計画 [2026-8-29-egress-consent-android]

1. engine 単体: 基底パース不能ページの **`about:` href が verbatim**・空/`javascript:` は落ちる・**実 Web ページ（基底あり）の相対リンクは従来どおり絶対化**（非退行）。
2. pagemin 単体: 各ページの生成（決定リンクの綴り・エスケープ）・`parse_suffix` の全分岐と未知→Cancel。
3. shell-host: **宣言済みの意図的変更 1 点**（`handle_egress_decision` の引数型を `&str`→`EgressDecision`）を逆正規化した上で**残差ゼロ**（移設の立証・DEVELOPMENT §5.5）。
4. hal-android: 同意ページを render して**5 本のリンクが hit できる**。
5. 実機（KYV43）: 同意 5 択をタップして踏み切る（[`implement/35 §4`](../../implement/35_egress_consent_android_plan.md)）。

## 5. backlog（本 doc の範囲外） [2026-8-29-egress-consent-android]

- `urlmin` に opaque scheme（`scheme:opaque-part`）を導入する案——`resolve` 契約の再設計が必要で、
  cache キー・cookie domain・egress 分類（すべて `Url` を受ける）へ波及する。今回は不要（採用案＝make_link の about: 限定フォールバックで足りる）。
- **内部ページの `#` アンカー**（基底パース不能ページでは同一ページアンカーが落ちる＝§2 の残余）。
- 内部ページの体裁（CSS・ボタン風の見た目）。現状は素の `<ul><li><a>`。
- `about:` ページの一覧（`about:about`）とヘルプ。
