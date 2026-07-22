# handoff — loading-panel（policy-panel 第1増分・実機 KYV43 検証完遂）2026-07-22 夜

> **現在の入口**。実装フェーズ・夜間=無人/自律実行想定。前 handoff＝`2026-07-22_handoff_night_impl_start.md`（resource-policy／request-spec-core 完遂）。

## 0. このセッションの成果（1 closure・full-cycle・実機検証済）

closure **`loading-panel`**（roadmap/22 §7.2 の `policy-panel` **第1増分**）を設計方針確認→実装計画→実装→独立コードレビュー→回収→**実機（KYV43）検証**→commit までフルサイクルで完遂。

| commit | 内容 |
|---|---|
| `b3eaa4c` | doc/implement: 実装計画（implement/28）|
| `0ec6fb2` | feat(hal-android): manifest getter＋batch loadImages（Session/JNI/NativeEngine 宣言）|
| `531a821` | feat(android): 読み込みパネル（Java UI）|
| `89690b4` | fix: レビュー Minor-1/Nit-2 回収 |

`cargo test --workspace` **362 緑**（+4＝hal-android session）。engine 無改変（`git diff` 空で reviewer 確認）＝鉄律実証。tree クリーン（未追跡は `docs/reference/uBlock-master`＝user 参照素材・commit 対象外）。

## 1. スコープ判断（重要・なぜ policy-panel をそのまま実装しなかったか）

roadmap/22 §7.2 の `policy-panel` は「overlay パネル＋topbar app|URL|menu＋P1 ポリシーの Java 露出（許可/**blacklist** 呼び手）」を束ねる。だが調査で判明した非自明事実:

- **Android には永続層が皆無**（`hal::Storage` 実装なし・SharedPreferences 未使用・bookmarks/history すら host 専用）。Android は navigate/back のみの純ビューア。
- `resource_policy`（per-site 画像モード＋blacklist・`shell-host/src/resource_policy.rs`）は **host の std バイナリ**にあり、hal-android（`#![no_std]`）からは使えない。
- 鉄律「状態/UI/blacklist は shell」に照らすと **Android の shell は Java 層**。∴ per-site 永続は Android では Java（SharedPreferences）に建てる**新サブシステム**＝独立した相応の作業。

これを UI パネルと同一差分に詰めると巨大・査読困難。hal-android を増分 1〜5 に割った流儀に倣い分割し、本 closure は **パネル土台＋manifest 露出＋即時取得**に絞った（＝`loading-panel`）。永続（Always の再訪保持・blacklist）は follow-up `policy-store-android` へ（§3）。

## 2. as-built（loading-panel）

**engine 無改変**（既存 read-only `Engine::image_manifest`〔roadmap/22 P1 で追加済〕＋既存 `load_image` のみ）・**hal trait 無改変**。新規は hal-android Session＋JNI＋Java shell に閉じる。

- **Session**（`crates/hal-android/src/session.rs`）: `manifest: Vec<ResourceCandidate>` を `frame` と同じ render epoch でキャッシュ（navigate/rerender/load_image/新 `load_images` で `refresh_manifest`）。`image_manifest` は doc の純関数ゆえ count→index の 2 コールに安定スナップショットを与える（video の `frame.videos` と同型）。getter `image_manifest_len/node/url`、バッチ `load_images(nodes,w,scale)`＝複数 node を `engine.load_image` でループ→**最後に 1 回だけ render**（n 回 reflow 回避）。ホストテスト 4 件（列挙・navigate 前空・バッチ・空/範囲外無害・doc 未保持 CODE_INTERNAL）。
- **JNI**（`jni.rs`）＋`NativeEngine.java`: `imageManifestCount/Node/Url`＋`loadImages`（`int[]` を新ヘルパ `read_int_array` で受ける・`frameVideo*`/`framePixels` と同型・全 unsafe に SAFETY・単一スレッド契約）。
- **Java shell**: `ImageCandidate`（node+url の immutable DTO）・`LoadingPanel`（`contentFrame` の子＝overlay ボトムシート・背後ページ描画継続＝VideoOverlay と同機構・`root.setClickable(true)` で余白タッチ透過を防止・**永続資源なし**）・`EngineThread`（`onImageManifest`/`requestImageManifest`/`pullImageManifest`＝`pullVideos` と同型／`loadImages` バッチ＝`loadImage` と同順で非破壊に動画状態保持）・`BrowserActivity`（topbar `[≡ app_icon][アドレスバー]`＝**Go 撤去**〔IME_ACTION_GO へ一本化・既配線〕／`togglePanel`〔開く時 manifest 要求〕／`LoadingPanel.Host`〔destroyed ガード〕／navigate 開始でパネル hide＝候補もクリア）。

## 3. 実機検証（KYV43・Android 7.1.2・[[android-build-toolchain]] §実機テストの型）

`adb reverse tcp:8091` ＋ ホスト `python3 -m http.server 8091`（`tests/`）で `tests/images.html`（img 6・壊れ `missing.png`・リンク内含む）を出し screencap 視認:

- topbar `[≡][URL]`（Go 撤去）表示 ✓
- ≡ タップ→**overlay ボトムシート**が下からせり上がり、**背後ページは描画継続** ✓（roadmap/22 §2 の overlay 形式）
- Loading タブが **manifest 全候補を列挙**（下方の未スクロール分・壊れ `missing.png` も候補・URL は中央省略）✓
- per-item「取得」→当該画像取得＋行が「取得済」淡色化（楽観フィードバック）✓
- 「全取得」→**バッチで全画像描画**（logcat で 1 バッチ fetch＝stripes/photo/wide/missing 確認）＋パネル自動クローズ ✓
- 「閉じる」→非表示 ✓
- **回転で crash なし**・パネルが画面幅に適応（横向きで全 URL 表示）✓
- 別ページへ navigate→再オープンで**前ページの候補が残らない**（Minor-1 回収＝画像 0 ページ/error ページで「画像候補はありません」）✓
- logcat に FATAL/panic なし ✓

⚠️ADB 入力の癖: 日本語 IME 下で navigate の GO（teal → ボタン・座標≈965,1690）は**一度で発火しないことがある**（合成状態・要リトライ／二度押し）。コードでなく入力自動化の問題。

## 4. 独立コードレビュー

reviewer 独立レビュー＝**APPROVE with minor**（Major 0 / Minor 1 / Nit 2）。鉄律（engine/hal trait 無改変を `git diff` で確認）・単一スレッド契約・JNI 安全性（SAFETY・null/負値/範囲外ガード・`new_byte_array` の ExceptionClear 整合）・manifest epoch 整合・テスト網羅を実コードで裏取り。
- **Minor-1/Nit-1**（回収済）: `hide()` が候補を残し再オープンで stale 表示＋古い node で取得しうる（`load_one` が no-op 弾き＝安全側だが UX）。→`hide()` で listBox/candidates クリア。
- **Nit-2**（回収済）: `read_int_array` の 0 長分岐を `read_byte_array` と統一。

## 5. 次のおすすめ順

1. **`policy-store-android`（follow-up・中〜大・実機）** — Android に SharedPreferences ベースの Java shell 永続層を建て、per-site「常に全取得」の再訪保持＋blacklist（Exact/HostSuffix/PathPrefix マッチ＋wildcard 昇格）を loading-panel に載せる。**blacklist 作成の production 呼び手はここ**。⚠️host の `resource_policy`（Rust）とマッチングロジックが並行実装になる（host shell=Rust／android shell=Java＝別 shell の別 store）＝忠実な移植＋device 検証必須。menu_icon（bookmarks/history/settings）も永続に相乗り可。
2. **`net-inspector`（roadmap/22 §7.3＋23・host）** — request-spec-core の直接の続き。各 fetch の RequestSpec を Net 実装内ログに残し Network タブへ。⚠️Nit（前 handoff）=`to_curl` は wire ガード未通過ゆえ配線時に Result 化検討。loading-panel の overlay パネルに Network タブを足す形（本 closure でタブ土台は単一ペイン・タブ化の余地をコメントで残した）。
3. **`cookie-policy`（roadmap/21・host 先行）**／**C ビューポート単位描画（大物・設計から）**／**`egress-consent`（21+23・最難）**。
4. **doc-debt**: architecture/02 の旧 ureq 記述回収／architecture 昇格（02/03/06/10・device/視覚残）。

## 6. ⚠️doc-debt / 既知

- **既存 clippy（本 closure 由来でない・hal-android lib host --lib）**: `net.rs:139` `iter_cloned_collect`／`session.rs` `video_rect_px` dead_code（android 限定 jni.rs からのみ使用ゆえ host --lib で dead）。触っていない。回収は別途。
- **前 handoff の doc-debt 継続**: `httpmin/src/tests.rs:445,463` の `manual_repeat_n` 2 件（既存）。
- **architecture 昇格予約**: loading-panel の overlay パネル・manifest 露出・batch loadImages は検証後 architecture/00（Android UI）・01（engine API 参照）へ吸収予定（roadmap/22 §昇格先予約）。closure を GLOSSARY へ。

## 7. 作業教訓（本セッション）

- **調査で設計 doc の前提を覆したら honest に scope を割る**: roadmap/22 §7.2 は blacklist 呼び手を policy-panel に含めるが、Android の永続層皆無を実コードで確認し、パネル土台と永続を別 closure に分けた（増分主義＝hal-android の流儀）。
- **鉄律の型（Android 増分）**: engine の read-only getter を JNI で露出（getter パターン）・取得実行は既存 API・状態/UI は Java shell・全 unsafe に SAFETY・単一 engine thread 契約は `engineHandler.post` 経由で機械的に守る。
- **実機入力の癖を記録**: IME GO はリトライ前提（§3）。screencap+pull で端末側撮影＝ホスト権限問題を回避。
