# implement/35 — Android の egress 同意（内部ページ機構の修理＋pagemin 共有化）

> 状態: 実1 Plan済（改訂 2・独立設計レビュー Round1 REQUEST_CHANGES を反映） · 最終更新: 2026-08-29 · SoT: [`roadmap/21 §5`](../design/roadmap/21_site_policy.md)（egress gate の確定契約・Android 逸脱の起票）＋[`roadmap/24`](../design/roadmap/24_internal_pages.md)（内部ページ機構＝本 closure で起票）
> **これは何か**: closure **`egress-consent-android`** の実装計画。`android-http-state`（[`implement/34`](34_android_http_state_plan.md) §1.4）で Android の egress を **常時非対話 silent strip** に固定した platform 逸脱を解消する。
> **⚠️ 着手前の実測で、より深い欠陥が見つかった**（§1.0）——`about:` 内部ページのリンクは **engine で解決されず消える**ため、host 側の `about:egress`／`about:network`／`about:cookies` の**決定リンクは元からクリック不能**だった。本 closure はまずそこを直す。
> 実機＝KYV43 / Android 7.1.2 / API25（serial `179609313184`）。

## 0. 何が問題か（Repo 接地）

1. `crates/hal-android/src/net.rs` は `egress.interactive = false` を**固定**する。∴ `fetchmin::policy::classify` は
   `Stop` を返さず、cross-site 追跡 hop は top-level でも silent Strip。リンク短縮・クリック計測を経由する
   redirect の着地で**セッション cookie が黙って落ち、回避手段が無い**（[`roadmap/21 §5 の起票`](../design/roadmap/21_site_policy.md)）。
2. host（shell-host）は同じ状況を **停止 → 同意 5 択 → 決定を once/policy へ → 元 top_url へ再ナビ**で
   解いている。**が、その 5 択リンクは押せない**（§1.0）。

## 1. 設計判断（要 ratify＝独立設計レビュー）

### 1.0 【最優先】内部ページのリンクが消える欠陥を engine 側で直す

**実測（repo 外に engine を path 依存させた使い捨てプローブ）**:

| `parse_html` の基底 | `<a href="about:egress/allow">` の帰結 |
|---|---|
| `about:egress` | **`Frame.links` が 0 本**（リンクごと消える） |
| `http://internal.invalid/egress` | `http://internal.invalid/about:egress/allow`（誤った絶対化） |

原因は 2 段: ①`urlmin::Url::parse` は `://` を必須とするので `about:egress` は**パース不能**→
engine の link 収集は `base = None` になる ②`resolve_href` は `base = None` のとき `Url::parse(href)` しか
試さず、`about:egress/allow` も `://` が無いので `None`→`make_link` が `?` で**リンクを落とす**。

∴ **host の内部ページの決定リンクは全滅している**——`about:egress/*`（5 択）・`about:request/*`（再送）・
`about:cookie/*`（per-host cookie 可否）。到達経路はアドレスバー直打ちだけで、`egress-consent`・
`net-inspector`／`request-spec-forward`・`cookie-policy` の各 closure が「UI 導線」と称したものは
**押せない状態**だった（レビューも独立に同じ結論に到達）。

**採る修正（A）＝`engine::make_link` で「基底がパース不能なら href を素通し」する**（4 行）:

- 効果は実測済み: 基底 `about:egress` で **links=2・href は `about:egress/allow` の verbatim**。
  ∴ shell 側の `strip_prefix("about:egress/")` 傍受がそのまま効き、**綴りの変更ゼロ**で
  `about:network`／`about:cookies` の既存リンクも同時に生き返る。
- 適用箇所は **`make_link` だけ**（`resolve_href` 自体は無改変）。画像・動画の解決（`collect_videos` の
  `resolve_href` 呼び）は挙動不変＝blast radius を最小化する。
- 実 Web ページ（基底パース可能）は経路を通らない＝**挙動不変**。基底パース不能は内部生成ページに
  限られる（`parse_html` の契約——`crates/engine/src/lib.rs` の doc）。

**却下した代替（B）＝決定リンクの綴りを `about://egress/<decision>` にする**（レビュー推奨案・core 改変ゼロ・
byte 一致で残ることも実測済み）:

- 却下理由＝**トラップが残る**。「内部ページに `about:foo/bar` と書いたらリンクが黙って消える」という
  機構が生きたままで、次に内部ページを足す人が同じ穴に落ちる。本プロジェクトは
  *silently ineffective* を繰り返し正典化してきた（`cookie-policy`＝表示キーと enforce キーの不一致、
  `android-http-state`＝strip の観測不能）。**次の作者にトラップを残す修正は根本対策でない**。
- 加えて (B) は既存 3 ページ（egress/network/cookies）の href と shell の傍受 prefix を**全部書き換える**
  必要があり（放置すればそれらは押せないまま）、(A) より変更点が多い。
- 代償として (A) は **engine（ratify 済み契約）に触る**。∴ [`roadmap/24`](../design/roadmap/24_internal_pages.md) に
  内部ページ機構として起票し、architecture/01 のリンク契約は昇格時に更新する（DEVELOPMENT §2.1 の routing）。

**再発防止（レビュー要求）**: ①engine 単体テスト＝基底パース不能ページで href が verbatim に残る
②**同意ページを実 render して 5 本のリンクが hit できる**テスト（hal-android session・font 有り環境）。
「描ける」ではなく「押せる」を固定する。

### 1.1 同意 UI は Java overlay でなく「内部生成 HTML＋リンク傍受」で作る

host と同型（`crates/shell-host/src/main.rs`）。配線は実コードで確認済み:
`BrowserActivity.onLink(href)` → `loadUrl(href, …)` → `EngineThread.navigate` → JNI `navigate`（URL を素通し）
→ `Session::navigate`。∴ **`Session::navigate` で `about:egress/*` を傍受すれば Java の新規 UI はゼロ**。

- **利点**: ①Java に UI を増やさない ②host と同一の文言・選択肢（drift しない）③後続の
  `about:network`/`about:cookies` の Android 対応が同じ機構で乗る。
- **代替（却下）**: Java overlay を新規に作る＝UI の二重実装＋文言 drift。

### 1.2 ページ生成・決定パース・エラーページを **no_std 共有 crate `pagemin`** へ

hal-android で同意ページを組むと `shell-host` の `egress_consent_page`（60 行）を**複製**する
（`storemin` で避けた失敗形）。∴ 新 crate `pagemin`（shell 共通の内部ページ）:

- `egress_consent_page(spec: Option<&RequestSpec>) -> String`（shell-host から逐語移設）
- `source_label(Source) -> &'static str`（`network_page` も使うので pub）
- **`error_page_html(url, msg) -> String`**（レビュー m-5＝shell-host と hal-android で**既に重複している**
  実害あるコピー。同時に移して 1 本化する）
- `EGRESS_PREFIX: &str = "about:egress/"` と `EgressDecision{Allow,Strip,AllowAlways,StripAlways,Cancel}`＋
  `EgressDecision::parse_suffix(&str) -> EgressDecision`（**未知は `Cancel`**＝安全側・host の現挙動を保存）
- 依存＝`engine`（`escape_html`）・`httpmin`（`RequestSpec`/`Source`/`to_curl`）。新規の依存辺はゼロ
  （shell-host・hal-android はどちらも既に engine 依存）＝逆流も循環も作らない。

**⚠️ host も `parse_suffix` を使う**（レビュー M-2＝pagemin に置くだけで host が独自 match を続けるなら
単一化は名目だけ）。∴ `handle_egress_decision` の引数を `&str`→`EgressDecision` に変え、既存テスト 2 本の
呼び出しを `EgressDecision::Allow`/`Cancel` へ**意図的に変更する**（DEVELOPMENT §5.5 の「意図的変更を
数点に絞って宣言」）。`egress_consent_page` の 2 テストは import 行だけの変更で残差ゼロ。

**⚠️ 移設しないもの**: `network_page`/`cookies_page`/`bookmarks_page`/`history_page`（shell 固有型・UI 状態に
依存）。Android 対応 closure で必要になった時に移す（§6）。

### 1.3 gate は top-level のみ対話＋**armed の寿命を 1 ナビに閉じる**

`AndroidNet` に `armed: RefCell<Option<String>>` を持たせ、`Session::navigate` が `engine.load` の**直前**に
`arm_egress_gate(url)`（load へ渡すのと byte 同一の文字列）を呼ぶ。`interactive` の決定と `once` のリセットは
**`AndroidNet::fetch` に置く**（レビュー M-4＝`run_fetch`/`fetch_with_state` はテストが直接呼ぶので
引数追加は全テストに波及する。host も `HostNet::fetch` に置いている）。

- **`navigate` 完了時に `armed = None`**（レビュー m-6）。host は上書きのみだが、Android は
  `load_image`/`load_images` が arm せずに fetch するため、前回の armed が残ると「サブリソース URL が
  top URL と byte 一致する病理ケースで interactive gate が立ち、`engine.load_image` が Err を飲んで
  **同意ページも出ずに画像だけ落ちる**」。arm の寿命を 1 ナビに閉じれば「gate は top-level のみ」という
  UI 契約と実装が一致する。
- `arm` 時に `clear_pending()`（stale spec の窓を閉じる＝host の Minor-1 と同一）。
- **`pending_top` も `navigate` 冒頭でクリア**（レビュー M-3＝decision 時 `take()` だけだと、同意ページから
  BACK/アドレスバー/⟳ で離脱したとき `pending_top` が残り、次の gate の決定が「揃わない」経路へ落ちる）。

### 1.4 gate 停止時は Session が同意ページを描き、**直前ページを退避**する

`Session::navigate` が `Err(LoadError::Net(NetError::EgressBlocked))` を検知したら、error ページでなく
**同意ページ**を描画し `pending_top`（元 URL）を保持する。

- **⚠️ 直前の `doc`/`frame` を `prev` に退避する（レビュー B-2）**。host は同意ページを history と別の
  **overlay** に置き、cancel で元ページを再描画する。Android の `Session` は `doc`/`frame` が単一フィールドで、
  同意ページを描いた時点で元 Document が失われる＝**「やめる」で元ページに戻れない**（roadmap/21 §5 の
  5 択の意味が Android で崩れる＝新たな platform 逸脱を作ってしまう）。∴ gate 検知時に
  `prev: Option<(Document, Frame)>` へ退避し、**cancel と stale で復元**する（保持は 1 枚・決定で即解放。
  履歴 Document を線形に持つ話とは別物）。
- 戻り値は `CODE_EGRESS_BLOCKED`（-10）。**コードには既存**（`session.rs`）だが
  **契約 doc（roadmap/02 の JNI エラーコード表）には未記載**で、しかも -10/-11 は `framePixels` の
  別コード空間として使われている。∴ 表の更新を実装ステップに含める（レビュー m-2）。

### 1.5 Java 側は **2 箇所**（レビュー M-1）

`about:` で始まる URL について:

1. `loadUrl` で `pushForNavigation()` を抑止（戻るスタックに `about:egress/allow` を積まない）。
2. **`onNavigated` で `setCurrentUrl`/`addressBar.setText` を抑止**（§1.5 の当初案が見落としていた本体）。
   アドレスバーと `app.currentUrl` を書くのは `loadUrl` ではなく `onNavigated` で、その URL は native の
   `currentUrlUtf8`＝`doc.final_url`。抑止しないと ①アドレスバーが `about:egress` になる
   ②`app.currentUrl` が `about:egress` になり以後の `pushForNavigation` がそれを積む
   ③**⟳（reload）が `about:egress` を reload** → 傍受 prefix（`about:egress/`）に一致せず InvalidUrl。

抑止すればアドレスバーは gate 前の URL を保ち、決定後の再ナビで実 URL に更新される（配線は実コード確認済み）。

### 1.6 `SessionNet` に egress 操作を足す（`hal::Net` は無改変）

既定 no-op/None で追加: `arm_egress_gate(&self, top_url)`／`take_pending_request(&self) -> Option<RequestSpec>`／
`set_egress_once(&self, OnceDecision)`／`set_egress_policy(&self, host, EgressPolicy)`。
**`set_egress_policy` は `EgressGuard::persist` まで行う**（レビュー M-4＝これが無いと「常に許可」が
アプリ再起動で消え §4-4 が落ちる。永続キー＝`egress_policy`）。mock は既定のまま。

## 2. 鉄律の遵守

- **engine は §1.0 の 4 行のみ**（`make_link` のフォールバック＋テスト）。純粋計算のまま・OS 依存ゼロ。
- **hal trait・httpmin・fetchmin・storemin・urlmin 無改変**（`git diff` 空を検証）。
- **shell-host は移設＋宣言済みの意図的変更 1 点**（`handle_egress_decision` の引数型）。
- 新規は `crates/pagemin`（純粋計算）と hal-android の傍受配線。

## 3. 実装ステップ（commit 単位）

1. **engine の内部ページ href 契約修理**（§1.0）＋engine 単体テスト。`cargo test --workspace` 緑。
2. **`crates/pagemin`（新 crate）＋shell-host 移設**（§1.2）。host の 既存テストで残差ゼロを立証。
3. **hal-android の同意フロー**（§1.3/§1.4/§1.6）。ホストテスト＝①gate 停止で同意ページ＋
   **5 本のリンクが hit できる** ②各決定が setter を呼ぶ（記録 mock）③cancel で**元ページに戻る**
   ④stale が安全に落ちる ⑤**same-site/benign cross-site は gate しない**（尋ねすぎ退行の負テスト・
   レビュー m-4）。
4. **Java の 2 箇所**（§1.5）＋roadmap/02 のエラーコード表更新＋APK ビルド。
5. **実機検証**（§4）。

## 4. 検証計画

- ホスト単体: engine（§1.0 の契約）／pagemin（ページ生成・`parse_suffix` の未知→Cancel）／
  hal-android session（§3-3 の 5 ケース）。
- `cargo build -p hal-android --target armv7-linux-androideabi`＋`android/build_apk.sh`。
- **実機（KYV43）**——`adb reverse` の検証サーバ（`/set`・`/echo`・`/track`→`/land`）。
  **前提手順（レビュー m-3）**: 先に `http://localhost:8347/set` へナビして **localhost の cookie を jar に入れる**
  （gate 判定に渡る cookie は jar が to_url に算出したヘッダ＝cookie が無いと「cookie を運ぶ」条件が立たない）。
  1. `http://127.0.0.1:8347/track` → **停止して同意ページが出る**（logcat に EgressBlocked・画面に 5 択）
  2. **「このまま行く」をタップ**（B-1 が塞がっていなければここで落ちる）→ `/land?utm_source=ad&keep=1` に
     **`Cookie: sid=abc123` 付き**で到達（サーバログで確認）
  3. 「外して行く」をタップ → `/land?keep=1`・**Cookie ヘッダ無し**
  4. 「常に許可」をタップ → 以後 gate が出ない／**`am force-stop` → 再起動後も出ない**（policy 永続）
  5. 「やめる」をタップ → **画面が gate 前のページに戻る**（ナビしない・アドレスバーも元 URL）
  6. 回帰: same-site ナビ・サブリソース（画像タップ取得）が gate に掛からない／⟳ が壊れていない

## 5. 想定リスク

1. **top-level を停止する経路が増える**＝同意ページの傍受にバグがあると「進めない」。緩和＝5 択すべてを
   実機で踏む（§4）・`cancel` は必ず現状維持で終わる・`prev` 退避で戻れる。
2. `about:` の Java 2 分岐の漏れ（§1.5）→ アドレスバー・戻る・⟳ の退行。緩和＝実機で 3 点確認。
3. **engine を触る**（§1.0）。緩和＝適用箇所は `make_link` のみ・実 Web ページは経路を通らない・
   engine テストで契約を固定・`cargo test --workspace` 全緑を確認。
4. `prev` 退避のメモリ（Document＋Frame 1 枚）＝レガシー機で数 MB。緩和＝決定/離脱で即解放（`take`）。

## 6. honest scope（やらないこと）

- `about:network`/`about:cookies`/`about:bookmarks` の **Android 対応**（§1.2 の ⚠️。ただし §1.0 の修理で
  **host 側のそれらのリンクは押せるようになる**）。
- Android の cookie/resource policy 操作 UI（別 closure）。
- 同意ページの体裁（CSS・ボタン風の見た目）——host と同じ素の HTML。
- `EgressPolicy` を `Prompt` へ戻す UI（host にも無い・backlog）。
- architecture/01 のリンク契約の昇格（検証後・[`roadmap/24`](../design/roadmap/24_internal_pages.md) の昇格予約）。
