# handoff 2026-07-22（夜間・無人/自律実行想定）— A3 実装フェーズ（resource-policy＋request-spec-core 完遂）＋実機ワークフロー同梱

> **更新 2026-07-22（続）**: host-only の **`request-spec-core`（roadmap/23 P1）を完遂**（commit `a82e6b4`/`2c067c7`・implement/27・独立コードレビュー APPROVE→Minor-1 回収・§1 as-built）。実機は本セッションも未接続（`adb devices` 空）。**次のおすすめ＝§3 `net-inspector`（host・request-spec-core の直接の続き）or 実機接続時 §1 `policy-panel`**。

> **これは何か**: 次の**夜間・無人セッション**の**現在の入口**。設計は A1/A2 済＋A3（cookie/egress/自動取得）とその具体化（リソース・フィルタ＝roadmap/22・編集可能リクエスト記述子＝roadmap/23）まで**設計＋独立レビュー APPROVE 済**。**本セッションからは「設計→実装」順にロードマップを実装で片付ける**（user 指示 2026-07-22）。
>
> **この handoff の狙い**: 無人でも確実に前進できるよう、**初手を host-only（実機不要）に固定**し、実機タスクは**条件付き**で明示、**実機ワークフローを本 doc に自己完結で同梱**する。詳細な設計履歴は前 handoff [`2026-07-22_handoff_night_a3_design.md`](2026-07-22_handoff_night_a3_design.md)（4 closure 設計の全記録）。
>
> **必読順**: ルート `CLAUDE.md` → [`design/DEVELOPMENT.md`](../design/DEVELOPMENT.md)（**§1.1 鉄律・§1.2 設計原則＝法律**・§5.1 デモ特例・§5.4 レビュー規約・§5.5 commit）→ 着手する closure の roadmap doc（下記 §2）→ 本 doc §3（実機）・§4（自律実行の型）。

## 1. 現在地（要点・詳細は前 handoff）

- **候補 A（脅威耐性・資源姿勢）**: A1 資源バジェット済・A2 遅延読込（engine＋Android）済・**A3 細粒度ポリシー層＝`roadmap/21` 設計＋独立レビュー APPROVE 済**・phasing ①`autofetch-policy`＝**host 実装済**（commit `8d3c48d`）→**`resource-policy`（roadmap/22 P1）へ発展・host 実装完遂**（commit `015bc86`/`c6af732`/`06ea2e1`・implement/26・独立コードレビュー APPROVE with minor→Minor2/Nit2 回収済）。
- **`resource-policy` の as-built**: per-site `{ImageMode(Placeholder/Always)＋blacklist(Exact/HostSuffix/PathPrefix)}`＝`shell-host/src/resource_policy.rs`（純ロジック＋serde・engine/fetchmin 非依存）。engine は **read-only getter `image_manifest` を additive 追加のみ**（`crates/engine/src/lib.rs`・既存 fetch 経路無改変＝鉄律実証）。wiring＝`maybe_autofetch` が Always site で **blacklist 尊重**（空=`load_all_images` 高速路 byte 一致・非空=manifest を per-item ゲート）。**旧 `autofetch_sites`→`resource_policy` 移行済**（包含読み・**新 store の読み戻し確認後にのみ旧キー撤去**＝put 失敗時のデータ喪失回避・[[atomic-persistence-review-lens]] 項4/5）。`Cmd+Shift+I`=`toggle_image_always`。**blacklist 作成 UI・wildcard 昇格の適用・per-item 選択は P2 `policy-panel`**（`add_blacklist_url`/`promotion_suggestions` は P1 で純ロジック実装済＝`#[allow(dead_code)]`・§7.1 deliverable）。
- **`request-spec-core`（roadmap/23 P1）＝host 実装完遂**（commit `a82e6b4`/`2c067c7`・implement/27・独立コードレビュー APPROVE→Minor-1 回収）。**as-built**: httpmin の `send_request` を **`build_spec`→`to_wire` の 2 段**へリファクタ（`crates/httpmin/src/spec.rs` 新設・no_std/alloc のみ・engine/hal trait 無改変＝鉄律）。RequestSpec＝`{method: Method::Get, url, query: {raw/params/edited}, headers: Vec<Header{name,value,source}>}`＋由来タグ `Source{Intrinsic/Cookie/QueryParam/Conditional/Referer/UserEdited}`。**M1（回帰の芯）**＝未編集 spec の to_wire が旧 send_request と **byte 一致**（生 query を直列化の権威に温存・verbatim／編集時のみ params から canonical 再直列化）＝**既存全経路テストが新2段を透過して無改変で緑＝実質の等価証明**。**M2**＝全ヘッダ＋編集 query の wire 注入ガードを **to_wire 単一点**で再適用（`Source::UserEdited` は信頼できない入力源）。純関数 `to_curl`/`strip`/`apply_edit`＝**P1 で実装済＋test のみ**（production 呼び手は後続 net-inspector/egress-consent。`pub` ゆえ dead_code 化せず）。
- **設計のみ済（実装待ち）**: `roadmap/22` **P2 `policy-panel`（Android・実機必須）**。独立設計レビュー APPROVE 済。
- **健全性**: `cargo test --workspace` **358 緑・lib clippy 警告ゼロ**・tree クリーン（未追跡 `docs/reference/uBlock-master`＝user 参照素材・commit 対象外）。README.md も新設済（commit `dfc5181`）。⚠️**doc-debt（本セッション発見）**: `crates/httpmin/src/tests.rs:445,463`（**既存テストコード・本 closure 未変更**）に clippy `manual_repeat_n` 警告 2 件＝clippy 更新で表面化（`--all-targets` 時のみ・`repeat().take()`→`repeat_n()`）。lib は 0。次セッションで機械修正可。
- 設計正典＝[`DEVELOPMENT §1.2`](../design/DEVELOPMENT.md)・closure 台帳＝[`GLOSSARY`](../design/GLOSSARY.md)・脅威モデル＝[`roadmap/19`](../design/roadmap/19_threat_hardening.md)。

## 2. 今夜やること（おすすめ順・**host-only / 実機必須を明示**）

> **無人の鉄則**: 各 closure は必ずフルサイクル（設計→独立**設計**レビュー→回収→実装→検証→独立**コード**レビュー→回収→commit・[`DEVELOPMENT §5.4`](../design/DEVELOPMENT.md)）。設計は上記 roadmap で APPROVE 済ゆえ実装 closure は**実装計画（implement/NN）→実装→検証→独立コードレビュー→commit**。**デモ特例 §5.1**＝独立 APPROVE＋ログで人間 ratify 相当。REQUEST_CHANGES は `SendMessage` で同一 reviewer を context 保持のまま回収。

0. ~~**`resource-policy`（roadmap/22 P1）**~~ — **✅完遂**。 ~~**`request-spec-core`（roadmap/23 P1）**~~ — **✅完遂（2026-07-22・§1 as-built 参照・commit `a82e6b4`/`2c067c7`）**。次は下記 §1 `policy-panel`（実機接続時）or §3 `net-inspector`（host 先行・request-spec-core の直接の続き）。
1. **【実機必須・おすすめ】`policy-panel`（roadmap/22 P2）** — [`roadmap/22 §2`](../design/roadmap/22_resource_filter.md)。app_icon→overlay パネル（`contentFrame` FrameLayout に動画 overlay と同機構で重ねる）＋topbar `[app_icon][URL][menu_icon]`（Go は IME action へ）＋Loading（画像）タブ。JNI に画像 manifest getter（**engine `image_manifest` は実装済**＝getter を JNI へ橋渡し）＋許可/blacklist 呼び手（P1 の `resource_policy` を Java UI から駆動＝`add_blacklist_url`/`promotion_suggestions`/per-item 許可の production 呼び手はここで加わる）。engine 無改変・getter パターン。**実機 KYV43 で視認（§3）**。**adb 切断中は §2 host-only へ**。
2. ~~**`request-spec-core`（roadmap/23 P1）**~~ — **✅完遂（§1 as-built）**。RequestSpec/build_spec/to_wire/to_curl/strip/apply_edit は `crates/httpmin/src/spec.rs` に在る（`pub mod spec`）。
3. **【host 先行・おすすめ・request-spec-core の続き】`net-inspector`（roadmap/22 §7＋23）** — [`roadmap/23 §7-2`](../design/roadmap/23_request_spec.md)＋[`roadmap/22 §7`](../design/roadmap/22_resource_filter.md)。各 fetch の RequestSpec（`spec::build_spec` で生成済）＋応答サマリを **Net 実装内ログ**に残し、shell が getter で読む（cookie/cache と同じ「Net 実装内・trait 面不変」流儀・[`roadmap/06`](../design/roadmap/06_http_state.md) 同型）＋パネル Network タブ（検査・`to_curl` エクスポート）。**⚠️Nit-1（本セッション記録）**: `to_curl` は現状 `to_wire` の wire ガードを通さない（single-quote 内でシェル注入は不成立だが生バイト混入可）＝net-inspector 配線時に `to_curl` を `Result` 化 or export 前に検査前置を検討。
4. **【host-only・大物】C ビューポート単位描画** — [`roadmap/04 backlog`](../design/roadmap/04_backlog.md)・[`roadmap/19 §7`](../design/roadmap/19_threat_hardening.md)。全ページ RGBA から脱却・スクロール時に必要域だけ再描画。**未設計＝まず設計から**（夜間は設計＋設計レビューまで現実的）。
5. **【host 先行】`cookie-policy`（roadmap/21 §4）** — per-origin cookie 可否。`fetchmin::policy`＋jar hook gate＋UI。**Android は下記 doc-debt/roadmap/06 §8 配線が前提**。
6. **【host-only・小・任意】doc-debt 回収** — [`architecture/02`](../design/architecture/02_hal_contract.md) の旧 `ureq` 記述を [`roadmap/06 §昇格予約`](../design/roadmap/06_http_state.md) どおり回収（cookie-policy の前提整備）。
7. **`egress-consent`（roadmap/21 §5＋23・最難）** — **`request-spec-core` 完了後**に着手し `RequestSpec`/`take_pending_request` を回収。iframe-follow も合流。
8. **他 backlog**（host-only 安全）: テーブル `<caption>`/`<colgroup>`・cross-page `path#foo` 遷移後スクロール・フォーム部品オーバーレイ等。

> **無人時の選び方**: **実機が使えるか `adb devices` で確認**（§3）。使えるなら §1 `policy-panel`（resource-policy を Android UI へ露出＝実装→実機視認を一気通貫）。使えない/切断されたら **host-only（§3 `net-inspector`・§4 C 設計・§6 doc-debt）で進める**。**§0 の resource-policy・request-spec-core はいずれも完遂済**ゆえ初手は §1（実機時）か §3 `net-inspector`（host・request-spec-core の直接の続き＝RequestSpec ログを Net 実装内に残す）。**doc-debt §6 と httpmin tests.rs の clippy 2 件（§1 末尾）は小物で任意**。

## 3. 実機（KYV43）ワークフロー — 自己完結

> **まず `adb devices` で接続確認**。落ちていれば host-only タスク（§2 の §0・§2・§4・§6）へ切替。以下は前セッションで確立した型（[[android-build-toolchain]]）。**接続状態は session ごとに変わる＝本 doc は「使えるなら」の手順**。

- **機体**: KYV43（京セラ/au・Android 7.1.2・**API25**・arm64-v8a〔armeabi-v7a 互換〕）。**シリアル `179609313184`**。パッケージ `jp.legacybrother.shell`・Activity `.BrowserActivity`。
- **adb 準備**: emulator-5554 が居ることがある → `export ANDROID_SERIAL=179609313184`（物理機固定）。`export PATH="$HOME/Library/Android/sdk/platform-tools:$PATH"`。
- **⚠️ 夜間は sleep しがち**: 操作前に `adb shell input keyevent 224`(WAKEUP)→`82`(キーガード解除)。**screencap が真っ黒(~10KB)なら sleep**。
- **ビルド→インストール→起動**: `android/build_apk.sh` → `adb install -r android/legacy_brother.apk` → `adb shell am start -n jp.legacybrother.shell/.BrowserActivity`。
- **画面確認**: `adb shell screencap -p /sdcard/x.png` → `adb pull /sdcard/x.png <scratchpad>` → Read（端末側で撮る＝ホスト録画権限問題を回避）。
- **fixture 配信**: `adb reverse tcp:8091 tcp:8091` ＋ ホストで `cd tests && python3 -m http.server 8091`。既存 fixture＝`tests/images.html`（画像）・`tests/anchor.html`（#anchor）・`tests/video_play.html`（動画）。**resource-policy/panel 用に画像複数＋種別混在の fixture を足すとよい**。
- **ログ判別**: `adb logcat -c` → 操作 → `adb logcat -d | grep -iE "legacy_brother"`。**net fetch の有無で navigate/scroll/取得を判別**（例：blacklist した URL が再 fetch されないことを logcat で実証）。
- **⚠️ アドレスバー混線**: 前 URL が残ると `新+旧` に混線（404 の元）。tap→`keyevent 123`(MOVE_END)→**60 回 DEL**（`for i in $(seq 1 6); do adb shell input keyevent 67 67 67 67 67 67 67 67 67 67; done`）→`input text`（`: / .` を素通し）→GO。**リンク/UI タップ座標は想定より狭い**（screencap の要素中心を狙う・数 px 下で miss）。
- **API19 スモークは別機体待ち**（KYV43=API25）。

## 4. 自律実行の型（鉄律・レビュー・教訓）

- **ホスト検証**: `cargo test --workspace`（**323 緑**・`source "$HOME/.cargo/env"`）。`jni.rs` は `#[cfg(target_os="android")]` ゆえホスト test 未コンパイル＝**APK ビルドで検証**。`cargo run -q -p shell-host --example render_fixture -- <URL> <out.png> [幅] [scale] [all]`（PNG を Read 視認）。**一時 PNG はセッション scratchpad へ**（repo 直下に置いたら commit 前に消す）。shell-host のテストは稀に 1 件 flaky（永続化/tmp レース・単独再実行で緑）。
- **レビュー規約**（[`DEVELOPMENT §5.4`](../design/DEVELOPMENT.md)）: 独立 `reviewer` サブエージェント・blocker/Major/Minor＋CONFIRMED/PLAUSIBLE・**主張は自分の cargo test/grep で裏取り**。APPROVE with minor は Minor 回収後 commit。REQUEST_CHANGES は `SendMessage` で同一 reviewer を context 保持のまま再開して回収（本セッションで多用・有効）。**デモ特例 §5.1**＝独立 APPROVE＋ログで人間 ratify 相当＝無人でも closure 進行可。
- **鉄律の型（実装版・本セッションで実証）**: **engine 無改変**を最優先。純ロジックは no_std core（fetchmin/httpmin・engine 本体でなく）→ 状態/UI/永続は shell → JNI getter（android-only）→ Java 配線。**trait 面変更は additive 最小**（例 `NetError::EgressBlocked` 1 variant）。**既存前例に乗る**（`set_force_revalidate`＝shell が Net 内状態を setter 駆動・trait 面不変・`hal-host/src/net.rs:43`）。既存 device 検証済み経路に触れず blast radius 最小化。
- **⚠️ 作業教訓（継続・本セッションで再実証）**: **① 権威 doc を精読してから着手**（roadmap/06 §6 の意図的逸脱が A3 の中心制約だと精読で把握）。**② 主張・伝聞は grep/実コードで裏取る**（「全取得トグル実装済み」の思い込みを `grep load_all_images` で覆した）。**③ Edit が稀にテキスト化し未実行**→編集後は grep/build で反映を裏取る。**④ 設計レビューは fail-open を突く**（egress arm の位置依存→URL アンカーへ）。**⑤ commit は日本語・細かく・`git add -A` 禁止**（明示 add＋`git status --short`/`git diff --cached --name-status` で確認）。
- **移行の注意（resource-policy 実装時）**: 既存 `autofetch-policy` は per-site 設定を `hal::Storage` キー `autofetch_sites`（host 集合・`shell-host/src/main.rs:223-232`）に永続済。`resource_policy` へ**包含読みで移行**しデータ喪失を避ける（roadmap/22 §4）。

## 5. 参照

- 設計 SoT: [`roadmap/21`](../design/roadmap/21_site_policy.md)（A3 ポリシー層・cookie/egress）・[`roadmap/22`](../design/roadmap/22_resource_filter.md)（リソース・フィルタ＋Android UI）・[`roadmap/23`](../design/roadmap/23_request_spec.md)（RequestSpec）・[`roadmap/06`](../design/roadmap/06_http_state.md)（httpmin/fetchmin・Android 配線残）。
- 実装済み参照: [`implement/25`](../implement/25_autofetch_policy_plan.md)（autofetch-policy）・`crates/shell-host/src/main.rs`（host shell）・`android/src/jp/legacybrother/shell/BrowserActivity.java`（Android UI 構造）。
- 詳細な設計履歴（本セッションの 4 closure）: [`2026-07-22_handoff_night_a3_design.md`](2026-07-22_handoff_night_a3_design.md)。
- user 参照素材: `docs/reference/uBlock-master`（コンテンツブロッカーの意匠・resource-filter の参考・commit 対象外）。
