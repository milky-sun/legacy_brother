# handoff 2026-07-22（夜間）— A2 遅延読込 完遂・次は実機タスク（A2 Android 配線／#anchor Android UI）＋B 分離禁則

> **これは何か**: fresh セッション再開用 pointer 集＝**現在の入口**。**夜間（無人・自律実行）想定**の handoff。前 handoff [`2026-07-22_handoff_threat_hardening.md`](2026-07-22_handoff_threat_hardening.md)（脅威耐性・設計原則正典化・A1 実装・A2 設計・動画 device 検証）の続きとして、本セッションで **A2 遅延リソース読込（roadmap/20・closure `lazy-resources`）を実装〜独立コードレビュー APPROVE〜commit まで完遂**（commit `1f9b223`・`cargo test --workspace` 316 緑・working tree クリーン）。次セッションは**実機（KYV43 接続中）タスクを含む**メニューから着手する。
>
> **必読順**: ルート `CLAUDE.md` → [`design/DEVELOPMENT.md`](../design/DEVELOPMENT.md)（**§1.2 設計原則＝法律**・レビュー規約 §5.4・**デモ特例 §5.1＝独立レビュー APPROVE＋ログで人間 ratify 相当＝無人でも closure 進行可**・commit §5.5） → [`architecture/00`](../design/architecture/00_overview.md)・[`01`](../design/architecture/01_engine_pipeline.md)・[`02`](../design/architecture/02_hal_contract.md) → 着手する closure の roadmap doc → 本 doc §3（環境・実機の型）。

## 1. 本セッションで完遂した項目（working tree クリーン）

1. **A2 遅延リソース読込 実装完遂**（closure=`lazy-resources`）— commit `1f9b223`（7 ファイル・+704/-126・**部分 commit 不可の atomic 変更**を 1 commit）。[`roadmap/20`](../design/roadmap/20_lazy_resources.md)。`<img>`/`<video poster>` を **load 時に一括取得せず**、render で **placeholder（枠＋caption「画像」）** を描き、**ユーザークリックした画像だけ** `load_image` で取得。DEVELOPMENT §1.2①「取得も保持も最小限」の最初の実装。
   - **engine**: `build_document` の eager 取得を撤去（`images`/`image_refs` は空で開始）。`Engine::load_image(doc,node,net)`／`load_all_images(doc,net)` 新設。`Frame.image_areas: Vec<ImageArea{rect,node}>`（未取得 placeholder の hit 領域・scale 適用）。**URL 単位 dedup**（`Document.loaded_by_url: BTreeMap<String,Option<usize>>`〔Some=既取得/None=既失敗〕・同一 URL は 1 fetch・`MAX_IMAGE_FETCHES`＝**ユニーク URL 数**・`decoded_bytes` 累積で `MAX_DECODED_IMAGE_BYTES` 有界）。`img_raw_source`（生 src 取得・data:/javascript:/空を除外）→`load_one` で絶対化・**resolve 不能/取得失敗は `img_load=Failed`→render で alt へ**。
   - **layout**: `ImageBox.store: usize→Option<usize>`（None=placeholder）。`<img>` の **3 分岐**（ref あり=画像／`FailedImages` 集合=alt／遅延 src(非 data)=placeholder／それ以外=alt）。寸法予約＝**属性＞既定 120×90**（**CSS width 非適用**＝取得後 `img_display_size` が属性/intrinsic のみ見るため placeholder だけ CSS width を効かせるとロード時に跳ねる。両属性指定時のみ不動・片側は intrinsic 比で軽微 reflow）。
   - **paint**: `store=None` を placeholder 描画（薄灰箱＋灰枠 4 辺＋中央 caption「画像」近似センタリング・極小箱は caption 省略）。
   - **shell-host**: `hit_image`（**links 優先→画像**の順＝`<a><img>` は遷移優先）→`Request::LoadImage{node,width,scale}`→worker が `display_doc_mut`→`engine.load_image`→`make_rendered(reset_scroll=false)`（現スクロール保持）。`render_fixture` に任意フラグ `all`（load_all_images）と `image_areas` 数出力を追加。
   - **鉄律実証**: engine は `#![no_std]` 純粋計算のまま・**新規 HAL trait ゼロ**・I/O は `&dyn Net` 経由のみ（reviewer が自身の `cargo build/test` で裏取り）。
   - **レビュー**: 独立設計 2R APPROVE（前セッション）→独立コード **APPROVE**（初回 with minor→**Minor-1** コメント正確化・**Minor-2** fetch 可否判定を layout(`is_lazy_img_src`)/engine(`img_raw_source`)で相互参照コメント化＋resolve 不能を alt へ・**Minor-3/4** backlog 起票、を回収→再確認 APPROVE）。設計との as-built 差分は [`roadmap/20 §8`](../design/roadmap/20_lazy_resources.md) に正直に記録。
   - **検証**: `cargo test --workspace` **316 緑・警告ゼロ**（新規 12・既存 eager 前提テストを遅延契約へ更新）。hal-android も非回帰でコンパイル。ホスト視認＝`render_fixture` の placeholder（image_areas=6）／`all`（取得後・dedup 済で全描画・broken は alt「（代替テキスト）」）を PNG で確認。

## 2. 次の一手（おすすめ順・**夜間＝実機は接続中に先取り**）

> **夜間の進め方（無人）**: closure は必ず「設計→独立**設計**レビュー→回収→実装→検証→独立**コード**レビュー→回収→commit」のフルサイクル（DEVELOPMENT §5.4）。**デモ特例 §5.1** により独立レビュー APPROVE＋ログで人間 ratify 相当＝無人でも closure を閉じてよい。REQUEST_CHANGES は `SendMessage` で同一 reviewer を context 保持のまま再開して回収（本セッションで実証・1 reviewer を 2 回転で使い回した）。commit は日本語・`git add -A` 禁止・atomic な closure は関連ファイルまとめて 1 commit（§5.5）。

0. **A2 の Android 配線（tap-to-load image）＋device 検証**（**実機・engine 無改変・中規模・おすすめ本線**）: engine 側（`load_image`・`Frame.image_areas`）は完了済み。**未配線**＝(a) JNI に `frameImageAreaCount`/`frameImageAreaRect`/対応する `int frameImageAreaNode(h,index)` getter を追加（`crates/hal-android/src/jni.rs` の `frameVideo*` と同型・`session.rs` に `frame_image_areas()` アクセサ）、(b) `NativeEngine.java` に `loadImage(node)`＋getter 宣言、(c) `BrowserActivity` のタップ処理を **hitLink→（href 無しなら）image_area ヒット判定→`loadImage(node)`→再 render** に拡張（動画 tap 判別＝roadmap/03 §9 と同居する順序に注意：links→videos(tap play/pause)→image placeholders）、(d) engine 側に薄い JNI 用アクセサが要れば足す（**engine crate は無改変**＝getter は hal-android／NativeEngine 層）。検証＝`tests/images.html` を `adb reverse`＋http.server で開き、placeholder タップ→当該画像が出る／`<a><img>` は遷移優先を screencap で確認。設計 doc は roadmap/20 §4「Android」＋§8 follow-up。

1. **#anchor Android UI（実スクロール）＋device 検証**（**実機・中規模・独立性高**）: 現状 `hal-android/src/session.rs::hit_link` が `anchor_y=Some` を**意図的に skip**（アンカー=no-op・コメント「実スクロール UI は device follow-up」）。engine は `LinkArea.anchor_y` を既に出す。**未配線**＝(a) `session.rs` にアンカー・ヒット時に目標 Y を返す経路（`hit_link` とは別に `hit_anchor(x,y)->Option<i32>` 等）、(b) JNI getter、(c) `NativeEngine.java`＋`BrowserActivity`/`EngineThread` で **onScroll の権威 scrollY を目標 Y へ set（`scrollTo` 相当・再フェッチせず再 blit のみ）**。ホストは実装済（shell-host の `ClickAction::Anchor`）＝挙動の参照に。設計＝roadmap/13（architecture/01 §2.1〜2.3 へ昇格済のアンカー契約）。

2. **B 分離禁則（host-only・自律安全・device 非依存）**: 夜間に device が sleep/切断されても進む**フォールバック本線**。`layout` の `kinsoku`（行末/行頭禁則）拡張＝`…`/`‥` の分割禁止・数字/桁区切りの分離禁止・追い込み。`crates/layout` 内で完結・engine 純粋計算・レビューが閉じやすい。backlog 起票済（[`roadmap/04`](../design/roadmap/04_backlog.md) 参照）。

3. **A3 細粒度ポリシー層**（§1.2②・大規模・要独自設計）: cookie/redirect の per-site ユーザーポリシー＋egress 同意（fuchrome T-08/T-11 一体化）。A2 の「全取得トグル」の per-site 記憶もここ。夜間 1 セッションで設計まで、が現実的。
4. **C ビューポート単位描画＋状態/リソース分離**（§1.2③・大物）: 2D カリング＋パン UI＋viewport 詐称（JS 時）＋Status のみ永続・Resource 再取得（A2 で分離した `image_refs`/`images`/`loaded_by_url` を drop→再取得可能にする土台は済）。
5. **A2 の残 follow-up（軽量・任意）**: (a) placeholder caption に alt を出す（`UnitKind`/`ImageBox` へ alt を運ぶ配管）、(b) 上限到達 placeholder の視覚差別化（無反応 placeholder の区別）、(c) リンク内 placeholder の取得手段（長押し等）。roadmap/20 §8 follow-up。
6. **API19 実機スモーク＝別機体待ち**（KYV43=API25 ゆえ本機では不可・据え置き）。

## 3. 環境・検証・作業の型

- **実機接続中**＝**KYV43**（京セラ/au）/Android 7.1.2/**API25**/arm64-v8a（armeabi-v7a 互換）。**シリアル=`179609313184`**（本 handoff 作成時点で `adb devices` に `device` 応答を確認）。パッケージ=`jp.legacybrother.shell`・Activity=`.BrowserActivity`。**⚠️ 夜間の注意＝device が sleep/USB 切断で落ちると device タスクは停止する**→着手前に `adb devices` で存在確認、落ちていれば §2 の host-only（B 分離禁則）へ切替。
  - **⚠️ adb**: emulator-5554 も居るので `export ANDROID_SERIAL=179609313184` で物理機を固定（`adb -s "$SER"` は zsh 変数展開で壊れる→`ANDROID_SERIAL` env が確実）。`adb` は PATH 外＝`export PATH="$HOME/Library/Android/sdk/platform-tools:$PATH"`。
- **実機テストの型**（[[android-build-toolchain]]・確立済）: `android/build_apk.sh`（現行エンジン込みで .so＋Java hand-roll ビルド・Gradle 無し）→ `adb install -r android/legacy_brother.apk` → `adb shell am start -n jp.legacybrother.shell/.BrowserActivity`。**画面**＝`adb shell screencap -p /sdcard/x.png`→`adb pull`→Read で視認（端末側撮影＝ホスト権限問題を回避）。**fixture**＝`adb reverse tcp:8091 tcp:8091`＋ホスト `python3 -m http.server 8091`（`tests/` で・**`tests/images.html`＝画像 6 種〔インライン/JPEG/width属性/巨大/broken/リンク内〕で A2 検証に最適**・`tests/video_play.html`＋`sample.mp4`＝動画）。**UI 駆動**＝`input tap X Y`（座標は screencap px と一致・横向き時 1920×1080）/`input text`/`input keyevent`（4=BACK・123=MOVE_END・複数 DEL は `input keyevent 67 67 …`、`$(seq)` は host で展開され device shell で壊れる）/`input swipe`。**ログ**＝`adb logcat -c`→操作→`logcat -d | grep -iE "legacy_brother|MediaPlayer|AudioManager"`。
- **ホスト検証**: `cargo test --workspace`（316 緑）・`cargo run -q -p shell-host --example render_fixture -- <URL> <out.png> [幅] [scale] [all]`（この端末はスクリーン収録権限なし→出力 PNG を Read で視認。**`all`＝load_all_images してから描画＝取得後を視認**）。`cargo` は `source "$HOME/.cargo/env"`。一時 PNG は**セッション scratchpad**（`/private/tmp/claude-501/...`）へ——repo 直下に置いたら commit 前に消すこと（本セッションで実施）。
- **レビュー規約**（[`DEVELOPMENT §5.4`](../design/DEVELOPMENT.md)）: 独立 `reviewer` サブエージェント・blocker/Major/Minor＋CONFIRMED/PLAUSIBLE・**主張は実コードで裏取り**。**デモ特例 §5.1**＝独立レビュー APPROVE＋ログ機構で人間 ratify 相当（無人可）。APPROVE with minor は Minor 回収後に同一 reviewer へ `SendMessage` で再確認するのが本セッションの型。
- **⚠️ 作業教訓（本セッションで実害）**: **① 権威ある設計 doc（roadmap/*）を精読してから実装する**——A2 で当初、確定設計 roadmap/20 §3 の要求（`loaded_by_url` URL dedup＝M2 回収項目）を精読せず **node 単位・dedup 無し**で実装しかけ、**本 closure の目的 §1.2①「取得は最小限」を自ら破る退行**と気づいて実装し直した。設計との差分は §8 as-built に正直に記録すること。**② 主張・伝聞は grep/実コードで裏取る**（[`DEVELOPMENT §5.4`](../design/DEVELOPMENT.md)）。**③ Edit/tool が稀にテキスト化して未実行**→編集後は grep/build 出力で反映を裏取る。

## 4. 現在の到達点（要点）

- **候補 A（脅威耐性・資源姿勢）**: A1 資源バジェット済（tokenizer 上限）・**A2 遅延リソース読込＝本セッションで完遂**（roadmap/20・実3）・A3 ポリシー層＝未着手（設計から）。
- **候補 b レンダリング**: 文字コード/インラインスタイル/テーブル/罫線/rowspan/UTF-16 等＝実装済・architecture 昇格済。CJK は一級市民（中日）。
- **候補 c Android 移植**: hal-android 増分 1〜5＝APK まで到達・実機スモーク済・動画（第1/第2 closure＋tap play/pause・unmute）device 検証済。**A2 の Android 配線・#anchor の Android UI ＝未実装（§2-0/§2-1）**。API19 スモーク＝別機体待ち。
- **d 動画**: 矩形＋placeholder／Android 再生／tap play-pause／unmute ＝実装・device 検証済（roadmap/03）。
- 設計正典＝DEVELOPMENT §1.2（fetch-minimal・細粒度制御・犠牲可能ゲスト・意図を隠す者は自己降格・spec は現役安定を先に・CJK 一級市民）。脅威モデル＝roadmap/19（三層モデル予約）。
</content>
</invoke>
