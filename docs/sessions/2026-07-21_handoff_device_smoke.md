# handoff 2026-07-21（夜）— 実機初スモーク完遂＋ジェスチャ実バグ修正

> **これは何か**: fresh セッション再開用 pointer 集＝**現在の入口**。user が **テスト用実機（KYV43）を接続**し「軽くテスト」を指示。**hal-android APK の実機初スモークを実行→全描画/操作を確認しつつ、実機でしか踏めないジェスチャ実バグを 1 件発見→修正→再検証まで完遂**。
> **必読順**: ルート `CLAUDE.md` → [`design/DEVELOPMENT.md`](../design/DEVELOPMENT.md) → [`architecture/00`](../design/architecture/00_overview.md)・[`01`](../design/architecture/01_engine_pipeline.md)・[`02`](../design/architecture/02_hal_contract.md) → [`roadmap/02`](../design/roadmap/02_android_port.md)（Android 移植）・[`roadmap/03`](../design/roadmap/03_video.md)（動画）→ 本 doc。前 handoff＝[`2026-07-21_handoff_video.md`](2026-07-21_handoff_video.md)（d 動画 第1 closure 完遂）。実機テストの型は [[android-build-toolchain]] メモリ §実機テストの型。

## 1. 実機環境（確定）
- 端末＝**KYV43（京セラ / au）・Android 7.1.2・API25・arm64-v8a**。`ro.product.cpu.abilist` に `armeabi-v7a` 有り＝我々の **armv7 / minSdk19 APK をそのまま install/run 可**（32bit 互換）。
- `adb`＝`~/Library/Android/sdk/platform-tools/adb`（PATH 外）。パッケージ=`jp.legacybrother.shell`・Activity=`.BrowserActivity`。

## 2. 実機で確認できたこと（スモーク結果・全て screencap で視認）
- **起動**: `.so` ロード・JNI_OnLoad で logger 注入（`max_level=Debug`）・システムフォント（NotoSansCJK 18.6MB）読込・非 panic。
- **ネットワーク**: Wi-Fi 経由で **実インターネット取得**（`example.com`→リンクで `iana.org`、CSS/SVG 含むマルチリソース）。`adb reverse`＋ホスト `http.server` 経由で `tests/` fixture も取得（数値 IP は DNS 不要）。
- **描画パイプライン全経路**（parse→style→layout→paint→Surface blit）: CJK フォント・CSS color/background/border・見出し階層・日本語行折り返し・置換要素。`japanese.html`・`long.html`・`example.com`・`iana.org` を実機で正しくレンダリング。
- **動画 第1 closure（矩形＋プレースホルダ）を実機初確認**: 既定 300×150 暗色箱＋再生マーカー・poster 付き（画像を箱へ描画＋マーカー重畳）・インライン流し込み・`<source>` 子からの src 解決・リンク内動画。poster は `collect_images` 経由で実機取得を確認。
- **操作**（※修正後）: スクロール（`onScroll`→`scrollBy`）・リンクタップ遷移（`example.com→iana.org`・ページ内リンク・**動画リンク領域**→`basic.html`）・戻る（履歴 pop＝「戻る＝再フェッチ」契約どおり）。

## 3. 発見＆修正した実バグ（commit `2a41ec2`）
- **症状**: SurfaceView 上でスクロール・リンクタップが**一切効かない**（アドレスバー/GO は標準ウィジェットゆえ動作）。
- **原因**: `BrowserActivity` の `GestureDetector.SimpleOnGestureListener` で **`onDown` を override していない**（既定 `false`）。`setOnTouchListener` が `gestures.onTouchEvent(event)` の戻り値をそのまま返すため、**ACTION_DOWN で false → 以降の MOVE/UP がリスナへ配信されず** `onScroll`/`onSingleTapUp` が一度も発火しなかった。
- **なぜ今まで潜在**: ホスト検証は shell-host（winit/softbuffer の別 UI）で、この Java ジェスチャ経路は**実機実行でしか通らない**。増分1〜5 は実機保留のままビルド検証止まりだった＝**実機スモークが本来の役割どおりバグを捕捉**。
- **修正**: `onDown` を override して `return true`（3 行＋コメント）。APK 再ビルド→再インストール→実機で全操作の復活を確認。

## 4. 次の一手
- **本命＝d 動画 第2 closure（再生バックエンド）**: `Frame.videos` を JNI getter（`frameVideos`）で Java へ渡し、動画矩形へ `SurfaceView`/`TextureView`＋`MediaPlayer` を配置。スクロール追従（画面Y = ツールバー高 + ページY − scrollY）。コーデック/メモリ/音声は実機実測（[`roadmap/03 §5・§6`](../design/roadmap/03_video.md)）。**実機が使えるので go/no-go 判断が現実的**。
- 代替: 05 画像・07/08/09・02・10・03 の **architecture 昇格 ratify**（実機視覚検証が揃ったので前進しやすい）／06 HTTP 状態層の hal-android 配線。

## 5. 検証の型（実機・[[android-build-toolchain]] §実機テストの型 に詳細）
- ビルド: `android/build_apk.sh`（`.so`＋Java 一括再ビルド）。install=`adb install -r`。起動=`adb shell am start -n jp.legacybrother.shell/.BrowserActivity`。
- 視認: `adb shell screencap -p /sdcard/x.png`→`adb pull`→Read（**端末側撮影ゆえホストの権限問題を回避**）。
- オフライン fixture: `adb reverse tcp:8091 tcp:8091`＋ホスト `python3 -m http.server 8091`（`tests/`）→端末で `http://127.0.0.1:8091/<fixture>`。
- UI 駆動: `adb shell input tap/text/keyevent`。ログ: `adb logcat -c`→操作→`logcat -d | grep legacy_brother`。
