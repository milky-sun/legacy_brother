# handoff 2026-07-21 — d 動画（矩形出力＋プレースホルダ）完遂→ 次=再生バックエンド / 実機

> **これは何か**: fresh セッション再開用 pointer 集＝**現在の入口**。直前セッション（夜間 hands-off）で **d 動画の第 1 closure＝`<video>` の矩形出力＋プレースホルダ描画を設計→独立設計レビュー APPROVE→実装→ホスト検証→独立コードレビュー APPROVE まで完遂**。本 doc はその完了確認と次の一手。
> **必読順**: ルート `CLAUDE.md` → [`design/DEVELOPMENT.md`](../design/DEVELOPMENT.md)（鉄律・レビュー規約・進め方）→ [`architecture/00`](../design/architecture/00_overview.md) → [`architecture/01`](../design/architecture/01_engine_pipeline.md)・[`02`](../design/architecture/02_hal_contract.md) → [`roadmap/03_video.md`](../design/roadmap/03_video.md)（動画設計の正典）→ 本 doc。環境の非自明ポイントは [`2026-07-17 MVP 完成版`](2026-07-17_handoff_mvp_completion.md) §3。
> **user 方針（更新 2026-07-21）**: **テスト用実機を接続済み**（実機検証が解禁可能に）。従前＝実機以外解禁・「おすすめ順で候補を全部」・デモ特例（独立レビュー APPROVE＋ログ機構で人間 ratify 不要——[`§5.1`](../design/DEVELOPMENT.md)）。

## 1. 直前までの到達点（確定・working tree クリーン）

- **候補b レンダリング系 3 closure**（文字コード・インラインスタイル・テーブル）＝実装/ホスト検証済（残＝架昇格 ratify）。
- **候補c hal-android 増分1〜5**＝インストール可能な署名済み APK まで到達（実機保留）。記録=[`implement/18`](../implement/18_hal_android_plan.md)。
- **a-② 取得の非同期化**＝設計2R＋実装1R 独立レビュー APPROVE・ホスト検証済（実2b・残＝手動視覚〔人間〕・架昇格）。設計=[`roadmap/10`](../design/roadmap/10_async_fetch.md)。
- **d 動画 第 1 closure＝矩形出力＋プレースホルダ（本セッション・完了）**:
  - **設計判断（核心）**: `<video>` は「プラットフォームオーバーレイ矩形」。**エンジンは復号せずレイアウト矩形を `Frame.videos` に出すだけ**、再生（サーフェス配置・追従・play/pause）は**シェル・プラットフォーム層の責務**。∴ **`VideoSurface` は HAL trait にしない**（engine が借りる可搬 Rust 呼び手が存在しない——blit/入力を trait にしない [`02 §1`](../design/architecture/02_hal_contract.md) と同じ論理）。フォーム部品オーバーレイ（[`04 backlog`](../design/roadmap/04_backlog.md)）も同じ棚。
  - **実装**: layout（`VideoBox`・置換インライン箱化・既定 300×150・子孫を版面に流さない）・engine（`Frame.videos`/`VideoArea`・`collect_videos`・`<video poster>` を `collect_images` で取得・`<a><video></a>` のリンク領域）・paint（プレースホルダ＝暗色箱→poster→矩形マーカーを RGBA に焼く）。**engine API 二段・hal/hal-host trait 面・shell-host は無改変＝鉄律の実証**。
  - **検証**: `cargo test --workspace` 全緑（video 17 件追加）・`render_fixture` PNG で 5 ケース視覚確認・HiDPI（scale=2）・起動スモーク非 panic。**設計レビュー＋コードレビュー 独立 APPROVE**（Minor 全回収）。設計=[`roadmap/03`](../design/roadmap/03_video.md)（実2b）・実装 Plan=[`implement/20`](../implement/20_video_plan.md)・commit＝9ab9ef9/3fa1956/141064d/e7a08ee。
  - **残**: **再生バックエンド（次段・§2 参照）**・スクロール追従の実配線（再生段）・architecture 昇格 ratify（人間）。

## 2. 次の一手 = d 動画 第 2 closure（再生バックエンド）or 実機

第 1 closure で**矩形とプレースホルダは出る**。次は「動く動画」＝再生バックエンド。**user が実機を接続したので Android 経路が現実的**。

### 本命候補: Android MediaPlayer 再生（[`roadmap/03 §5・§6`](../design/roadmap/03_video.md)）
- Java シェル層（[`roadmap/02`](../design/roadmap/02_android_port.md) の SurfaceView 構成）に **`SurfaceView`/`TextureView` を動画矩形へ配置**し `MediaPlayer` に src を渡す。
- エンジンの `Frame.videos`（矩形＋src＋poster）を **JNI getter（`frameVideos`——`framePixels`/`hitLink` と同型）で Java へ渡す**配線を hal-android に足す（NativeEngine 拡張）。
- **スクロール追従**: 画面 Y = ツールバー高 + 矩形のページ Y − スクロール量（[`roadmap/03 §5`](../design/roadmap/03_video.md)・shell-host のヒットテスト逆変換と対称）を Java 側 redraw に足す。
- 論点: コーデック対応（機種依存＝実測要・Blocker マーク）・メモリ・音声。**go/no-go は理屈で・規模は実機実測で**（[`§5.2`](../design/DEVELOPMENT.md)）。

### 代替候補（おすすめ順）
1. **実機スモーク準備＋実行**（user が実機接続済——**今解禁**）: hal-android の APK 検証項目・手順整備（[`2026-07-18 hal-android 完了`](2026-07-18_handoff_hal_android_complete.md) §5）。増分1〜5＋動画矩形の実機確認。**実行は人間だが手順・チェックリスト整備は自律可能**。
2. **ホスト再生バックエンド選定**（[`roadmap/03 §6`](../design/roadmap/03_video.md)）: 純 Rust/vetted 前提の候補調査（プラットフォームメディア委譲 vs 純 Rust デコーダ）。優先度低（ホストは開発用途）。
3. **fetchmin の hal-android 配線**（[`roadmap/06`](../design/roadmap/06_http_state.md) 残・AndroidStorage 前提）。
4. **a-②/候補b/c/d の architecture 昇格 ratify**（人間・実機/視覚検証後）。

## 3. 検証の型（確立済み・再掲）
- ホスト決定的テスト（`cargo test -p <crate>` / `--workspace`）。`export PATH="$HOME/.cargo/bin:$PATH"` 必須。
- engine 経路の視覚確認＝`cargo run -p shell-host --example render_fixture -- <URL|file://…> <out.png> [幅] [scale]`（PNG を Read で視認。動画 fixture＝[`tests/video.html`](../../tests/video.html)）。
- GUI 起動スモーク＝`perl -e 'alarm N; exec @ARGV' ./target/debug/shell-host <url>`（exit 142=SIGALRM 到達＝N 秒非 panic）。
- Android ビルド/APK 検証の型は [`2026-07-18 hal-android 完了`](2026-07-18_handoff_hal_android_complete.md) §5。
- 独立レビューは reviewer サブエージェントへ（Blocker/Major/Minor＋CONFIRMED/PLAUSIBLE・[`§5.4`](../design/DEVELOPMENT.md)）。**注意**: サブエージェントはセッション上限で停止し得る（上限解除後に再実行で回収）。
