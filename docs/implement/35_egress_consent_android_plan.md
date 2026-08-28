# implement/35 — Android の egress 同意（platform 逸脱の解消・about: ページ機構の共有化）

> 状態: 実1 Plan済 · 最終更新: 2026-08-29 · SoT: [`roadmap/21 §5`](../design/roadmap/21_site_policy.md)（egress gate の確定契約・Android 逸脱の起票）
> **これは何か**: closure **`egress-consent-android`** の実装計画。`android-http-state`（[`implement/34`](34_android_http_state_plan.md)）で Android を fetchmin 経路へ載せた際、同意 UI が無いため `EgressGuard.interactive` を **常に false 固定**にした（cross-site 追跡 redirect は top-level でも silent strip・「今回だけ許可」も「常に許可」も選べない）。その **platform 逸脱を解消**する。
> 前提: [`roadmap/06 §8.1`](../design/roadmap/06_http_state.md)（Android の状態層 as-built）・[`roadmap/23 §4`](../design/roadmap/23_request_spec.md)（RequestSpec）。
> 実機＝KYV43 / Android 7.1.2 / API25（serial `179609313184`）。

## 0. 何が問題か（Repo 接地）

- `crates/hal-android/src/net.rs:fetch_with_state` は `egress.interactive = false` を**固定**する。∴
  `fetchmin::policy::classify` は `Stop` を返さず（`crates/fetchmin/src/policy.rs`）、cross-site 追跡 hop は
  top-level でも silent Strip になる。
- 帰結（[`roadmap/21 §5 の起票`](../design/roadmap/21_site_policy.md)）: リンク短縮・クリック計測を経由する
  cross-site redirect の着地で**セッション cookie が黙って落ち、回避手段が無い**。
  [`DEVELOPMENT §1.2`](../design/DEVELOPMENT.md)「何を運ぶかを site 単位でユーザーが選べる」が Android では未成立。
- host（shell-host）は同じ状況を **停止 → 同意 5 択 → 決定を per-site policy か once へ → 元 top_url へ再ナビ**
  で解いている（`crates/shell-host/src/main.rs`）。**機構は既にあり、Android に足りないのは UI 経路だけ**。

## 1. 設計判断（要 ratify＝独立設計レビュー）

### 1.1 同意 UI は Java overlay でなく「内部生成 HTML＋リンク傍受」で作る

host は同意 UI を **Java 的なダイアログでなく、shell が生成した HTML ページ**として描き、その中の
`about:egress/<decision>` リンクのクリックを shell が傍受して決定に変える（`main.rs:401`・`:1086`）。
Android も**同型にできる**——調査で確認した配線:

`BrowserActivity.onLink(href)` → `loadUrl(href, true)` → `EngineThread.navigate` → JNI `navigate`
→ `Session::navigate`。∴ **`Session::navigate` で `about:egress/*` を傍受すれば Java の新規 UI はゼロ**。

- **利点**: ①Java に UI コードを増やさない（overlay パネル・ボタン配置・回転対応が不要）②host と
  **同一の文言・同一の選択肢**になる（表示の食い違いが構造的に起こらない）③後続の
  `about:network`/`about:cookies` の Android 対応が同じ機構で乗る。
- **代替（却下）**: Java overlay を新規に作る＝UI 実装の二重化＋文言の drift。`loading-panel` の overlay に
  相乗りする案も、決定リンクの表現（5 択＋宛先とデータの列挙）を Java 側で組み直すことになる。

### 1.2 ページ生成と決定パースを **no_std 共有 crate `pagemin`** へ切り出す

素朴に「hal-android で同意ページ HTML を組む」と、`shell-host` の `egress_consent_page`（60 行）を
**複製**することになる——`android-http-state` が `storemin` で避けたのと同じ失敗形。

∴ **新 no_std crate `pagemin`**（shell 共通の内部ページ）に:

- `pub fn egress_consent_page(spec: Option<&RequestSpec>) -> String` — shell-host から**逐語移設**。
- `pub fn source_label(s: Source) -> &'static str` — 同上（`network_page` も使うので pub）。
- `pub enum EgressDecision { Allow, Strip, AllowAlways, StripAlways, Cancel }` と
  `pub fn parse_egress_decision(url: &str) -> Option<EgressDecision>` — **URL 文字列 → 決定**の
  純パース（現在は shell の `strip_prefix("about:egress/")`＋文字列 match に散っている。
  ここを 1 箇所にすれば「host と Android で受け付ける綴りが違う」事故が起こらない。
  **未知の綴りは `Cancel`**＝安全側に倒す host の現挙動を保存）。
- 依存＝`engine`（`escape_html`）・`httpmin`（`RequestSpec`/`Source`/`to_curl`）。依存方向は
  shell 層 → core で、逆流しない（`pagemin` は shell が使う道具＝engine を「借りる」側）。

**移設の挙動保存**: shell-host の既存テスト 2 本（`egress_consent_page_renders_spec_and_decisions`・
`egress_consent_page_empty_is_safe`）を**無改変**で通す（import 先が変わるだけ）＝逐語移設の立証。

⚠️ 本 closure では **`network_page`/`cookies_page`/`bookmarks_page`/`history_page` は移設しない**
（それぞれ shell-host 固有の型〔`Bookmark`/`HistoryRecord`〕や UI 状態に依存し、Android 対応 closure で
必要になった時に移す。§7 に明記）。`source_label` だけは共有点なので先に移す。

### 1.3 Android の gate は **top-level のみ対話**（host と同じ URL アンカー方式）

`AndroidNet` に `armed: RefCell<Option<String>>` を持たせ、`Session::navigate` が `engine.load` の
**直前に `arm_egress_gate(url)`**（load へ渡すのと byte 同一の文字列）を呼ぶ。`fetch_with_state` は
`interactive = (armed == Some(url))` にする——host（`crates/hal-host/src/net.rs`）と同一方式で、
サブリソース（CSS/画像・`load_image`）は非対話 strip のまま。

- **`once` の寿命**: fetch 末尾で `None` にリセット（host と同一）。
- **`arm` 時に `clear_pending()`**（stale pending の窓を閉じる＝host の Minor-1 回収と同一）。

### 1.4 gate 停止時は Session が同意ページを描く（エラーページと同じ位置）

`Session::navigate` は `engine.load` の `Err(LoadError::Net(NetError::EgressBlocked))` を検知したら、
error ページでなく **同意ページ**を描画し、`pending_top`（元 URL）を Session に保持する。
戻り値は新コード **`CODE_EGRESS_BLOCKED`（-10・既存）** を返す（Java はトースト等に使わない＝
画面に同意ページが出ているので通常のナビ完了として扱う）。

- **`pending_top` の寿命**: 決定を処理した時（`about:egress/*`）に `take()`。stale リンク・二重クリックで
  `pending_top`/`spec` が揃わないときは **home 相当（`INITIAL_URL` でなく現状維持）** に落とす——
  host は `about:home` へ落とすが Android には home ページが無いため、**再描画のみ（現在の Frame を保つ）**
  で `CODE_OK` を返す（安全側・ナビゲーションを起こさない）。
- 履歴: 同意ページは Java の loadUrl から見ると「元 URL のナビが完了した」形なので、履歴は元 URL のまま。
  決定後の再ナビも `Session::navigate` 内部で行う（Java の履歴スタックを触らない）。

### 1.5 Java 側の最小変更＝`about:` を履歴・アドレスバーから外す

`about:egress/*` リンクは `onLink` → `loadUrl(href, true)` を通る。このまま押すと ①戻るスタックに
`about:egress/allow` が積まれ ②アドレスバーが `about:egress/allow` になる。∴ Java 側で
**`about:` で始まる URL は履歴に積まず、アドレスバーを書き換えない**（1 分岐）。
決定後の実 URL 表示は既存の `onNavigated`→`currentUrl()` 経路が担う（native が再ナビ後の URL を返す）。

### 1.6 `SessionNet` に egress 操作を足す（`hal::Net` は無改変）

`SessionNet`（hal-android 内部 trait・`android-http-state` で導入）へ**既定 no-op/None** で追加:
`arm_egress_gate(&self, top_url: &str)`／`take_pending_request(&self) -> Option<RequestSpec>`／
`set_egress_once(&self, OnceDecision)`／`set_egress_policy(&self, host: &str, EgressPolicy)`。
`AndroidNet` が実装し、mock は既定のまま（テストは既定 no-op で従来どおり動く）。

## 2. 鉄律の遵守

- **engine・hal trait・httpmin・fetchmin・storemin 無改変**（`git diff` 空を検証）。`pagemin` は
  engine/httpmin を**呼ぶだけ**。
- **shell-host は移設のみ**（`egress_consent_page`/`source_label` を `pagemin` から import）。挙動保存は
  既存テスト 2 本＋network_page テストで立証。
- 新規は `crates/pagemin`（純粋計算・HTML 生成）と hal-android の傍受配線。

## 3. 実装ステップ（commit 単位）

1. **`crates/pagemin`（新 crate）＋shell-host 移設**: §1.2。`cargo test --workspace` が緑（既存テスト無改変）。
2. **hal-android の同意フロー**: `SessionNet` 拡張・`AndroidNet` の armed/interactive・`Session` の
   `about:egress` 傍受と同意ページ描画・`pending_top`。ホストテスト＝mock net で
   ①gate 停止で同意ページが描かれる ②各決定が setter を呼ぶ ③cancel が再ナビしない
   ④stale リンクが安全に落ちる。
3. **Java の `about:` 分岐**＋APK ビルド。
4. **実機検証**（§5）。

## 4. 検証計画

- ホスト単体: pagemin（ページ生成・決定パース・未知綴り→Cancel）／hal-android session（上記 4 ケース・
  記録 mock で setter 呼び出しを観測）。
- `cargo build -p hal-android --target armv7-linux-androideabi`＋`android/build_apk.sh`。
- **実機（KYV43）**: `adb reverse` の検証サーバで `127.0.0.1/track` → cross-site `localhost` へ 302
  （tracking param＋cookie 付き）。
  1. **停止して同意ページが出る**（logcat に `EgressBlocked`・画面に 5 択）
  2. 「このまま行く」→ `/land?utm_source=ad&keep=1` に **cookie 付き**で到達（サーバログ）
  3. 「外して行く」→ `/land?keep=1`・cookie 無し
  4. 「常に許可」→ 以後 gate が出ない（policy 永続＝`egress_policy` blob）・**アプリ再起動後も**
  5. 「やめる」→ 画面が元ページのまま（ナビしない）
  6. 回帰: 通常の same-site ナビ・サブリソース（画像タップ取得）が gate に掛からない

## 5. 想定リスク

1. **top-level を停止するようになる＝ナビが詰まる経路が増える**。同意ページのリンク傍受にバグがあると
   「進めない」状態になる。緩和＝実機で 5 択すべてを踏む（§4）。`cancel` は必ず現状維持で終わる。
2. `about:egress/*` を Java が履歴に積む/アドレスバーに出す退行（§1.5 の分岐漏れ）。緩和＝実機確認。
3. 同意ページの HTML が engine で描けない（リンクが hit しない等）。緩和＝host と**同一 HTML**ゆえ
   host で描けている実績がある（`<ul><li><a>` のみ）。

## 6. honest scope（やらないこと）

- `about:network`/`about:cookies`/`about:bookmarks` の Android 対応（§1.2 の ⚠️）。
- Android の cookie/resource policy 操作 UI（別 closure）。
- 同意ページの体裁（CSS・ボタン風の見た目）——host と同じ素の HTML。
- `EgressPolicy::Prompt` へ戻す UI（policy の解除）。host にも無い（backlog）。
