# handoff 2026-07-19 — a-② 非同期化 完了（レビュー済）→ 次=d 動画（設計 kickoff）

> **これは何か**: fresh セッション再開用 pointer 集＝**現在の入口**。直前セッションで **a-② 取得の非同期化を設計→2 Round＋実装 1 Round の独立レビュー APPROVE→実装→ホスト検証まで完遂**（詳細記録は [`2026-07-18 async_fetch`](2026-07-18_handoff_async_fetch.md)）。本 doc はその**完了確認**と、**次の一手＝d 動画の設計 kickoff**。
> **必読順**: ルート `CLAUDE.md` → [`design/DEVELOPMENT.md`](../design/DEVELOPMENT.md)（鉄律・レビュー規約・進め方）→ [`architecture/00`](../design/architecture/00_overview.md) → [`architecture/01`](../design/architecture/01_engine_pipeline.md)・[`02`](../design/architecture/02_hal_contract.md) → 本 doc。環境の非自明ポイントは [`2026-07-17 MVP 完成版`](2026-07-17_handoff_mvp_completion.md) §3。
> **user 方針（継続）**: 実機以外は解禁・実機は保留のまま設計と実装を続行・「おすすめ順で候補を全部」。デモ特例＝独立レビュー APPROVE＋ログ機構で人間 ratify 不要（[`§5.1`](../design/DEVELOPMENT.md)）。

## 1. 直前までの到達点（確定・working tree クリーン）

- **候補b レンダリング系 3 closure**（文字コード=charsetmin・インラインスタイル=inline-style・テーブル=table-layout）＝実装/ホスト検証済（実3・残=架昇格 ratify）。
- **候補c hal-android 増分1〜5**＝インストール可能な署名済み APK まで到達（実装/ビルド検証/レビュー回収済・実機保留）。記録=[`implement/18`](../implement/18_hal_android_plan.md)。
- **a-② 取得の非同期化（本 closure・完了）**: shell-host を「worker スレッド＋同期 load/render＋EventLoopProxy で UI 通知」に再構成。**engine/hal/hal-host 無改変＝鉄律の実証**、hal-android の engine thread と**同型モデルに host/android 収束**。設計=[`roadmap/10`](../design/roadmap/10_async_fetch.md)（実2b）・実装 Plan=[`implement/19`](../implement/19_async_fetch_plan.md)・実装=`crates/shell-host/src/main.rs`。`cargo test -p shell-host`=10 passed・`--workspace` 全緑・build/clippy（新規警告ゼロ）・起動スモーク非 panic。**設計 2R＋実装 1R 独立レビュー APPROVE**（Minor 全回収）。
  - **a-② の残**（人間・実機/ディスプレイ）: 手動視覚確認（遅延 fetch 中の echo/scroll/再 navigate 非停止）・architecture 昇格 ratify（[`01 §8`](../design/architecture/01_engine_pipeline.md) に「UI 非停止は shell 層責務」1 行＋shell スレッド契約を [`02`](../design/architecture/02_hal_contract.md) へ）。

## 2. 次の一手 = d 動画（設計から・kickoff）

**設計正典**: [`roadmap/03_video.md`](../design/roadmap/03_video.md)（**設0 調査済**・骨子のみ）。**昇格予約**: [`architecture/02 §trait 契約`](../design/architecture/02_hal_contract.md)（VideoSurface 行追加）＋[`architecture/01 §描画`](../design/architecture/01_engine_pipeline.md)（video 矩形の合成）。

### 確定済みの骨子（roadmap/03）
- **エンジンは動画を復号しない**。`<video>` はレイアウト上「プラットフォームの動画サーフェスを重ねる矩形」＝エンジンは矩形の位置・サイズだけを出力（フォーム部品と同型の「プラットフォームオーバーレイ矩形」・[`04 backlog`](../design/roadmap/04_backlog.md) 参照）。
- 再生実体はプラットフォーム: Android=`MediaPlayer`+Surface、ホスト=**後日選定（未決）**。
- ディスプレイリストを中間表現に挟んである（[`01 §描画`](../design/architecture/01_engine_pipeline.md)）のはこの合成への進化点確保。

### 設計 kickoff で詰める論点（roadmap/03 §未設計＝設計フェーズの Blocker 候補）
1. **HAL `VideoSurface` trait の具体契約**: 生成・破棄・再生制御（play/pause/seek）・サイズ変更。core→hal 一方向依存を保つ trait 面（[`02`](../design/architecture/02_hal_contract.md) の先回りスロット方式・writer/reader 対で配線）。
2. **エンジンの矩形出力**: `<video>` を layout でどう箱化するか（置換インライン＝`<img>`/table セルと同系の割り切りが流用できるか）。ディスプレイリストに **video 矩形プリミティブ**を足し、paint は「穴を開ける（合成先を指す）」だけにする方式の是非。
3. **スクロールと動画矩形の追従**: サーフェス位置の同期。**a-② の Frame/scroll モデルとの整合**——ページ Frame は RGBA、video はプラットフォームサーフェスで別レイヤ合成ゆえ、shell がスクロール毎に矩形位置を再計算してプラットフォームへ通知する経路が要る（shell 層責務）。
4. **ホスト側の再生実体の選定**: 純 Rust/vetted 前提（鉄律・[`DEVELOPMENT §1.2`](../design/DEVELOPMENT.md) の委譲方針）。実機保留ゆえ **Android=設計のみ・ホスト=設計＋可能なら最小実装**の切り分けを最初に決める（go/no-go は理屈で・規模は実測で）。

### スコープの割り切り（推奨・kickoff 冒頭で user 確認 or 明示）
- d は**最重量・最低優先**（roadmap/03）。**まず HAL VideoSurface trait 契約＋エンジンの矩形出力＋スクロール追従（合成レイヤ設計）を closure 化**し、実再生バックエンド（Android MediaPlayer=実機・ホスト実体=選定）は次段へ分けるのが現実的。**動く動画は実機/バックエンド選定まで残る**点を設計 doc に skew（target/current 二段）で明示。
- 進め方は既存と同一: **roadmap に起票（昇格先予約）→設計を詰める→独立レビュー APPROVE→（実装できる分は）実装→検証**。設計に実測が要る所は Blocker マークして先に計測（[`§5.2`](../design/DEVELOPMENT.md)）。

## 3. 代替候補（d が重すぎる/user が別を望む場合）
- **実機スモーク準備**（hal-android の検証項目・手順整備。実行は人間・実機）。
- **fetchmin の hal-android 配線**（[`roadmap/06`](../design/roadmap/06_http_state.md) 残・Storage HAL スロット AndroidStorage が前提）。
- **a-②/候補b/c の architecture 昇格 ratify**（人間・実機/視覚検証後）。

## 4. 検証の型（確立済み・再掲）
- ホスト決定的テスト（`cargo test -p <crate>` / `--workspace`）。`export PATH="$HOME/.cargo/bin:$PATH"` 必須（cargo は PATH 外）。
- engine 経路の視覚確認＝`cargo run -p shell-host --example render_fixture -- <URL|file://…> <out.png> [幅] [scale]`（この端末はスクリーン収録権限なし→PNG を Read で視認）。
- GUI 起動スモーク＝`timeout` 不在ゆえ `perl -e 'alarm N; exec @ARGV' ./target/debug/shell-host <url>`（exit 142=SIGALRM 到達＝N 秒非 panic・134=abort）。
- 独立設計/コードレビューは reviewer サブエージェントへ（Blocker/Major/Minor＋CONFIRMED/PLAUSIBLE・[`§5.4`](../design/DEVELOPMENT.md)）。**注意**: サブエージェントはセッション上限で停止し得る（前セッションで遭遇・上限解除後に再実行で回収可能）。
- Android ビルド検証・APK 検証の型は [`2026-07-18 hal-android 完了`](2026-07-18_handoff_hal_android_complete.md) §5。
