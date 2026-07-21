# implement/21 — d 動画 第2 closure（Android 再生バックエンド）実装 Plan

> 設計正典＝[`roadmap/03_video.md`](../design/roadmap/03_video.md) §5（スクロール追従）・§6（Android MediaPlayer）。本 doc はその concrete 配線 Plan（[`implement/20`](20_video_plan.md) が第1 closure だったのに続く第2）。
> **鉄律の筋**: 第2 closure は **engine 無改変**（読み取り専用 JNI getter を 4 本足すだけ）で、**再生の実体は全て Java shell の責務**（サーフェス生成・配置・追従・再生制御）。roadmap/03 §2 の結論（VideoSurface は HAL trait でなく shell 層）を実装で実証する。
> **前提の到達点**: engine は既に `Frame.videos: Vec<VideoArea>`（矩形〔ページ座標・物理 px〕＋src〔絶対 URL〕＋poster〔Option〕）を出す（第1 closure・commit 3fa1956）。paint はプレースホルダを RGBA に焼く（141064d）。実機スモークで矩形/poster/リンク領域まで視認済（2026-07-21）。

## 段分け

| 増分 | 内容 | 検証 | engine 改変 |
|---|---|---|---|
| **2a** | `Frame.videos` を Java へ渡す JNI getter＋Java 受け取り配線 | ホスト Rust test（Session accessor）＋実機 logcat（矩形/src が Java に届く） | **無**（読み取り getter のみ） |
| **2b** | Java オーバーレイ（TextureView＋MediaPlayer）＋配置＋スクロール追従 | 実機で実動画再生＋スクロール追従を screencap 視認 | **無** |

---

## 増分 2a — JNI getter ＋ Java 受け取り

### Rust: Session accessor（`crates/hal-android/src/session.rs`）
- `pub fn frame_videos(&self) -> &[engine::VideoArea]`: `self.frame.as_ref().map(|f| f.videos.as_slice()).unwrap_or(&[])`。`hit_link` と同じく読み取り専用。
- ホスト test 追加: `<video>` を含む HTML を navigate→`frame_videos()` の件数・矩形・絶対化 src/poster を検証（session.rs の `#[cfg(test)]` に）。src 無し `<video>`（`<source>` も無し）は `Frame.videos` に載らない（第1 closure の寛容除外）ことも確認。

### Rust: JNI 面（`crates/hal-android/src/jni.rs`）— `framePixels`/`hitLink` と同型
4 メソッド追加（全て `session_ref`・単一スレッド契約・SAFETY コメント既存流儀）:
- `int frameVideoCount(long h)`: `s.frame_videos().len()`。ハンドル無効/Frame 無しは 0。
- `int[] frameVideoRect(long h, int index)`: 範囲内なら `[x,y,w,h]`（`VideoArea.rect` の f32 を i32 化・**ページ座標物理 px**）、範囲外/無効は null。→ **`new_int_array` ヘルパ新設**（`new_byte_array` と同型・`NewIntArray`/`SetIntArrayRegion`・OOM 時 `ExceptionClear`→null）。
  - **右端/下端の丸め（Minor-1）**: x/w を各々 `round()` すると右端 `x+w` が最大 1px ドリフトし得る。`x=round(rect.x)`・`w=round(rect.x+rect.w)−round(rect.x)`（下端も同様）で右辺・下辺を導き、poster プレースホルダ（paint 焼き込み）と TextureView 実寸の境界を一致させる。
- `byte[] frameVideoSrc(long h, int index)`: src を UTF-8 `byte[]`（`new_byte_array`）。範囲外は null。
- `byte[] frameVideoPoster(long h, int index)`: poster を UTF-8 `byte[]`。poster 無し/範囲外は null。

> **設計判断（getter の粒度）**: 既存面が per-field getter（frameWidth/Height/Truncated が別メソッド）ゆえ、per-index の型付き getter を踏襲する（単一 blob をシリアライズして Java でパースする案は、Java 側パースが冗長・非型安全なので採らない）。動画件数は小（0〜数個）で per-navigate 一度だけの呼びゆえ JNI 往復コストは無視できる。

### Java: JNI 宣言（`NativeEngine.java`）
上記 4 つの `static native` を追加（javadoc に「範囲外/無し=null」「rect=ページ座標物理 px の [x,y,w,h]」）。

### Java: 受け取り配線（`EngineThread.java`）
- 新 immutable 値クラス `VideoInfo`（`pageX,pageY,pageW,pageH:int`〔物理 px〕・`src:String`・`poster:String|null`）。別ファイル or EngineThread の static nested。
- `Listener` に `void onVideos(java.util.List<VideoInfo> videos)` を追加。
- `navigate`/`rerender` の engine-thread 完了ブロックで、`blit()` 後に **engine thread 上で** video リストを pull（count→各 index の rect/src/poster）し、`rect != null && src != null` のものだけ `VideoInfo` 化。`mainHandler.post` で `onVideos` 通知（`onNavigated` は無改変＝契約面を割らない）。

### 2a の暫定検証フック（BrowserActivity）
- `onVideos` を実装し、まず `Log.i(TAG, "videos=" + n + " " + 各 rect/src)` で logcat 出力（2b でオーバーレイに差し替え）。
- **実機検証**: `adb reverse`＋http.server で `tests/video.html`→logcat に各動画の矩形（物理 px）・src（絶対 URL）・poster が出ることを確認。ホスト: `cargo test -p hal-android` 緑。

---

## 増分 2b — Java オーバーレイ＋MediaPlayer＋追従

### UI 構造の変更（`BrowserActivity.buildUi`）
- 現: root LinearLayout[ bar(横), surfaceView(weight1) ]。
- 変更: surfaceView を **`FrameLayout contentFrame`（weight1）でラップ**し、`contentFrame` の第1子＝surfaceView、以降にオーバーレイ View を重ねる。root は LinearLayout[ bar, contentFrame ]。
- **z-order**: 動画オーバーレイは **`TextureView`**（通常 View としてビュー階層内で合成＝SurfaceView コンテンツの上に出る。SurfaceView 同士の z-order 調整〔setZOrderMediaOverlay〕の面倒を避ける）。MediaPlayer は `TextureView` の `SurfaceTexture`→`new Surface(...)` へ出力。

### VideoOverlay 管理（新クラス `VideoOverlayManager` or BrowserActivity 内）
- UI スレッドのみで触る。現在のオーバーレイ List を保持。
- `onVideos(list)` で: 既存オーバーレイを全 release/removeView →各 `VideoInfo` につき 1 個の `TextureView` を生成し `contentFrame` に `FrameLayout.LayoutParams(pageW,pageH)` で add、`setClickable(false)`（**タッチは下の SurfaceView へ透過**）。`pageRect` と `src` を tag 保持。`SurfaceTextureListener.onSurfaceTextureAvailable` で `MediaPlayer` を生成し `setDataSource(src)`・`setSurface`・`setOnPreparedListener`・`prepareAsync`。
- **初期再生**: prepared で **`setLooping(true)`＋`setVolume(0,0)`（ミュート）＋`start()`**＝ハンドフリー検証用の自動再生。poster は prepared までの間 TextureView 背景に敷く（任意）。
  - **同時デコード上限（Minor-6）**: Android 4.x 実機の HW デコーダは 1〜2 本が普通で、可視動画が多いと MediaPlayer が error（デコーダ枯渇）になり得る。ビューポート外 pause（下記クリップ）で可視数を絞るのが一次緩和。**さらに可視でも同時 start は先頭 N 本（例 N=1）に上限**を掛け、超過分は poster/プレースホルダ表示に留める（次段で N を実測調整）。logcat の MediaPlayer error を検証で監視する。
  - **target/current skew（意図的・[`DEVELOPMENT §1.2`](../design/DEVELOPMENT.md)）**: target＝タップで play/pause・link 内動画はタップで遷移。current（2b）＝ミュート自動ループ再生。タップは非 clickable ゆえ下の SurfaceView へ透過し、**リンク内動画は従前どおり hitLink で遷移**（第1 closure 済）・裸動画の play/pause は次段。engine 改変（VideoArea への link href 付与等）は current では不要。

### スクロール追従（roadmap/03 §5）
- `Listener` に `void onScroll(int scrollY)` を追加。`EngineThread.scrollBy` の `clampScroll()` 後に `mainHandler.post(() -> l.onScroll(scrollY))` を出す（scrollY の所有は engine thread のまま・値だけ渡す）。
- UI 側 `onScroll(scrollY)`: **manager は最新 scrollY をフィールド保持**し、各オーバーレイを `view.setY(pageY - scrollY)`（`contentFrame` は既にツールバーの下＝「画面Y=ツールバー高+pageY-scrollY」の "ツールバー高" は contentFrame の親オフセットで吸収され、frame 内では `pageY - scrollY`）。`setX(pageX)` は不変。
- **ビューポート外クリップ**: `pageY - scrollY + pageH < 0 || pageY - scrollY > contentH` のとき `setVisibility(GONE)`（＋MediaPlayer.pause で省電力）、可視域に戻れば `VISIBLE`（＋start）。
- **a-② 整合**: 追従は UI スレッドの redraw に相乗り（worker 往復・再 render 無し——[`roadmap/10`](../design/roadmap/10_async_fetch.md)）。

#### 配置の駆動（設計レビュー Major-1 回収）
オーバーレイ配置を onScroll だけに依存させると、**navigate/rerender 完了時（scrollBy を通らない）**と**回転（`rerender` は scrollY を 0 に戻さず保持する——`EngineThread.rerender` は `clampScroll` のみ）**で位置がズレる。ゆえに:
1. **`onVideos` の初期配置で必ず `setX(pageX)` と `setY(pageY − 現在scrollY)` を両方セット**する（FrameLayout 子は明示配置しないと (0,0) に積む）。manager が保持する最新 scrollY を使う。
2. **`navigate`/`rerender` 完了ブロックでも `onScroll(scrollY)` を emit**する（navigate は scrollY=0・rerender は保持値）。`onVideos`（リスト）と `onScroll`（scrollY）は独立に飛ぶが、manager が最新 scrollY を保持するのでどちらが先着でも整合する。
3. scrollY の所有は engine thread のまま・値のコピーだけ UI へ渡す既存流儀を踏襲。

### ライフサイクル（設計レビュー Minor-2/3/4 回収）
- 新 navigate/rerender の `onVideos` 冒頭で旧オーバーレイを破棄: `mediaPlayer.stop()/release()`・**`new Surface(...)` で作った `Surface` も `.release()`**（対で・Minor-2）・`removeView`。`onSurfaceTextureDestroyed` は **true を返す**（SurfaceTexture 解放をシステムに委ねる・自前 release と二重にしない）。
- **MediaPlayer 解放は Activity ライフサイクルに紐付ける**（Minor-3。`surfaceDestroyed` は SurfaceView の blit サーフェス破棄専用＝`detachSurface` のみで、contentFrame/TextureView は破棄しない。混同しない）:
  - `onPause`: 可視オーバーレイを `pause`。
  - `onResume`: 可視オーバーレイを `start`（自動ループ復帰・Minor-4。バックグラウンド往復後に止まったままにしない）。
  - `onDestroy`: 全オーバーレイの MediaPlayer/Surface を release。
- 回転（Activity 再生成）: engine（BrowserApp 保持）は Frame を保持→`surfaceChanged`→`rerender`→`onVideos`＋`onScroll` 再発火→新 Activity の manager がオーバーレイ再構築（View は Activity スコープ）。

### 2b の実機検証
- 再生素材: 小さな H.264/AAC mp4（取得済＝`tests/sample.mp4`・avc1+mp4a・1.1MB・CC0）を `adb reverse`＋http.server で `http://127.0.0.1:8091/sample.mp4` 配信。src を差し替えた検証用 fixture を作る。**H.264 mp4 は API19+ 実機で普遍的にデコード可**。
- **HW アクセラレーション先行確認（Minor-5）**: TextureView はウィンドウの HW accel が必須（無効だと黒画）。`targetSdkVersion=19`（≥14）ゆえ既定 ON の見込みだが、2b 実機検証の**最初に単独で**「①TextureView に実映像が出る ②既存 SurfaceView blit が非回帰（黒画/ちらつき無し）」を確認する。出なければ `AndroidManifest.xml` に `android:hardwareAccelerated="true"` を明示。
- 手順: video fixture へ navigate→screencap で ①矩形位置にネイティブ動画が再生（複数フレームで絵が変わる）②スクロールで動画がページに追従③ビューポート外で消える を確認。logcat で MediaPlayer prepared/error を監視（コーデック非対応・デコーダ枯渇は error で顕在化＝機種依存の実測）。
- 非回帰: 動画無しページ（japanese/long/example.com）でオーバーレイ 0・従前どおり描画/スクロール/リンク。

---

## レビュー・検証チェックリスト（[`DEVELOPMENT §5`](../design/DEVELOPMENT.md)）
- [x] 本 Plan を独立設計レビュー（条件付き APPROVE→Major-1〔配置の onScroll 依存/初期配置〕・Minor 1〜6 を Plan へ回収済）。
- [x] 2a 実装→`cargo test --workspace` 緑＋実機 logcat（video.html で count=5・矩形/絶対化 src/poster/`<source>`解決/リンク内一致）→独立コードレビュー APPROVE（Minor-1 floor 統一・Minor-2 単体テスト回収／Minor-3 は非問題）。commit 91fc385/d062baa。
- [x] 2b 実装→実機（KYV43）で再生（H.264 HW デコーダ）/追従/複数同時（上限2）/ビューポート外 pause/リンク内タップ透過遷移/遷移離脱破棄＋非回帰（動画無しページ=オーバーレイ0）を screencap 検証。commit 08e8a98。独立コードレビュー＝REQUEST_CHANGES→Major 2（openPlayer リーク・post 捕捉レース）/Minor 4/Nit 1 を回収し修正版で再検証（commit cf3f308）。
- [ ] 残（人間・次段）: **API19 実機スモーク**（実機検証は Android 7.1.2＝target 下限 4.4/API19 は未検証・レビュー Minor-5）・タップ play/pause（target）・裸動画のリンク非透過制御・ホスト再生バックエンド選定（§6）・architecture 昇格 ratify。
