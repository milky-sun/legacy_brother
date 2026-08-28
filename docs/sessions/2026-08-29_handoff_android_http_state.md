# handoff — android-http-state（Android を fetchmin 経路へ・実機検証済）2026-08-29

> **現在の入口**。実装フェーズ・夜間=無人/自律実行想定。前 handoff＝[`2026-07-23_handoff_request_spec_forward_enforce.md`](2026-07-23_handoff_request_spec_forward_enforce.md)。
> **本セッションで実機が接続された**（KYV43 / Android 7.1.2 / API25 / arm64-v8a〔armeabi-v7a 互換〕・serial `179609313184`）。∴ 前 handoff §4 で「実機接続後の最有力」だった①を、**当初案を捨てた根本対策の形**で実施した。
> ⚠️ **user 確定（2026-08-29）**: **Android 4 機体は調達できなかった。手元の最低は Android 6（API23）・現行実機は Android 7（API25）**。∴ 下限 API19 の担保は「ビルド＋bionic シンボル照合」に限られ、**実機検証は API25 が下限**（roadmap/02 冒頭に明記）。

## 0. このセッションの成果（1 closure・full-cycle・実機検証済）

closure **`android-http-state`**（[`roadmap/06 §8`](../design/roadmap/06_http_state.md) の残＝hal-android 配線）を、計画→独立設計レビュー（**REQUEST_CHANGES**→Major 4・Minor 11・Nit 6 を回収）→実装→**実機検証 7 項目**→独立コードレビュー→commit までフルサイクルで完遂。

| commit | 内容 |
|---|---|
| `b211ea0` | refactor: 新 core crate `storemin`（永続の共有機構）＋hal-host 移設（挙動保存） |
| `c738fac` | feat: Android 配線本体（AndroidStorage・fetchmin 経由・reload・VIEW インテント） |
| `1ccba7f` | doc/implement: 計画（implement/34）＋設計レビュー回収＋SoT 追従（roadmap/06,02,03,21・GLOSSARY・DEVELOPMENT §4.1） |
| `960dda5` | fix: **独立コードレビュー回収**（M-1 実バグ・M-2/M-3 再考・テスト欠落 m-1/m-2/m-7 ほか全件） |
| `<この後>` | doc/memory: 完遂反映（implement/34 §8.2・roadmap/06・GLOSSARY・DEVELOPMENT・handoff・MEMORY） |

`cargo test --workspace`（`--test-threads=1`）**474 緑**（着手時 442・+32）。armv7/API19 クロスビルド成功・署名済み APK 1.4MB。**engine/dom/html/css/style/layout/paint/hal/httpmin/urlmin 差分ゼロ**（鉄律実証）。本 closure 由来 clippy ゼロ（既存ブロッカー 1 件は解消した）。

## 1. 何を作ったか（as-built）

**問題**: hal-android は `httpmin::fetch` 直呼びで、Cookie・HTTP キャッシュ・egress guard・net ログのいずれも通らず、**永続層も皆無**。host で 5 closure ぶん積んだ privacy/性能が「プラットフォーム片側だけ有効」だった。

**根本対策の選択**: 当初 follow-up 名 `policy-store-android` が想定した「Java(SharedPreferences) 永続層＋per-site マッチングの Java 移植」を**採らなかった**。cookie 受理規則・cache freshness・egress 分類は既に no_std 純粋計算（fetchmin）で存在し、移植すべきは **byte 読み書きだけ**——∴ Android に建てたのは `hal::Storage` 実装 1 つ。

- **`crates/storemin`（新規・no_std・依存ゼロ）**: キー字種契約・atomic 置換（temp write→rename）・起動時 temp GC の述語・temp 名採番（crate 内 static＋`next_tag(pid)`）を**一箇所**に置き、`RawFs` trait（read/write_file/rename/unlink/list・`Error` は関連型で OS のエラーを運ぶ）だけを OS 実装に残す。hal-host も移設（既存 7 テスト無改変で緑＝挙動保存立証）。
- **`AndroidStorage`（`crates/hal-android/src/storage.rs`）**: libc（open/read/write/**fsync**/rename/unlink/opendir/readdir/mkdir/getpid）で `RawFs` を実装し `hal::Storage`＋`fetchmin::StateStore` の 2 面。state＝`<filesDir>/state`。`new` は mkdir 後に**書き込みプローブ**（put→get→remove）で「実際に書ける」ことを確認し、駄目なら `None`（JNI create が fail-fast）。libc は macOS でも同 API ゆえ**ホストで実ファイル I/O を単体テスト**（8 本）。
- **`AndroidNet`**: 状態層（jar・cache・egress・force_revalidate）を内包し `fetchmin::fetch` 経由。egress は **常時 `interactive=false`**（同意 overlay 不在＝`Stop` させない＝ナビが詰まらない・cross-site 追跡 hop は silent strip）。
- **fetchmin に観測点 1 つ（additive）**: `EgressGuard` の strip カウンタ＋`take_stripped()`。silent strip は Disposition にも first-hop 限定 spec ログにも現れず **enforce の有無を誰も確認できない**ため、logcat に `egress_strip=N` を出す。
- **リロード（⟳）を同 closure に含めた**: cache を入れてリロードが無いと、fresh な誤エントリを掴んだときアプリのデータ削除しか回復手段が無い。JNI `reload` はフラグ寿命を native 1 コールに閉じる（`Session::navigate_reload`＋hal-android 内部 trait `SessionNet`＝`hal::Net` は無改変）。
- **VIEW インテント**（`singleTop`＋`onNewIntent`）: 他アプリからの URL 起動＝ブラウザとして必要な入口であり、**実機検証を IME 入力に頼らず再現可能にする**（`am start -a VIEW -d <url>`）。

## 2. 実機検証（KYV43・API25・`adb reverse` でローカルサーバへ）

`adb reverse tcp:8347`（cookie/cache/egress 用サーバ）と `tcp:8348`（`tests/` 静的配信）。

1. **state dir**: logcat `AndroidStorage: dir=/data/user/0/jp.legacybrother.shell/files/state temp GC=0 件`（書き込みプローブ通過）
2. **cookie**: `/set` の Set-Cookie 受理 → `/echo` に `Cookie: sid=abc123`（サーバログ＋画面描画で二重確認）
3. **キャッシュ**: 再訪で `disp=cache-hit`・**サーバ側リクエストは 1 回のみ**（wire 不発）
4. **リロード**: ⟳ タップで `If-None-Match: "v1"` 付き条件付き GET が届く
5. **egress enforce**: `127.0.0.1/track` → cross-site `localhost` へ 302 → logcat `egress_strip=1`・サーバ受信は `/land?keep=1`（**`utm_source` 消失・`Cookie:` 無し**＝jar に cookie があるのに運ばれない）
6. **永続（プロセス kill 跨ぎ）**: `am force-stop` → 再起動（新 pid）→ `Cookie: sid=abc123` 送出・`temp GC=0 件`
7. **回帰**: `tests/images.html` が placeholder 込みで描画（load 時の画像 fetch ゼロ）・タップで**当該 1 枚だけ** fetch

⚠️ **起動時 temp GC の実機実行は未観測**（orphan temp を仕込むには app private dir へ書く必要があり、`android:debuggable` を付けていないため `run-as` が使えない。**browser に debuggable は付けない**判断）。GC は同一 libc コード＋同一述語のホストテストでカバー。

## 3. 独立レビュー（2 段）

- **設計レビュー**（計画 implement/34）＝**REQUEST_CHANGES → 全件回収**。Major-1（`RawFs` を bool 返しにすると既存 stderr 文言を保存できない）／Major-2（fail-fast と best-effort mkdir の矛盾＝書けない dir で silently ineffective）／Major-3（crash consistency と durability の分離宣言が無く、`force-stop` 検証は落ちない試験）／Major-4（silent strip が観測不能＝検証項目が実行不能・roadmap/21 §5 からの platform 逸脱が未起票）。Minor 11・Nit 6 も回収（回収表＝[`implement/34 §8.1`](../implement/34_android_http_state_plan.md)）。
- **コードレビュー**（実装 2 commit）＝**APPROVE with minor → 全件回収**（commit `960dda5`）。
  unsafe 面（fd リーク全経路・EINTR/部分 write・`d_name` の `addr_of!`）・crash consistency・
  hal-host 移設の挙動保存（stderr 4 文言の逐一一致）・egress enforce の正当性・host 非退行は
  **実コードで裏取り済み**と報告。指摘と回収:
  - **M-1（実バグ・実機で再現/修正確認）**: VIEW インテントの URL が「戻るで Activity 破棄・
    プロセス生存」の後に無視され**古いページが出る**（初回ロード判定が `currentUrl == null` だけ）
    → `onCreate` で intent URL を `pendingUrl` に控え `surfaceChanged` が優先消費（回転では控えない）。
  - **M-2（fsync が engine スレッドを塞ぐ）** → **再生成可能なデータに durability は課さない**
    切り分け（`put_volatile`／`put_fast`／`write_file_fast`・既定は安全側）。fsync は cookie/policy
    変更時のみ＝**1 ナビゲーションあたり実質 0〜1 回**（従来はサブリソース毎に 1〜2 回）。
  - **M-3（ENOSPC でブラウザが起動不能＝brick）** → **検出と fail-fast を分離**。資源枯渇は
    degrade（永続なしで継続・空きが戻れば復帰）・設定/権限起因は fail-fast。
  - m-1/m-2/m-7（回収機構に回帰ネットが無い）→ プローブ・reload フラグ寿命・RawFs 防御のテスト追加
    （**プローブは潰すと落ちることをミューテーションで確認**）。m-3 strip カウンタを「実際に落とした数」へ。
    m-4 host も毎 fetch 回収。m-5 受理時だけアドレスバー更新。m-6 sweep 戻り値の意味を正す。
    m-8 readdir の終端/エラーを errno で区別。n-1 **trait upcasting（Rust 1.86+）依存を除去**（`as_net`）。
    n-2 read バッファを `fstat` サイズで決定。n-3 プローブを temp 名で。n-4 述語の広さを doc 化。

## 4. 次のおすすめ順

1. **`egress-consent-android`（実機・privacy の穴を閉じる）** — [`roadmap/21 §5`](../design/roadmap/21_site_policy.md) に起票済みの platform 逸脱の解消。host と同じ 5 択（go/strip/常に許可/常に strip/やめる）を出す。**現状 Android は「今回だけ許可」が無く、リンク短縮経由のログインが黙って落ちる**。
   **設計の当たり（調査済み・要 plan＋レビュー）**: host はこの UI を **Java overlay 相当でなく「内部生成 HTML ページ＋`about:egress/<decision>` リンクの傍受」**で実現している（`crates/shell-host/src/main.rs:401`・`egress_consent_page` 60 行）。Android も同型にできる——Java は**新規 UI ゼロ**で、リンククリックはすでに Java→native navigate を通るので、`about:` を Session 側で傍受すればよい。⚠️ただし**素朴にやると shell-host の page 生成コード（`network_page` 120 行・`cookies_page`・`egress_consent_page`）を hal-android へ複製する**＝本 closure が避けた重複そのもの。∴ **根本対策＝about: ページ生成＋決定パースを no_std 共有 crate へ切り出し、両 shell が同一ページを描く**（`storemin` と同じ切り出しの型）。これは Android の `about:network`/`about:cookies`（次項 3）も同時に解決する。（配線の実測: `BrowserActivity.onLink`→`loadUrl(href,true)`→`engine.navigate`→JNI→`Session::navigate` ゆえ **Session 側傍受で Java 改変ゼロ**。⚠️ただし `loadUrl(...,true)` は履歴に積むので、host が決定リンクを履歴に積まないのと揃えるなら Java 側に 1 分岐か native からの通知が要る＝plan で決める。）
2. **Android shell 永続（ブックマーク・履歴・resource policy）** — `hal::Storage` スロットは埋まったが Java 側 reader がまだ無い（`impl hal::Storage for AndroidStorage` は現状 production reader ゼロ）。⚠️**設計判断が要る**: 素朴に JNI で `get/put/remove` を Java へ出すと、`crates/shell-host/src/resource_policy.rs`（**370 行の純ロジック＋serde_json**＝ImageMode/Pattern マッチ・wildcard 昇格）を Java へ再実装することになり、本 closure が避けた重複を作る。**根本対策は同じ形**——resource_policy を no_std core crate へ昇格し（serde_json は `alloc` feature か、cookie blob 同型の行指向直列化へ置換）、JNI には**狭い操作**（`setImageMode(host,mode)`・`isBlacklisted(url)`・`toggleAlways(host)`）だけを出す。ブックマーク/履歴は素の key-value なので JNI 直でよい。
3. **Android の policy UI（cookie/network）** — 上記 1 の「about: ページ共有 crate」に載れば **overlay を作らずに**出せる（host は実装済み・ページ生成を共有するだけ）。net ログの保持（現状 logcat 1 行）を格上げする reader がここで生まれる。`loading-panel` の overlay に相乗りする案より工数が小さく、host/Android の表示が構造的に一致する。
4. **host 側 follow-up**: net-inspector の後続 hop spec ログ化（strip の実データ表示＝Android の logcat 依存も外れる）／same-site 再付与の enforce／C ビューポート描画／POST・Referer（trait 変更＝engine 波及の大物）。

⚠️ 既知フレーク＝並列複数 crate 実行で稀に shell-host 既存永続テストが env ベース TestProfile 競合で失敗（`--test-threads=1` は常緑・機能欠陥でない）。

## 5. ⚠️doc-debt / 既知

- **本 closure 由来の clippy ゼロ**（回収時に `while sync {}` が `while_immutable_condition` で deny されたため `if sync { loop { … } }` へ直した）。**解消した既存ブロッカー**: `hal-android` のテスト target が `E0716`（`format_args!` の一時値を文をまたいで借用）で **clippy から compile 不能**だった→1 文に閉じた。**残る既存 doc-debt（未変更）**: `hal-android/net.rs` の `iter_cloned_collect`・`session.rs` の `video_rect_px` 未使用／`fetchmin/cookie.rs` nonminimal_bool／`shell-host/main.rs` collapsible_match／`httpmin/tests.rs` manual_repeat_n・bool_assert／`hal-host/net.rs` type_complexity(test)／`layout`/`style`/`engine` の既存複数。
- **honest scope（本 closure）**: Android の policy UI なし（policy は**既定値のみ**・host のプロファイルとは別 store）／**egress の対話 gate なし**（常時 silent strip＝roadmap/21 §5 に起票）／net ログは logcat 1 行のみ（保持・Network タブなし）／shell 永続の Java 配線なし／`file://` は Android 非対応のまま／**ストレージ枯渇時は「永続なしで継続」＝UI 通知なし**（logcat の error のみ・`pm clear` では空き容量は増えない）／**API19 実機検証は恒久的に不可**。
- **architecture 昇格の準備が進んだ**: roadmap/06 は **実3 検証済**（残＝人間 ratify）。昇格時に architecture/00 の crate 一覧へ **`fetchmin` と `storemin`**、architecture/02 へ `AndroidStorage`（libc・storemin 共有）と「Android は egress 常時非対話」を記録する（予約済み）。
- **時刻源は端末時計**（`libc::time`）＝時計が飛んだ機体では cookie 失効・freshness が一斉に倒れる既知の劣化（cache は失っても正しさに影響せず・cookie は再ログインで復帰）。
- 検証用スクリプト（ローカルサーバ）はセッション scratchpad にのみ置いた（repo に入れていない）。再現手順は [`implement/34 §5.1`](../implement/34_android_http_state_plan.md)。

## 6. 作業教訓（本セッション）

- **「移植」の対象を見極めると新規実装は 1 つに縮む**: Android 永続層の当初案は「Java へマッチングロジックを忠実移植」だったが、実際に OS 依存なのは **byte 読み書きだけ**で、判定ロジックは全部すでに no_std 純粋計算だった。∴ 建てたのは `hal::Storage` 実装 1 つ。**鉄律（移植性最上位）は「移植時に書く量が最小になっているか」で事後検証できる**。
- **壊れ方が OS に依らないなら、正しさは共有 crate に置く**: キー字種・temp 名書式・GC 述語・採番が実装間で食い違えば必ず退行する（GC が本体を消す／temp が本体として読まれる）。`storemin`＋`RawFs` で「byte を触る面」だけを OS 側に残した。
- **enforce を入れるときは観測点を同時に作る**: silent strip は Disposition にも spec ログにも現れないため、そのままでは「効いているか」を誰も確認できず、退行しても気付けない。カウンタ 1 つ（`take_stripped`）で検証項目が**実行可能**になり、実機で `egress_strip=1` を実測できた。**「観測できない enforce」はレビューで Major になる**。
- **危険を導入して回復手段を次 closure に置かない**: HTTP キャッシュを入れる commit にリロード導線を含めた（無いとアプリのデータ削除しか回復手段が無い）。**「入れた機能が誤作動したときの戻り道」を同じ closure に入れる**のが正しい分割。
- **`mkdir` 成功は「書ける」を意味しない**: 永続に依存する機能（cookie/cache/policy）は、書けない dir では**黙って無効**になる。初期化に put→get→remove の実プローブを入れて fail-fast する（`cookie-policy` の「silently ineffective」教訓と同族）。
- **実機検証の再現性はプロダクト機能で買える**: VIEW インテントを足したことで `am start -a VIEW -d <url>` で任意 URL へ遷移でき、日本語 IME 下の不安定なアドレスバー入力に依存しなくなった。`adb reverse`＋ローカル echo サーバで「送出ヘッダを実測」できる形にすると、privacy enforce のような**目に見えない挙動**も落ちる試験にできる。
- **durability は「データ種別 × 3 段」で決める**: ①crash consistency（rename atomicity）②電源断
  durability（失うと困る cookie/policy は temp を fsync）③rename 自体の durability（非目標＝失われても
  旧完全）。**加えて「再生成可能なデータ」には fsync を課さない**——put 頻度が高い経路に fsync を
  入れると単一 UI/engine スレッドを直列に塞ぐ。既定は安全側にし、呼び手が「再生成できる」と
  宣言したときだけ省く（レビュー M-2 の回収形。正典＝DEVELOPMENT §4.1-4 へ accrue 済）。
- **検出と fail-fast は別の判断**: 書き込みプローブ（正しい）を一律 fail-fast に繋いだ結果、
  「一過性のストレージ枯渇でブラウザが起動不能」という**元の劣化より重い故障**を作っていた。
  errno で分け、一過性は degrade・恒久的な設定不備は fail-fast（レビュー M-3）。
- **「初回ロード判定」を状態フラグ 1 個に頼ると入口が壊れる**: VIEW インテントの URL を
  `app.currentUrl() == null` でだけ見ていたため、戻るで Activity を破棄した後（プロセス生存）に
  他アプリのリンクを踏むと古いページが出た。**Activity インスタンスの寿命に紐づく `pendingUrl` を
  `onCreate`（`savedInstanceState == null`）で控える**のが正しい形（回転と新規起動の区別は
  savedInstanceState が持っている）。
- **「回収した」ことをテストで固定しないと、次の変更で静かに失われる**: プローブも reload の
  フラグ寿命も RawFs の防御も、実装を潰しても既存テストは全部緑だった（レビュー m-1/m-2/m-7）。
  **回収機構にはミューテーションで落ちることを確認したテストを対で足す**。
