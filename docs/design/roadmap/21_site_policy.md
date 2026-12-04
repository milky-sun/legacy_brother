# 細粒度ポリシー層 — per-site の cookie/egress/自動取得をユーザー制御 [2026-7-22-site-policy]

> 状態: 実3 検証済（§7 の 3 phasing〔autofetch-policy・cookie-policy・egress-consent〕を host と Android で実装・テスト済、Android は実機 KYV43 で検証済〔T-09・2026-12-05〕。§7 の範囲外 5 件〔PSL・SameSite 判定・消去 UI・恒久 redirect の egress キャッシュ・追跡 param の denylist 拡張〕は未実装のまま。Repo 接地は T-14） · 最終更新: 2026-12-05 · SoT: このdoc（architecture 昇格は T-14）
> **核心**: [`DEVELOPMENT §1.2②`](../DEVELOPMENT.md)「制御はユーザー・細粒度」の実装。**shell 層に per-site ポリシー plane（Status として永続）**を置き、既存のチョークポイント——fetchmin の cookie jar hook・httpmin の redirect hop・engine の `load_all_images`——でエンフォースする。ポリシー**評価**は no_std 純ロジック（fetchmin 内）、ポリシー**状態・永続・UI・同意ダイアログ**は shell、**crates/engine は無改変**。egress 同意（次ホストへ運ぶ cookie/param を提示し go/no-go/データ除去）は **fetch 内で対話ブロックせず「gate して shell へ差し戻し→ユーザー選択→再取得」の非対話ラウンドトリップ**（[`architecture/01 §9`](../architecture/01_engine_pipeline.md) の lazy 取得と同型）で行う。
> **便益**: (1) T-08（location 強制遷移 / meta refresh＝自動 egress）と T-11 の cookie 追跡分（[`roadmap/19 §1`](19_threat_hardening.md)・JS 非依存で今も live な (C)）を、自作ブラウザのチョークポイント所有で根本から塞ぐ（[`roadmap/19 §3`](19_threat_hardening.md)）。(2) A2 の「全取得トグル」を per-site 永続化し再訪時のクリック手間を消す（[`architecture/01 §9`](../architecture/01_engine_pipeline.md)）。(3) JS 導入時（[`roadmap/19 §7`](19_threat_hardening.md)）の効果ゲート②「egress はポリシー同意」の enforce 点を前倒しで確立する。
> **昇格先予約**: 設計確定・実装・検証後に [`architecture/00 §shell 層`](../architecture/00_overview.md)（ポリシー plane の責務）＋[`architecture/02 §Net/§HTTP 状態層`](../architecture/02_hal_contract.md)（enforce 点の契約・NetError 追加）へ吸収。closure（実装時に §7 の粒度で）を [`GLOSSARY`](../GLOSSARY.md) へ。
> 前提 doc: [`DEVELOPMENT §1.2`](../DEVELOPMENT.md)（設計原則＝法律・②細粒度制御）・[`roadmap/19`](19_threat_hardening.md)（§1 T-08/T-11・§3 哲学軸2・§5.3 ポリシー層スケッチ・§7 JS wiring）・[`architecture/02 §5`](../architecture/02_hal_contract.md)（HTTP 状態層＝cookie/redirect の実在場所・**§6 の意図的逸脱が本 doc の直接の前提**）・[`architecture/01 §9`](../architecture/01_engine_pipeline.md)（全取得トグル・lazy 取得の差し戻しパターン）。

## 1. 課題と現状 [2026-7-22-site-policy]

現状、取得・cookie・redirect のチョークポイントは実装済みだが、**すべて非対話・グローバル**で、ユーザーの per-site 制御が無い:

- **cookie**: `fetchmin`（[`architecture/02 §5.4`](../architecture/02_hal_contract.md)）が RFC 6265 サブセットで受理・送出する。hal-host は配線済み（`crates/hal-host/src/net.rs:24` の `jar: RefCell<fetchmin::Jar>`）、**hal-android は未配線**（`crates/hal-android/src/net.rs:7-8`＝bare `httpmin::fetch`・cookie/cache は通らない）。**どの cookie を誰に送るかをユーザーが site 単位で選ぶ手段が無い**。third-party（サブリソース応答の `Set-Cookie`）も現状受理する（[`architecture/02 §5.5`](../architecture/02_hal_contract.md)）。
- **redirect（egress）**: `httpmin::fetch_with` の hop ループ（`crates/httpmin/src/lib.rs`・`MAX_REDIRECTS=10`）で**完全自動追従**する。cross-site へ cookie を運ぶ／追跡パラメータ付き／`meta refresh` 相当の自動遷移でも、ユーザーは介在できない（T-08＝自動 egress）。**redirect の hop は httpmin の内側で完結し、engine/shell からは不可視**——最終 URL（`hal::Response::final_url`）しか見えない。∴ egress 同意は engine/shell 境界では掛けられず、fetch の通り道（fetchmin/httpmin/Net 実装）でしか掛けられない。
- **自動取得**: A2（[`architecture/01 §9`](../architecture/01_engine_pipeline.md)）は engine API `Engine::load_all_images`（engine `lib.rs:326`）を用意済みだが、**全取得トグルの UI は未実装**——インタラクティブ shell-host（`crates/shell-host/src/main.rs`）の `Request` enum（`:67`）に `load_all_images` 呼び出しは無く（実装済みは per-image tap-to-load＝`LoadImage`・`:77`）、`load_all_images` の非 test 呼び出しは CLI 開発ツール `examples/render_fixture.rs:41` のみ。旧 roadmap/20 自身が「全取得トグルの Android UI（A3 併せ）」を未了 follow-up と明記（`旧 roadmap/20:77`）。∴ 本層は「揮発トグルの拡張」ではなく **トグル UI を host/Android とも新規作成し per-site 永続を載せる**（engine API は既存で正しい）。**per-site の記憶は A3 送り**と 3 箇所で明記（`architecture/01 §9,§4,§6`）。

**鉄律の制約**（[`DEVELOPMENT §1.1/§1.2`](../DEVELOPMENT.md)）:

- `hal::Net::fetch(&self, url: &str)` は **URL 以外の文脈を持たない**（`crates/hal/src/lib.rs:36`）。「画像だけ block」「first-party だけ cookie 送出」「これは top-level ナビか sub-resource か」は trait 面からは判別できない。**これは [`architecture/02 §5.5`](../architecture/02_hal_contract.md) が SameSite/third-party 判定を保留した理由と同根**（first-party 文脈を入れると `Net::fetch(url)` の trait 面変更＝engine 改変が波及）。本 doc の中心的な設計課題はこの制約を engine 無改変のまま回避すること。
- ポリシー**状態**（per-site の記憶）は「セッションを跨ぐ可変状態＋OS 永続化」であり、engine（no_std 純粋計算・ナビ状態非保持）には置けない。shell の責務（`architecture/00 §shell 層:39`）。
- ポリシー**評価**（「この遷移は自動許可か gate か」の決定関数）は純関数として書けるので no_std core（fetchmin）に置ける。engine には置かない（engine はパイプライン統合でナビ/ポリシーを持たない）。

## 2. 方式 — egress 同意の掛け方（中心課題） [2026-7-22-site-policy]

cookie 可否と自動取得は既存フックへの gate 追加で素直に済む（§4・§6）。設計の核心は**対話的な egress 同意**をどう掛けるか。3 案:

| 案 | 内容 | 判定 |
|---|---|---|
| A. 同期コールバック | httpmin の redirect ループから shell の UI へ同期 callback し、ユーザー応答まで hop をブロック | **却下**。worker スレッド（[`roadmap/10`](10_async_fetch.md)）／Android engine thread が Java UI 応答を**同期待ち**＝ANR/デッドロックリスク。no_std の httpmin が UI trait を持つ倒錯（鉄律違反）。 |
| B. 事前ポリシーのみ（対話なし） | shell が per-site ポリシーを事前設定・hop は非対話で auto/deny/strip | **部分採用**（サブリソース・§5）。だが top-level で「go/no-go/データ除去」の第三選択肢を初回に提示できず、backlog の要求（提示して選ばせる）を満たさない。 |
| C. gate-and-return ラウンドトリップ | 事前ポリシーで良性 hop は自動追従。gate 該当 hop で httpmin が**停止**し、fetchmin が egress context を Net 実装に記録して `NetError::EgressBlocked` を返す。shell が getter で context を回収→ダイアログ→決定を per-site ポリシー＋one-shot 許可に反映して**再ナビ**。 | **採用**。fetch は非対話・同期のまま。engine 無改変（NetError 追加 variant を opaque 伝播）。trait 面は additive のみ。Android も full round-trip ゆえ ANR 回避。lazy 取得の「危険をやらず差し戻し→ユーザー操作で再取得」（[`architecture/01 §9`](../architecture/01_engine_pipeline.md)）と同型。 |

**案 C を採用**。既存の `HostNet::set_force_revalidate`（`crates/hal-host/src/net.rs:43`＝shell が Net 実装内状態を setter で駆動・trait 面不変）が前例。ポリシー駆動・context 回収は Net 実装の inherent メソッドで行い、**hal::Net trait への変更は `NetError::EgressBlocked`（Copy・payload なし・シグナルのみ）の 1 variant 追加だけ**。engine は NetError を opaque に `LoadError::Net` へ wrap する（`crates/engine/src/lib.rs:154`）ため、variant 追加で engine ロジックは無改変（recompile のみ）。context の rich data は Net 実装内 `RefCell<Option<EgressGate>>` に置き、shell（`HostNet` を具象で保持＝`crates/shell-host/src/main.rs:134`）が inherent getter `take_pending_egress()` で回収する。

## 3. ポリシー plane と粒度 [2026-7-22-site-policy]

ユーザー可編集の per-site ポリシーを 3 軸で持つ。**site キー = 登録ドメイン（eTLD+1）が理想だが PSL 不採用（[`architecture/02 §5.5`](../architecture/02_hal_contract.md)）ゆえ host ベース近似**（§5 で誤分類の安全側デグレードを規定）。

| 軸 | per-site 値（既定） | enforce 点 | 永続 |
|---|---|---|---|
| **cookie** | `Allow`（既定・現挙動維持）／`Deny`／`SessionOnly` | fetchmin jar hook（§4） | fetchmin `StateStore` |
| **egress** | `Prompt`（既定）／`AlwaysAllow`／`AlwaysStrip`／`Block` | httpmin redirect hop（§5） | fetchmin `StateStore` |
| **auto-fetch** | `Placeholder`（既定）／`All` | engine `load_all_images`（呼び手 shell・§6） | shell `Storage` |

> **auto-fetch 軸の拡張**: この二値（Placeholder/All）は [`roadmap/22`](22_resource_filter.md)（リソース・フィルタ）で **per-site の種別ごと取得ゲート（候補 manifest＋URL blacklist＋Android overlay パネル）へ具体化・拡張**する。本 §6 の `autofetch-policy`（実装済）はその前身。cookie/egress は本 doc が SoT のまま。

**永続の置き場所を 2 つに分ける**（phasing の独立性のため）:

- **cookie/egress ポリシー**＝fetch 時に fetchmin/httpmin 内で必要 → fetchmin `StateStore`（[`architecture/02 §5.3`](../architecture/02_hal_contract.md) の `get/put/remove` 最小 trait）にキー `policy` で行指向 blob（cookies.txt 同型・[`architecture/02 §5.4`](../architecture/02_hal_contract.md) の永続書式に倣う）。Net 実装が構築時に 1 回ロード（jar と同じ流儀・`net.rs:33`）。
- **auto-fetch ポリシー**＝shell が navigate 前後に参照（fetchmin は関与しない）→ shell の `hal::Storage`（ブックマーク/履歴と同じ層・キー例 `autofetch_sites`）。**fetchmin infra に一切依存しない**ため §7 の初手 closure として独立実装できる。

> 将来 cookie/egress/auto-fetch を 1 つの policy store に統合する余地はあるが、**phasing の独立性（初手が fetchmin 未配線の Android でも動く）を優先**して当面 2 store とする。統合は消去 UI（§7 backlog）着手時に再訪。

既定は「未登録 site＝安全側デフォルト」（cookie=Allow〔現挙動〕・egress=Prompt・auto-fetch=Placeholder）。ポリシー未設定でも回帰が出ないこと（cookie/redirect 素通し）を検証の非回帰条件にする（§8）。

## 4. cookie 細粒度ポリシー [2026-7-22-site-policy]

`fetchmin::Jar` は httpmin の `CookieJar` trait（`cookie_header(&Url)->Option<String>` / `store(&Url, set_cookie_value)`・[`architecture/02 §5.3`](../architecture/02_hal_contract.md)）を実装し、hop ごとに送出先 URL で引き直される。**この URL 引数が per-site 判定の文脈になる**（trait 面変更不要）:

- `cookie_header`: 対象 host のポリシーが `Deny` なら **`None` を返す**（送出しない）。`SessionOnly` は送出はするが永続 cookie を作らせない（下記）。`Allow` は現挙動。
- `store`: 対象 host が `Deny` なら **no-op**（`Set-Cookie` を受理しない）。`SessionOnly` は受理するが永続化しない（プロセス終了で消える・[`architecture/02 §5.4`](../architecture/02_hal_contract.md) の session cookie 扱いへ強制ダウングレード）。
- ポリシー lookup は host→登録ドメイン近似（§3・§5）。jar は policy テーブルへの参照を構築時に受け取る（`load_jar` と同経路・`net.rs:33`）。

**third-party cookie（サブリソースの `Set-Cookie`）の per-site 制限は phase-3 の stretch**: 正しくやるには first-party 文脈が要り、まさに [`architecture/02 §5.5`](../architecture/02_hal_contract.md) が保留した trait 面課題。§5 の one-shot 文脈フラグ（top-level か否か）を流用すれば「top-level 応答の Set-Cookie のみ受理」まで近似できるが、精緻な third-party 判定は POST 対応時（architecture/02 §5.5 の再訪期限）に SameSite 判定と一体で行う。本 doc では per-origin allow/deny/session を主眼とし、third-party 制限は backlog へ送る。

## 5. egress 同意（redirect gate） [2026-7-22-site-policy]

### 分類（fetchmin 内の純ロジック・`fetchmin::policy`）

各 redirect hop で `from_url→to_url`・運ぶ cookie 名・追跡パラメータを見て verdict を出す純関数。**入力の供給元**: 「その hop で `to_url` へ載る cookie 名」は分類器が jar 状態を読むのでなく、既存の jar（`cookie_header(&Url)`・[`architecture/02 §5.3`](../architecture/02_hal_contract.md)・`httpmin` の CookieJar hook）が hop ごとに算出した結果を hop context として分類器へ渡す（純ロジックは jar に依存しない）。追跡パラメータは `to_url` のクエリから分類器自身が denylist 照合で抽出:

- **Auto（自動追従）**: 良性遷移——同一登録ドメイン内 ∧ 新規 cookie を別ホストへ運ばない ∧ 追跡パラメータ無し。HTTP→HTTPS 昇格・末尾スラッシュ・www 正規化・同一サイト内 302 ログイン等。
- **Strip（データを外して追従）**: 追跡パラメータを除去し／cross-site へ運ぶ cookie を抑止して `to_url` を再構成し追従（非対話）。per-site `AlwaysStrip` 指定時・サブリソースの gate 該当時の既定。
- **Gate（停止して差し戻し）**: cross-site ∧（cookie を別ホストへ運ぶ ∨ 追跡パラメータ付き ∨ egress 連鎖が `EGRESS_CHAIN_MAX` 超）。httpmin が hop を止め、context を持って戻る。per-site `Prompt` の既定挙動。

**追跡パラメータ判定**: 組み込み denylist（`utm_source/utm_medium/utm_campaign/utm_term/utm_content/gclid/fbclid/msclkid/mc_eid/igshid/_hsenc/_hsmi` 等の代表集合）。網羅は不可能なので「既知を落とす」ヒューリスティック。リスト拡張は backlog。

**PSL 不採用のデグレード**（[`architecture/02 §5.5`](../architecture/02_hal_contract.md) と整合）: 「同一登録ドメイン」を正確に計算できない。近似＝完全 host 一致 ∨ dotted-suffix 一致（`a.example.com`⊃`example.com`）＋TLD 直指定ガード（`architecture/02 §5.4` の Domain 拒否と同じ最小ガード）。**誤分類は必ず安全側（Gate=停止して尋ねる）に倒す**——`co.jp` 等マルチラベル suffix で同一登録ドメインを cross-site と誤れば「余計に尋ねる」だけで、cross-site を同一と誤って**黙って通すことはしない**。∴ PSL 縮約版同梱（backlog）は「尋ねる回数を減らす UX 改善」であって安全性の前提ではない。

### 機構（案 C の配線）

1. **shell が top-level ナビ直前に「対話 gate 対象の top-level URL」を Net 実装へアンカーする**（`arm_egress_gate(top_url)`＝Net 実装 inherent・setter で内状態を駆動する点は `set_force_revalidate`（`crates/hal-host/src/net.rs:43`・shell が `main.rs:305/339` で明示駆動）を踏襲。**ただし消費モデルは非同型**——force_revalidate は shell が明示 true→false でクリアできるが、egress arm は 1 回の `engine.load` 内で本体 fetch と CSS fetch の**間に shell の介入点が無い**（`main.rs:283` の `engine.load` 呼び 1 回に閉じる）ため、shell クリア式にできない）。**Net 実装は「この fetch チェーンの起点 URL == armed top_url」の時のみ interactive gate（Gate=停止提示）を有効化する**（実装注記＝`Engine::load(url)` は同じ `url` を `net.fetch(url)` へ素通しする〔`crates/engine/src/lib.rs:153-154`〕ため、shell は **load へ渡す文字列と byte 同一の文字列で arm** する。正規化形で arm し raw 形で load すると比較不一致で top-level が gate されず fail-open になるため、同一文字列であることを配線の不変条件とする）。CSS・画像はチェーン起点が top_url と異なるので非対話ポリシー（良性 Auto／gate 該当は Strip か silent-deny）で処理される。redirect チェーンは armed URL から始まるので hop 途中で Gate が立っても top-level と判定できる。
   - **位置（「最初の fetch」）でなく URL でアンカーする理由（Major 回収）**: engine の現状は本体を最初に fetch し（`crates/engine/src/lib.rs:154`）外部 CSS はその後（`:443`）だが、これは engine の**明示契約でなく emergent property**。将来 engine が本体より前に何か（favicon/preload/投機取得等）を fetch すると、位置 one-shot 方式では arm がサブリソースへ付き **top-level redirect が無 gate で素通り＝安全性の fail-open** を招く。URL アンカー方式は fetch 順の変化に非依存で、同 URL がサブリソースと衝突する稀ケースは「余計に尋ねる」＝Gate 側 fail-safe に倒れる。single event loop（[`architecture/02 §5.7`](../architecture/02_hal_contract.md)）ゆえ armed URL の競合も無い。∴ 安全軸で位置方式に厳密に優る。
2. **fetchmin/httpmin**: arm 済みかつ hop verdict=Gate なら、httpmin が redirect を追わず `EgressGate { to_url, cookies: Vec<name>, tracking_params: Vec<name>, from_url }` を持って戻る（既存 `fetch_with` に verdict フックを足す・[`architecture/02 §5.3`](../architecture/02_hal_contract.md) の CookieJar hook と同位置）。**リッチデータの載せ方（実装機構）**: `httpmin::FetchError`（`crates/httpmin/src/lib.rs:87`）も `hal::NetError` も **Copy・payload なし**ゆえ EgressGate をエラー enum には載せられない。∴ httpmin の戻り契約を `Result<FetchResponse, FetchError>` から **2 値化（`Outcome::{Response, EgressGate}` 等）または `&mut Option<EgressGate>` out-param 追加**へ変える（httpmin/fetchmin **内部** API の中程度の変更・`hal::Net` trait は無改変）。fetchmin が受けた `EgressGate` を Net 実装の `RefCell<Option<EgressGate>>` へ移送する。
3. **Net 実装**（hal-host・後に hal-android）: `EgressGate` を `RefCell<Option<EgressGate>>` へ格納し `Err(NetError::EgressBlocked)` を返す。
4. **engine**: `net.fetch(...).map_err(LoadError::Net)?`（`lib.rs:154`）で `LoadError::Net(NetError::EgressBlocked)` を opaque 伝播（engine 無改変）。
5. **shell**: `LoadError::Net(NetError::EgressBlocked)` を検知したら `take_pending_egress()` で context を回収→ダイアログ（遷移先＋運ばれる cookie/param 一覧＋**「データを外して行く」第三選択肢**）→ ユーザー決定を (a) per-site egress ポリシーへ永続（`AlwaysAllow`/`AlwaysStrip`/`Block`）(b) この 1 回の許可（one-shot allow token）に反映し、`to_url`（または strip 後 URL）へ**再ナビ**。

> **RequestSpec への一般化**: 上記 `EgressGate`（cookies/params の提示）と `strip`（データを外して行く）は、[`roadmap/23`](23_request_spec.md)（編集可能リクエスト記述子）で **送出リクエスト全体を由来タグ付きで明示・編集・再送・エクスポートできる `RequestSpec`** へ一般化する。egress gate は `RequestSpec` を回収してパネルで per-item 編集する形になり、iframe-follow（[`roadmap/22 §5`](22_resource_filter.md)）も同経路。本 §5 は egress ポリシー（分類・PSL デグレード）の SoT のまま、送出データモデルは roadmap/23 が SoT。

**サブリソースは prompt しない**（scope）: 画像・CSS の redirect が Gate 該当なら silent に Strip（既定）または deny。全画像の egress を尋ねると使い物にならないため。top-level のみ対話。

### Android の実装（as-built・closure `egress-consent-android`） [2026-8-29-egress-consent-android]

🔗依存: android-http-state（Android を fetchmin 経路へ載せた＝[`architecture/02 §5.7.1`](../architecture/02_hal_contract.md)）; internal-pages（内部ページのリンク解決＝[`architecture/01 §7`](../architecture/01_engine_pipeline.md)）

Android も **本節の確定契約どおり**に動く（2026-08-29・実機 KYV43 検証済・[`implement/35`](../../implement/35_egress_consent_android_plan.md)）。
`android-http-state` の時点で残っていた逸脱（同意 UI が無いため top-level でも silent strip・
「今回だけ許可」も「常に許可」も選べない）は**解消済み**。

- **同意 UI は Java の overlay でなく、host と同じ「内部生成 HTML＋`about:egress/*` リンク傍受」**。
  `Session::navigate` が決定リンクを傍受し、ページ生成と決定の解釈は共有 crate `pagemin` が持つ
  （両 shell が同一の文言・選択肢・綴りを使う＝drift しない）。**Java に新規 UI はゼロ**。
- gate のアンカーは host と同じ URL 方式（`Session::navigate_inner` が `engine.load` へ渡すのと
  **byte 同一**の URL で `arm_egress_gate`）。arm の寿命は 1 ナビゲーション。
- **「やめる」は Java が gate 前ページを push 無しで再取得**する（Session に Document を退避しない＝
  [`architecture/01 §8`](../architecture/01_engine_pipeline.md) の「Android は Document を保持せず再フェッチ」と整合）。
  スクロール位置は Java が gate 着地時に退避して復元する。
- 履歴は **「着地してから積む」**（gate で着地しなかったナビが戻るスタックに幽霊を残さない）。
  同意ページでの BACK は「やめる」と同義。
- 残（本 closure の範囲外）: ~~`about:network`/`about:cookies` の Android 対応~~（closure
  `android-diagnostics` で解消・2026-08-29＝cookie policy の操作 UI もここに含む）・resource policy の
  操作 UI・`EgressPolicy` を `Prompt` へ戻す UI（host にも無い）・cancel での動画再生状態の復元。

## 6. auto-fetch の per-site 記憶 [2026-7-22-site-policy]

A2 の「全取得トグル」を per-site 永続化する。**engine 無改変・fetchmin 非依存・shell 完結**:

- shell が per-site auto-fetch モード（`Placeholder`/`All`）を `hal::Storage`（キー例 `autofetch_sites`）へ永続。
- navigate 完了時、当該 site が `All` なら shell が既存 engine API `Engine::load_all_images(doc, net)`（`engine/src/lib.rs:326`・engine 側は完全に既存）を発火→再 render。
- **トグル UI は新規作成**（既存の揮発トグルは無い——§1）。host shell（`shell-host`）に `Request::LoadAllImages` を追加し、UI から「今回だけ／この site を常に」の 2 択で発火（後者を永続へ）。engine 無改変・fetchmin 非依存。
- **Android も UI 新規**（既存 A2 は per-image tap-to-load のみ＝[`implement/23`](../../implement/23_lazy_image_android_plan.md)）。JNI に `loadAllImages` getter/呼び手を足し（engine 無改変・getter パターン）、per-site 記憶を Java 側 or `hal::Storage` に。**fetchmin 未配線でも動く**（画像取得は `Net::fetch` 直行で cookie/cache 状態層を通らずとも成立）。

**最も低リスクゆえ §7 の初手 closure**（engine API 既存・cookie/egress 機構を一切必要とせず・architecture/02 §5 の Android 配線に非依存）。UI 層はゼロから作る点だけが実 effort。

## 7. スコープと phasing（実装は次段） [2026-7-22-site-policy]

本 closure は**設計＋独立設計レビュー APPROVE まで**。実装は独立性・リスクの順に 3 closure へ分割する（[`DEVELOPMENT §5.4`](../DEVELOPMENT.md) フルサイクルを各々）:

1. **`autofetch-policy`（小・初手推奨）**: §6。shell + `hal::Storage` のみ。engine/trait/fetchmin 無改変。**host/Android 両方で即動く（architecture/02 §5 の Android 配線に非依存）**。per-site 記憶＋トグル UI 新規作成。**→ host 実装済（2026-07-22・[`implement/25`](../../implement/25_autofetch_policy_plan.md)・独立コードレビュー APPROVE）**＝`shell-host` に `autofetch_sites`（host 集合）永続・navigate/reload 成功パスで `maybe_autofetch`・`Cmd+I`（今回だけ）/`Cmd+Shift+I`（この site を常に）・engine 既存 `load_all_images` を呼ぶのみで engine 無改変を実証。`cargo test --workspace` 323 緑。**Android UI は follow-up**（JNI `loadAllImages`＋per-site 記憶）。
2. **`cookie-policy`（中）**: §4。`fetchmin::policy`（per-origin allow/deny/session の純ロジック）＋jar hook gate＋ポリシー永続（`StateStore` キー `policy`）＋shell UI（site の cookie 可否設定＋現在の cookie 一覧）。**host 先行**。Android は [`architecture/02 §5.7`](../architecture/02_hal_contract.md) の hal-android fetchmin 配線が前提（現状 bare httpmin＝jar 無し）。**→ host 実装済（2026-07-22・[`implement/31`](../../implement/31_cookie_policy_plan.md)・独立設計/コードレビュー APPROVE）**＝`CookiePolicy{Allow/Deny/SessionOnly}`（`fetchmin::policy`）・`Jar` 内 per-host policy テーブル〔host 完全一致キー〕＋`cookie_header`/`store_from` の前段 gate（Deny=送出/受理せず・SessionOnly=将来失効のみ session 降格〔削除指示は温存〕）・`COOKIE_POLICY_KEY` 永続（`load_jar` 復元・`persist_cookie_policy`）・`HostNet` inherent（`set_cookie_policy`/`cookie_policy_list`/`cookie_views`）・shell `about:cookies`（per-host 許可/拒否/セッション＋保管 cookie 情報表示・`about:cookie/<policy>/<host>` 傍受・Cmd+K）。**engine 無改変・hal::Net trait 無改変〔NetError 不変＝cookie は Copy シグナル不要〕**。`cargo test --workspace` 422 緑。**設計 Major-1 回収**＝cookie マネージャの操作キーを **request host**（訪問履歴∪policy host＝enforce キー一致）に統一し cookie domain を actionable にしない（under-enforcement 回避）。**Android enforce・third-party 制限・消去 UI は後続**。
3. **`egress-consent`（大・最難）**: §5。`fetchmin::policy` の egress 分類＋httpmin の verdict フック／gate 停止経路（戻り契約 2 値化・§5.2）＋`NetError::EgressBlocked`＋Net 実装の pending/arm/token inherent＋shell の差し戻しダイアログ＋再ナビ。PSL デグレード明記。host 先行・Android は同上前提。**doc-debt（[`roadmap/23`](23_request_spec.md) 整合）**: `egress-consent` は **`request-spec-core`（roadmap/23）完了後**に着手し、回収する context は `EgressGate` でなく **`RequestSpec`（`take_pending_egress`→`take_pending_request` に一本化）**とする。上記の `EgressGate` はこの一本化前の暫定名＝二重モデルを作らないこと。**注（trait 面の波及先）**: `NetError` に variant を足すと、共有 enum を**網羅 match（wildcard 無し）で消費する** `crates/hal-android/src/session.rs:191-202`（`load_error_code`）がコンパイル不能になる。∴ closure 3 は host 先行でも **hal-android の当該 match に 1 腕追加**（新 `CODE_EGRESS_BLOCKED` か既存コードへ写像）が workspace green のため必須（enforce の Android 配線とは別件の機械的追加）。shell-host 側（`main.rs:284` の `LoadError::Net(n)` 束縛）は無影響。engine は opaque wrap（§2）ゆえ無改変。

**範囲外／backlog 送り**（本 doc で解かない）:
- **PSL 縮約版の同梱**（[`architecture/02 §5.5`](../architecture/02_hal_contract.md) 既起票）＝egress/cookie の登録ドメイン判定の精度向上（安全性の前提ではない・§5）。
- **SameSite 判定・third-party cookie 制限**（[`architecture/02 §5.5`](../architecture/02_hal_contract.md) 既起票・POST 対応時に必須化）＝first-party 文脈の trait 面課題と一体。
- **cookie/キャッシュ/ポリシーの消去 UI**（[`implement/14` 付録 A](../../implement/14_http_state_plan.md) 起票済）。
- **恒久 redirect（301/308）の egress キャッシュ**（[`architecture/02 §5.6`](../architecture/02_hal_contract.md) 関連）。
- **追跡パラメータ denylist の拡張・外部リスト**（§5）。

## 8. 検証方針 [2026-7-22-site-policy]

実装 closure ごとに（本 doc は設計のみ）:

1. **`fetchmin::policy` 単体（ホスト std）**: egress 分類の truth table（Auto/Strip/Gate の境界・same-site 近似・TLD 直指定・追跡 param 検出・連鎖上限）／strip 後 URL 再構成／cookie per-origin allow/deny/session の送出・受理。**PSL 誤分類が必ず Gate 側に倒れること**を明示テスト。
2. **httpmin 拡張の単体**: verdict=Gate で hop が止まり context（cookies/params/from/to）が正しいこと／`first_hop_headers`・既存 redirect・cookie hop 挙動の**動作**非回帰（既存テストの期待値は無改変で緑）。**注**: `NetError::EgressBlocked` 追加に伴い hal-android `load_error_code` の match に 1 腕を機械的に足す必要がある（§7 closure 3）ため、「ソース完全無改変で workspace green」ではなく「engine 無改変＋共有 enum 消費側に腕追加のみ」が正確な非回帰条件。
3. **shell ラウンドトリップ**（shell-host）: `EgressBlocked`→`take_pending_egress`→ダイアログ決定→再ナビの一巡（go/no-go/strip の 3 分岐）／URL アンカーした egress arm が top-level のみに効き CSS/画像に波及しないこと（armed URL≠サブリソース URL ゆえ非対話）。
4. **非回帰（最重要）**: **ポリシー未設定（全既定）で cookie/redirect が現挙動と完全一致**（`cargo test --workspace` 全緑・`render_fixture` で実サイト回帰）。既定 Prompt でも「良性 redirect は Auto で素通し」＝example.com→iana.org 等の既存経路が尋ねずに通ること。
5. **実サイト**: httpbin.org（cross-site redirect＋utm パラメータ付きで Gate/Strip）・cookie 往復（[`implement/14` 付録 A](../../implement/14_http_state_plan.md) の httpbin シナリオに per-site deny を重ねる）。
6. **Android 依存の明記**: closure 2/3 の Android enforce は [`architecture/02 §5.7`](../architecture/02_hal_contract.md) hal-android 配線後。closure 1 は Android 即対応。実機は別途（handoff の実機方針）。

## 9. HTTP 状態層（architecture/02 §5）・architecture との整合 [2026-7-22-site-policy]

🔗依存: http-state（cookie jar・redirect の実在場所）; hal-boundary（NetError 追加）

- 本 doc は [`architecture/02 §5`](../architecture/02_hal_contract.md) の実装（fetchmin/httpmin・cookie/cache・redirect）に**追加でポリシー判定を載せる**もので、06 の状態層設計を変えない。cookie 受理・送出・redirect 追従の既存ロジックはそのまま、その前段に per-site gate を挟む。
- [`architecture/02 §5.5`](../architecture/02_hal_contract.md) の 3 逸脱（PSL 不採用・SameSite 保留・third-party 保留）は**本 doc がそのまま引き継ぐ前提**。A3 は「first-party 文脈を要さない範囲（per-origin cookie 可否・redirect egress の停止提示）」を主眼とし、first-party 文脈が本質的に要る精緻判定（SameSite/third-party）は 06 と同じく POST 対応時へ送る。
- ~~doc-debt~~ **回収済（2026-12-05・T-14）**: architecture/02 の旧 `ureq` 記述と、旧 roadmap/06 の昇格予約（Net 行の httpmin 化・「HTTP 状態層」節＝[`architecture/02 §5`](../architecture/02_hal_contract.md)・`Storage::remove`・`fetchmin` の crate 一覧）は済んだ。

## 参考文献

- [`roadmap/19_threat_hardening.md`](19_threat_hardening.md) §1（T-08/T-11）・§3（哲学軸2 細粒度ポリシー）・§5.3（ポリシー層スケッチ）・§7（JS wiring の効果ゲート②）
- [`architecture/02 §5_http_state.md`](../architecture/02_hal_contract.md) §4（fetchmin/httpmin の hook）・§5（cookie）・§6（意図的逸脱＝本 doc の前提）・§8（HAL 波及・内部可変性）
- [`architecture/01 §9`](../architecture/01_engine_pipeline.md) §3/§4/§6（全取得トグルの per-site 記憶は A3・差し戻し取得パターン）
- [`DEVELOPMENT.md §1.2`](../DEVELOPMENT.md)（設計原則②細粒度制御・③状態/リソース分離）
- RFC 6265（cookie の Domain/Path/Secure・[`architecture/02 §5`](../architecture/02_hal_contract.md) 参照）・RFC 6265bis（SameSite の原典・保留の対象）
- Public Suffix List（不採用・縮約版は backlog）: <https://publicsuffix.org/>
