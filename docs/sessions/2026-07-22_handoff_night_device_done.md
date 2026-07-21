# handoff 2026-07-22（夜間・続き）— 実機 2 closure 完遂（A2 Android 配線／#anchor Android UI）・次は A3 or C（大物・設計から）

> **これは何か**: fresh セッション再開用 pointer 集＝**現在の入口**。前入口 [`2026-07-22_handoff_night_device.md`](2026-07-22_handoff_night_device.md)（A2 遅延読込 完遂→実機タスク＋B 分離禁則が次）の続きとして、本セッションで **§2-0 A2 の Android 配線（tap-to-load image）** と **§2-1 #anchor Android UI（実スクロール）** を実機（KYV43）検証込みで完遂。加えて **§2-2 B 分離禁則は「実態の大半が既に充足済」と判明**（下記 §3）。tree クリーン・全 commit 済。
>
> **必読順**: ルート `CLAUDE.md` → [`design/DEVELOPMENT.md`](../design/DEVELOPMENT.md)（**§1.2 設計原則＝法律**・レビュー規約 §5.4・**デモ特例 §5.1＝独立レビュー APPROVE＋ログで人間 ratify 相当＝無人でも closure 進行可**・commit §5.5） → [`architecture/00`](../design/architecture/00_overview.md)・[`01`](../design/architecture/01_engine_pipeline.md)・[`02`](../design/architecture/02_hal_contract.md) → 着手する closure の roadmap/implement doc → 本 doc §4（環境・実機の型）。

## 1. 本セッションで完遂した項目（working tree クリーン）

1. **§2-0 A2 の Android 配線（tap-to-load image）完遂** — commit `5da5931`（closure=`lazy-resources` の Android follow-up・9 ファイル）。[`implement/23`](../implement/23_lazy_image_android_plan.md)・[`roadmap/20 §8`](../design/roadmap/20_lazy_resources.md)。未取得画像 placeholder をタップ→当該画像だけ取得して再 render。
   - **engine 無改変**（鉄律）。追加＝hal-android `session.rs`（`hit_image`/`load_image`＋host テスト 4・`PagesNet` で成功パス本検証）・`jni.rs`（`hitImage`→node/-1・`loadImage`→エラーコード）＋Java shell（`NativeEngine` 宣言・`EngineThread` の onLink 拡張〔hitLink と同一 pageX/pageY で hitImage も 1 往復 pull しエコーバック〕＋`loadImage`〔scrollY 保持〕・`BrowserActivity` の順序分岐 **link→video→image**・`VideoOverlayManager` の `togglePlaybackAt` boolean 化）。
   - **設計レビュー Major 回収の核心**: 画像タップ後の動画追従を rebuild（`setVideos`→`clear()`＝tap-play/pause §9・unmute §10 の再生/音声/pause 状態を破壊）でなく、**構造同一時に `Overlay.info` 差し替え＋`reposition` のみの非破壊 `updateRects`**（新 `onVideoRects`/`notifyVideoRects`・`Overlay.info` を final→可変）にした。navigate/rerender の rebuild 経路は無改変＝device 検証済み挙動を保存。
   - **実機 KYV43 検証**（`tests/images.html`）: (a) 裸 img タップ→当該 URL 1 fetch のみ（logcat 実証）・(b) `<a><img>` タップ→basic.html 遷移（リンク優先）・(c) スクロール保持・(d) broken→alt フォールバック。ロード時に画像 fetch 皆無（load 遅延）も実証。
   - 独立設計レビュー REQUEST_CHANGES→回収→APPROVE・独立コードレビュー APPROVE with minor（doc 文言のみ回収）。

2. **§2-1 #anchor Android UI（実スクロール）完遂** — commit `ddbcae8`（closure=`in-page-anchor` の Android follow-up・9 ファイル）。[`implement/24`](../implement/24_anchor_android_plan.md)・[`architecture/01 §7`](../design/architecture/01_engine_pipeline.md)。従来 no-op だったアンカータップに実スクロールを配線。
   - **engine 無改変**（鉄律）。`session.rs::hit_link` がアンカー（`anchor_y=Some`）を skip していた穴を **`hit_anchor`（anchor_y.is_some のヒットテスト→目標 Y physical px を floor）** で埋める。`jni.rs::hitAnchor`（目標 Y/-1）・`NativeEngine` 宣言・`EngineThread` の onLink に `anchorY` 追加＋新 `scrollTo`（`scrollBy` と同型の絶対指定・scrollY を engine thread が所有・`clampScroll→blit→notifyScroll` のみで**再フェッチ・再 render しない＝reload 退行防止**）・`BrowserActivity` の順序分岐 **link→anchor→video→image**。fixture `tests/anchor.html` 新規。
   - **実機 KYV43 検証**: アンカータップ→`#bottom` が画面上端に着地（後続本文で clamp されず）・**URL 不変・net fetch 皆無**（reload 退行なし）・navigate リンクは basic.html へ遷移（順序変更の回帰なし）。
   - 独立設計レビュー APPROVE with minor→回収（正典リンク訂正〔roadmap/13 撤去済→architecture/01 §7・§8〕・fixture 上端着地の決定化・2 分割 getter 等価前提の明記）・独立コードレビュー APPROVE with minor→Nit-1（テスト pass-through 強化）回収。

3. **§2-2 B 分離禁則の実態調査＋backlog 訂正** — commit `0dc3244`（doc-only）。**分離禁則の主眼は既に充足済**と判明（`inline.rs::collect_units:178-195`）: 非 CJK・非空白は Latin word バッファに集約されるため、**数字桁区切り "1,000" も連続約物 "……"/"‥‥"（`…`=U+2026・`‥`=U+2025 は is_cjk 範囲外）も既に 1 Word で分割されない**。残りは追い込み（追い出しの代替＝大がかりな別 justification）と単独 `…` 行頭特殊扱いの微差＝**低価値**。∴ B は「おすすめ」から降格。

- 検証: `cargo test --workspace` **321 緑・警告ゼロ**（§2-0 で +4・§2-1 で +1）。APK ビルド成功（各 closure で jni.rs を armv7 でコンパイル・javac 緑）。

## 2. 次の一手（おすすめ順・**実機タスクはほぼ消化**）

> **進め方（無人）**: closure は必ずフルサイクル（設計→独立**設計**レビュー→回収→実装→検証→独立**コード**レビュー→回収→commit・DEVELOPMENT §5.4）。**デモ特例 §5.1** で独立 APPROVE＋ログ＝人間 ratify 相当。REQUEST_CHANGES は `SendMessage` で同一 reviewer を context 保持のまま再開して回収（本セッションで多用・有効）。commit は日本語・`git add -A` 禁止・atomic な closure は関連ファイルまとめて 1 commit。

0. **A3 細粒度ポリシー層**（§1.2②・**大規模・要独自設計**・[`roadmap/04 backlog`](../design/roadmap/04_backlog.md)「細粒度ポリシー層」）: cookie/redirect/リソース種別の per-site ユーザーポリシー＋egress 同意（次ホストへ運ぶ cookie/param を提示し go/no-go/データ除去。fuchrome T-08/T-11 一体化）。A2 の「全取得トグル」の per-site 記憶もここ。**夜間 1 セッションで設計＋独立設計レビューまで**が現実的（実装は次段）。昇格先＝architecture/00 shell 層・02 §Net/§HTTP 状態層。**要 HTTP 状態層（roadmap/06）との整合確認**。
1. **C ビューポート単位描画＋状態/リソース分離**（§1.2③・**大物**・[`roadmap/04 backlog`](../design/roadmap/04_backlog.md)「ビューポート単位描画」）: 全ページ RGBA から脱却しスクロール時に必要域だけ再描画（2D カリング＋パン UI＋viewport 詐称〔JS 時〕＋Status のみ永続・Resource 再取得）。A2 で分離した `image_refs`/`images`/`loaded_by_url` を drop→再取得可能にする土台は済。昇格先＝architecture/01 §描画。これも設計から。
2. **A2 の軽量 follow-up**（[`roadmap/20 §8 follow-up`](../design/roadmap/20_lazy_resources.md)・小）: (a) placeholder caption に alt を出す（`UnitKind`/`ImageBox` へ alt を運ぶ配管）、(b) 上限到達 placeholder の視覚差別化、(c) リンク内 placeholder の取得手段（長押し等）、(d) 動画同居ページで画像タップ→動画状態保持の device スポット確認（コードレビューで CONFIRMED 済・視覚確認は未）。
3. **他の backlog**（device 非依存・host-only 安全）: テーブル `<caption>`/`<colgroup>`（[`roadmap/04`](../design/roadmap/04_backlog.md)）・cross-page `path#foo` 遷移後スクロール・フォーム部品オーバーレイ（動画と同型）等。
4. **B 分離禁則＝降格**（§3 の調査で低価値と判明・着手非推奨）。**API19 実機スモーク＝別機体待ち**（KYV43=API25）。

## 3. 環境・検証・作業の型

- **実機接続中**＝**KYV43**（京セラ/au・Android 7.1.2・**API25**・arm64-v8a〔armeabi-v7a 互換〕）。**シリアル=`179609313184`**（本 handoff 作成時点で `adb get-state`=device 確認）。パッケージ=`jp.legacybrother.shell`・Activity=`.BrowserActivity`。**⚠️ device sleep/USB 切断で落ちたら host-only タスク（§2 の A3 設計・C 設計・backlog）へ切替**。
  - **⚠️ adb**: emulator-5554 も居るので `export ANDROID_SERIAL=179609313184` で物理機固定。`export PATH="$HOME/Library/Android/sdk/platform-tools:$PATH"`。
  - **⚠️ 実機は夜間 sleep しがち**＝操作前に `adb shell input keyevent 224`(WAKEUP)→`82`(キーガード解除)。screencap が真っ黒(~10KB)なら sleep。
  - **⚠️ アドレスバーのクリアは確実に**: 前 URL が残って `新URL+旧URL` に混線した（本セッションで 404 に）。tap→`keyevent 123`(MOVE_END)→**60 回 DEL**（`for i in $(seq 1 6); do adb shell input keyevent 67 67 67 67 67 67 67 67 67 67; done`）→`input text`→GO(tap 945 318)。`input text` は URL の `: / .` を素通しできる。**リンクタップ座標は文字グリフの矩形が想定より狭い**（数 px 下だと miss・screencap の文字中心を狙う）。
- **実機テストの型**（[[android-build-toolchain]]）: `android/build_apk.sh`→`adb install -r android/legacy_brother.apk`→`adb shell am start -n jp.legacybrother.shell/.BrowserActivity`。**画面**＝`screencap -p /sdcard/x.png`→`adb pull`→Read。**fixture**＝`adb reverse tcp:8091 tcp:8091`＋ホスト `cd tests && python3 -m http.server 8091`（`tests/images.html`＝A2・`tests/anchor.html`＝#anchor・`tests/video_play.html`＝動画）。**ログ**＝`adb logcat -c`→操作→`logcat -d | grep -iE "legacy_brother"`（net fetch の有無で navigate/scroll/取得を判別）。
- **ホスト検証**: `cargo test --workspace`（321 緑・`source "$HOME/.cargo/env"`）。`jni.rs` は `#[cfg(target_os="android")]` ゆえホスト test では未コンパイル＝**APK ビルドで検証**。`cargo run -q -p shell-host --example render_fixture -- <URL> <out.png> [幅] [scale] [all]`（PNG を Read 視認）。一時 PNG は**セッション scratchpad**へ（repo 直下に置いたら commit 前に消す）。**shell-host のテストは稀に 1 件 flaky**（永続化/tmp のレース・単独再実行で緑・本作業無関係）。
- **レビュー規約**（[`DEVELOPMENT §5.4`](../design/DEVELOPMENT.md)）: 独立 `reviewer` サブエージェント・blocker/Major/Minor＋CONFIRMED/PLAUSIBLE・**主張は自分の cargo test/grep で裏取り**。**デモ特例 §5.1**＝独立 APPROVE＋ログで人間 ratify 相当。APPROVE with minor は Minor 回収後 commit（同一 reviewer 再確認は REQUEST_CHANGES 時に SendMessage で）。
- **⚠️ 作業教訓（継続）**: **① 権威 doc を精読してから実装**（本セッションでは正典リンク破損〔roadmap/13 撤去済〕をレビューが検出→architecture/01 §7・§8 に訂正）。**② 主張・伝聞は grep/実コードで裏取る**（B 分離禁則は「未実装」の思い込みを collect_units 精読で覆した）。**③ Edit が稀にテキスト化し未実行**→編集後は grep/build で反映を裏取る。**④ 鉄律の型が確立**＝engine 無改変で「純ロジック（session.rs・host テスト可）→JNI getter（jni.rs・android-only）→Java 配線」＋「エコーバック 1 往復（hitLink タスクで hitLink/hitAnchor/hitImage を同一座標 pull）」。既存 device 検証済み経路（navigate/rerender/動画 rebuild）に触れず blast radius を最小化。

## 4. 現在の到達点（要点）

- **候補 A（脅威耐性・資源姿勢）**: A1 資源バジェット済・A2 遅延読込＝engine〔前セッション〕＋**Android 配線〔本セッション §2-0〕完遂**・A3 ポリシー層＝**未着手（次の本線・設計から）**。
- **候補 b レンダリング**: 文字コード/インラインスタイル/テーブル/罫線/rowspan/UTF-16 等＝実装・architecture 昇格済。CJK 一級市民。**分離禁則は主眼が既に充足済（§3）**。
- **候補 c Android 移植**: hal-android 増分 1〜5＝APK 到達・実機スモーク済・動画（第1/第2・tap play/pause・unmute）device 検証済。**A2 Android 配線・#anchor Android UI＝本セッションで完遂**。API19 スモーク＝別機体待ち。
- **d 動画**: 矩形＋placeholder／Android 再生／tap play-pause／unmute＝device 検証済。
- **C ビューポート描画＝未着手（次の大物・設計から）**。
- 設計正典＝DEVELOPMENT §1.2・脅威モデル＝roadmap/19。
