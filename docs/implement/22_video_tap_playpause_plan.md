# implement/22 — 動画 タップ play/pause（target の実装）実装 Plan

> 設計正典＝[`roadmap/03_video.md`](../design/roadmap/03_video.md) §9（タップ play/pause・shell 層のみ・engine 無改変）。第2 closure（[`implement/21`](21_video_playback_plan.md)）に続く target 分。
> **鉄律の筋**: engine crate は無改変。タップの解決（link 内動画か裸動画か）は既存 `hitLink` の href 有無で判別し、play/pause 制御は `VideoOverlayManager`（shell）だけで行う。
> **設計レビュー**: 独立レビュー＝条件付き APPROVE（blocker/Major 無し・🟡2＋🔵3 を設計へ回収済＝§9.2 エコーバック方式・§9.3 矩形式/可視性/構造変更明記）。デモ段階特例（DEVELOPMENT §5.1）で確定。

## 変更ファイル（Java shell のみ・Rust/engine 無改変）

### 1. `EngineThread.java` — onLink にページ座標をエコーバック
- `Listener.onLink(String href)` → **`onLink(String href, int pageX, int pageY)`** に拡張（shell 内部契約）。javadoc に「pageX/pageY＝hitLink が使ったページ座標＝裸動画の play/pause 判定に使う」。
- `hitLink(viewX, viewY)` の engine thread ブロックで、計算済み `pageX`/`pageY`（`viewX`／`viewY + scrollY`）を `mainHandler.post(() -> l.onLink(s, pageX, pageY))` で渡す（既存の pageX/pageY 変数をそのまま流用）。

### 2. `BrowserActivity.java` — onLink 分岐に裸動画トグルを追加
- `onLink(String href, int pageX, int pageY)`:
  - `href != null` → `loadUrl(href, true)`（従来どおり・link 優先）。
  - `href == null` → `videoOverlays.togglePlaybackAt(pageX, pageY)`（裸動画のトグル・ヒット無しは no-op）。
- `onSingleTapUp` は無改変（`engine.hitLink(round(x), round(y))` のまま）。タップ座標のフィールド退避は**しない**（エコーバックで不要＝連続タップ取り違え/ scrollY 二重出所を排除）。

### 3. `VideoOverlayManager.java` — userPaused/手動優先＋reposition 構造変更＋togglePlaybackAt
- `Overlay` に追加: `boolean userPaused`（既定 false・ユーザ明示 pause・sticky）・`long userPlaySeq`（既定 0・手動 play 優先度）。
- manager に `long playSeqCounter`（トグル毎に ++）。
- **`reposition` を構造変更**（設計 §9.3・現行単一走査を割らない）:
  1. onScreen 判定は現行式（`top + pageH > 0 && top < viewportH`・laidOut）を踏襲し、各 overlay の `setX/setY/visibility` を設定（**`userPaused` でも onScreen は VISIBLE 静止**・完全画面外のみ GONE）。
  2. 再生候補＝`onScreen && !userPaused` の overlay を集め、**`(userPlaySeq desc, index asc)` でソート**（index＝挿入順）。
  3. 先頭 `MAX_CONCURRENT_PLAYBACK` 本を `shouldPlay=true`＋`startIfReady`、残り（あぶれ＋userPaused＋画面外）は `shouldPlay=false`＋`pauseIfPlaying`。
  4. laidOut 前は現行どおり VISIBLE 保留＋`container.post` で再評価（画面外誤 start 回避）。
- **`togglePlaybackAt(int pageX, int pageY)`**（UI スレッド）: overlay を挿入順走査し矩形内包（半開区間）で最初にヒットした overlay に:
  - `player != null && prepared && !errored && isPlaying()`（try で ISE ガード）→ `pause()`＋`userPaused=true`。
  - それ以外（停止中/未 prepared）→ `userPaused=false`＋`userPlaySeq = ++playSeqCounter` → `reposition(scrollY)`。
  - ヒット無しは no-op。

## 検証（DEVELOPMENT §5・device 検証は保留）
- [x] `cargo test --workspace` 緑（engine 無改変の非回帰・Rust 変更なし＝hal-android 26 件含む全緑）。
- [x] `javac`（build_apk.sh の Java コンパイル）成功・APK ビルド成功（署名済み）。
- [x] 独立設計レビュー＝条件付き APPROVE→🟡2（座標取り違え/scrollY 二重出所）を §9.2 エコーバック方式で根治＋🔵3 を doc 回収。
- [x] 独立コードレビュー＝APPROVE（blocker/Major 0）。Minor 2＋Nit 1 を回収: **Minor-1** candidate 条件に `!errored`（壊れた動画タップで健全動画を displace しない）・**Minor-2** 未タップ時は旧単一走査へ短絡（`userInteracted` フラグ＝スクロール毎の確保/ソート回避・通常時は device 検証済み挙動を保存）・**Nit** `onLink` に destroyed ガード。回収後に APK 再ビルド成功。
- [ ] 残（人間・device 必須＝実機未接続）: 裸動画タップで play↔pause・link 内動画タップは遷移・同時上限下の手動 play 優先・pause sticky（スクロール往復で自動再開しない）を screencap/logcat 検証（API19 スモークと同扱い）。
