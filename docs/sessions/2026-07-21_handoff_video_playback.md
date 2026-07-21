# handoff 2026-07-21（3）— d 動画 第2 closure（Android 再生バックエンド）完遂

> **これは何か**: fresh セッション再開用 pointer 集＝**現在の入口**。user 指示「第2 closure の再生バックエンド、続けて」を受け、**`<video>` にネイティブ動画（Android MediaPlayer）を重ねて再生する第2 closure を設計→独立設計レビュー→実装（2a/2b）→実機検証→独立コードレビュー（2a/2b）→回収まで完遂**。実機で「動く動画」まで到達。
> **必読順**: ルート `CLAUDE.md` → [`design/DEVELOPMENT.md`](../design/DEVELOPMENT.md) → [`architecture/00`](../design/architecture/00_overview.md)・[`01`](../design/architecture/01_engine_pipeline.md)・[`02`](../design/architecture/02_hal_contract.md) → [`roadmap/03_video.md`](../design/roadmap/03_video.md)（動画設計の正典・実2b）→ [`implement/21`](../implement/21_video_playback_plan.md)（本 closure 実装 Plan）→ 本 doc。前 handoff＝[`2026-07-21_handoff_device_smoke.md`](2026-07-21_handoff_device_smoke.md)（実機初スモーク＋ジェスチャ修正）。実機テストの型は [[android-build-toolchain]] §実機テストの型。

## 1. 到達点（確定・working tree クリーン）
**d 動画 第2 closure＝Android 再生バックエンド 完遂**。鉄律の実証: **engine crate 無改変**（読み取り JNI getter を足すのみ）で、**再生の実体は全て Java shell 責務**（roadmap/03 §2「VideoSurface は HAL trait でなく shell 層」の実装実証）。
- **2a（可搬部分・commit 91fc385/d062baa）**: `Frame.videos` を Java へ渡す読み取り JNI getter（`frameVideoCount`/`Rect`/`Src`/`Poster`・`framePixels`/`hitLink` と同型）＋Java 受け取り（`VideoInfo`・`Listener.onVideos`・`EngineThread.notifyVideos`＝engine thread で pull→main へ immutable List）。矩形丸めは paint と一致する floor（`session::video_rect_px`・host 単体テスト）。ホスト test＋実機 logcat（video.html で 5 件・矩形/絶対化 src/poster/`<source>`解決/リンク内一致）。
- **2b（Java 再生・commit 08e8a98/cf3f308）**: content を FrameLayout 化し、`VideoOverlayManager` が各動画矩形へ `TextureView`＋`MediaPlayer` を重ねて再生（current＝ミュート自動ループ）。非 clickable でタッチを下の SurfaceView へ透過→リンク内動画は hitLink 遷移。スクロール追従（`onScroll(scrollY)`→`setY(pageY−scrollY)`）・ビューポート外 pause・同時再生上限2。ライフサイクル（onPause/onResume/onDestroy）。
- **検証**: `cargo test --workspace` 全緑（hal-android 26 件）。実機（KYV43/Android 7.1.2）で **H.264 HW デコーダ（qcom.decoder.avc）再生・スクロール追従・複数同時（2）・ビューポート進入で再生・リンク内動画タップ透過遷移・遷移離脱でオーバーレイ破棄**を screencap 視認。非回帰＝動画無しページはオーバーレイ0。
- **レビュー**: 設計レビュー（条件付き APPROVE→Major-1〔配置の onScroll 依存/初期配置〕＋Minor を Plan 回収）・2a コードレビュー APPROVE（Minor-1 floor・Minor-2 test 回収）・2b コードレビュー REQUEST_CHANGES→**Major 2〔openPlayer リーク・post 捕捉レース〕＋Minor 4＋Nit 1 を回収**（commit cf3f308）。

## 2. 次の一手（おすすめ順）
1. **API19 スモーク**（レビュー Minor-5・残）: 実機検証は Android 7.1.2 で、**target 下限 4.4/API19 は未検証**。TextureView＋同時2 MediaPlayer＋largeHeap の同居は低メモリ機で挙動が変わり得る。**注意＝API19 エミュレータは本ホスト（Apple M2/arm64）では起動不可**（emulator 36.4 は 32bit ARM 非対応・aarch64 ホストは x86 非対応・arm64 の API19 イメージは存在しない＝[[android-build-toolchain]] に記録）。現実的経路＝**実機 Android 4.4 端末 or Intel Mac/Linux ホスト or クラウド device farm**。
2. **architecture 昇格 ratify**（人間・実機視覚検証が揃った）: 05/07/08/09/02/10/03 を [`architecture/01 §8`](../design/architecture/01_engine_pipeline.md)（`Frame.videos`）・[`§6`](../design/architecture/01_engine_pipeline.md)（video プリミティブ）・[`02 §1`](../design/architecture/02_hal_contract.md)（動画サーフェス=shell 責務）へ吸収し roadmap/03 撤去（roadmap/03 §昇格先予約）。
3. ~~**タップ play/pause**（target・§7 skew）~~ → **実装済（2026-07-21・device 検証保留）**。shell 層のみ・engine 無改変（案 B＝既存 `hitLink` の href 有無で裸動画/link 内を判別）。`onLink` にページ座標エコーバック・`VideoOverlayManager` に `userPaused`(sticky)/手動 play 優先/未タップ短絡。設計/コードレビュー独立 APPROVE・`cargo test` 緑・APK ビルド成功。設計＝[`roadmap/03 §9`](../design/roadmap/03_video.md)・Plan＝[`implement/22`](../implement/22_video_tap_playpause_plan.md)。**残＝裸動画タップの play↔pause・link 内タップ遷移・同時上限下の手動優先・pause sticky を実機で screencap/logcat 検証**（実機提供後・API19 スモークと同扱い）。次の target＝unmute（§9.4）。
4. **ホスト再生バックエンド選定**（roadmap/03 §6・純 Rust/vetted・優先度低）。
5. 回転時の overlay diff 再利用（Minor-4・再生位置保持）。

## 3. 検証の型（実機・[[android-build-toolchain]] §実機テストの型）
- ビルド＝`android/build_apk.sh`（`.so`＋Java 一括）。install=`adb install -r`。起動=`adb shell am start -n jp.legacybrother.shell/.BrowserActivity`。**起動後フォント初期化に ~6秒**（この間に input すると URL が乱れるので待つ）。
- 視認＝`adb shell screencap -p /sdcard/x.png`→`adb pull`→Read（端末側撮影）。
- 動画再生検証＝`adb reverse tcp:8091 tcp:8091`＋ホスト `python3 -m http.server 8091`（`tests/`）→端末で `http://127.0.0.1:8091/video_play.html`（`tests/video_play.html`・`tests/sample.mp4`＝CC0 H.264・gitignore）。logcat の `MediaPlayer`/`isPlaying`/`error` を監視。
- UI 駆動＝`adb shell input tap/text/keyevent`（URL クリアは MOVE_END(123)＋DEL(67) を十分な回数）。
