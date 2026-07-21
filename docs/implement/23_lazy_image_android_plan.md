# implement/23 — A2 遅延読込の Android 配線（tap-to-load image）実装 Plan

> 設計正典＝[`roadmap/20_lazy_resources.md`](../design/roadmap/20_lazy_resources.md) §4「shell の配線」＋§4「Android」＋§8 as-built（`ImageArea` は (rect, node) のみ・リンク内 img は遷移優先・poster クリック取得は `<img>` のみ）。engine 側（`Engine::load_image`・`Frame.image_areas`）は前セッションで実装・独立コードレビュー APPROVE 済み（commit `1f9b223`）。本 doc は**その Android UI 配線（follow-up §2-0）**のみを扱う。
> **鉄律の筋**: **engine crate は無改変**。追加は hal-android（`session.rs` 純ロジック＋`jni.rs` getter/呼び手）と Java shell 層だけ。ヒットテストは既存の `hitLink` と同じ「ページ座標を engine 側で解決」パターンに揃え、取得トリガ（`load_image`）は既存 `rerender` と同じ「再フェッチせず再 render・スクロール保持」の worker 経路に揃える。
> **ホスト参照実装**: shell-host が同一設計を実装済み（`hit_image`＝`main.rs:648`・`Request::LoadImage`＝`main.rs:426`・順序 links→(videos)→images＝`main.rs:980-996`）。Android はこれを JNI 越しに写す。

## 方式（案の選択）

タップ 1 回で「リンク／裸動画トグル／未取得画像取得」のいずれかを解決する。順序は **links → videos(tap play/pause) → image placeholders**（roadmap/20 §4・動画 §9 と同居）。3 者の hit 領域は互いに素（`<a>`/`<video>`/未取得 `<img>` は別ノード）だが、ホストと同じ documented 順序を保つ。

- **リンク**＝native `hitLink`（既存・href 返却）。
- **動画トグル**＝main スレッドの `VideoOverlayManager.togglePlaybackAt`（overlay View の実座標で判定・既存）。
- **画像 placeholder**＝native `hitImage`（新規・node 返却）。

決定ロジックは main に集約する（**動画 overlay の状態＝再生/音声/pause は main スレッド所有**ゆえ 3 者判定は main で行うのが自然。当たり判定自体はエコーバックされた page 座標で行い view 座標依存ではない＝設計レビュー Minor 訂正）。∴ engine thread の `hitLink` ブロックで **href と imageNode を同一パスで引いて main へエコーバック**し（同一 pageX/pageY・座標二重出所を排除＝§9.2 の型を踏襲）、main が上記順序で分岐する。

| 案 | 内容 | 判定 |
|---|---|---|
| A. tap 毎に native を 2 往復（hitLink→（無ければ別 post で）hitImage） | 2 回の engine thread post | 不可（座標/スクロールが post 間でずれ得る・レイテンシ増） |
| B. hitLink ブロック内で hitImage も引き 1 回で両方エコーバック | href＋imageNode を onLink で返す | **採用**。座標一貫・1 往復・§9.2 と同型 |

## 変更ファイル

### 1. `crates/hal-android/src/session.rs` — 純ロジック 2 メソッド（host テスト可能）
- **`hit_image(&self, page_x: f32, page_y: f32) -> Option<usize>`**: `self.frame.as_ref()?.image_areas` を走査し `rect.contains(page_x, page_y)` の最初のノードを返す（shell-host `hit_image` と同型・`main.rs:648`）。取得済み img は engine が `image_areas` に載せないため hit 対象は未取得のみ。
- **`load_image(&mut self, node_index: usize, css_width: u32, scale: f32) -> i32`**: `doc.take()`→`engine.load_image(&mut doc, node_index, &*net)`→`render`→`doc` 戻し（`rerender` と同型・スクロールは Java 側が保持）。Document 未保持は `CODE_INTERNAL`。戻り値のロード成否は無視（成否によらず再 render で反映＝成功なら画像・失敗/上限なら placeholder or alt のまま。ホスト `load_image`＝`main.rs:372` と同じ「成否によらず再 render」）。
- host テスト（`#[cfg(test)]`・font-gated パターン踏襲）。**現 `MockNet` は URL を無視して単一固定 body を返す**（`session.rs:200-214`）ため、成功パス（画像 decode→`image_areas` から外れる）検証には **URL で body を出し分ける net が必要**（設計レビュー Minor 回収）。∴ engine テストの `BytesNet` 相当の小さな `PagesNet`（`url→(bytes, content_type)`）をテスト補助に足す（画像バイトは engine テストと同じ `imagedec/testdata/rgba_2x2.png` を `include_bytes!`）。テスト:
  - (a) `hit_image` が placeholder 矩形内でノードを返し外では None（**load 遅延ゆえ画像 fetch 不要**＝HTML に `<img>` を置くだけで `image_areas` が埋まる・既存 MockNet でも可）。
  - (b) `load_image` 後に当該ノードが `image_areas` から外れる（`PagesNet` で PNG を供給し成功パスを本検証）。
  - (c) 未 navigate（Document 未保持）は `CODE_INTERNAL`・navigate 後は `CODE_OK`。負/範囲外 node は panic せず（engine 側で末尾 None→false）。

### 2. `crates/hal-android/src/jni.rs` — getter/呼び手 2 本（既存と同型）
- **`int hitImage(long h, int pageX, int pageY)`**: `session_ref`→`hit_image`→ヒットは `node as jint`、無し/無効ハンドルは **-1**（`frameVideoCount` と同じく読み取りのみ＝`session_ref`）。node は arena index（usize）＝jint に収まる想定だが `> i32::MAX` は -1 扱い（防御）。
- **`int loadImage(long h, int node, int cssWidth, float scale)`**: `session_mut`→`node` を `usize::try_from`（**負 node** は変換不能で `CODE_INTERNAL`）→`session.load_image(node, css_width_u32(cssWidth), scale)`。無効ハンドル/Document 未保持も `CODE_INTERNAL`（`navigate`/`rerender` と同型）。**arena 範囲外の正 node** は engine が末尾 None→false で無害 no-op＝`CODE_OK`（placeholder 継続・テスト `load_image_out_of_range_node_is_harmless`）。

### 3. `android/.../NativeEngine.java` — native 宣言 2 本
- `static native int hitImage(long h, int pageX, int pageY);`（未取得画像 placeholder のノード・無しは -1）
- `static native int loadImage(long h, int node, int cssWidth, float scale);`（当該画像を取得して再 render・エラーコード）

### 4. `android/.../EngineThread.java` — hitLink 拡張＋loadImage 経路
- **`Listener.onLink`** を `onLink(String href, int imageNode, int pageX, int pageY)` に拡張（shell 内部契約）。javadoc に「imageNode＝hitImage の結果（-1=無し）＝未取得画像 placeholder のタップ取得に使う」。
- **`hitLink(viewX, viewY)`** ブロックで、`hitLink` に続けて `int imageNode = NativeEngine.hitImage(handle, pageX, pageY)` を**同一 pageX/pageY で**引き、`mainHandler.post(() -> l.onLink(s, imageNode, pageX, pageY))`。
- **`loadImage(int node, int cssWidth, float scale)`** を追加（**scrollY をリセットしない**・`handle == 0` ガードを navigate/rerender と対称に明記＝Nit 回収）: `engineHandler.post` で `handle==0`→`notifyEngineUnavailable`／else `NativeEngine.loadImage(handle, node, cssWidth, scale)`→`refreshBitmap`→`clampScroll`→`blit`→`notifyScroll`→**`notifyVideoRects()`**。
  - **⚠️ Major 回収（設計レビュー）**: 当初案の `notifyVideos` は **`setVideos`→`clear()`** を通り、全 MediaPlayer/Surface を release し `userInteracted`/`playSeqCounter`/`userPaused`/`userPlaySeq`/`muted`/`soundOverlay` を初期化する（`VideoOverlayManager.java:109-113,281-287`）＝**画像タップ毎に device 検証済みの tap-play/pause（§9）・unmute（§10）状態を破壊**する。画像タップは本 closure の中核操作で頻発するため看過不可。∴ **loadImage は破壊的 rebuild を呼ばず、非破壊の rect 更新経路 `notifyVideoRects()` を新設**する。
  - **`notifyVideoRects()`**（新規・`notifyVideos` と同じく engine thread で count→各 index を pull し `List<VideoInfo>` を作る）は、`onVideos` ではなく **新 listener `onVideoRects(List<VideoInfo>)`** へ post する。navigate/rerender は従来どおり `notifyVideos`（`onVideos`＝rebuild）を使い、**device 検証済み経路は無改変**（blast radius を loadImage に限定）。
  - `notifyNavigated` は URL/title 不変ゆえ呼ばない。**`truncated` の陳腐化**（画像取得で高さが伸び false→true になり得る）＝`onNavigated` のみが `truncated` を UI（title 接尾「（一部のみ表示）」）へ運ぶため次 navigate/rerender まで残る。**cosmetic ゆえ受容**（history push を伴う onNavigated 再呼びは避ける）＝設計レビュー Minor を明示受容。

### 5. `android/.../BrowserActivity.java` — onLink 順序分岐＋onVideoRects
- `onLink(String href, int imageNode, int pageX, int pageY)`（destroyed ガードは現行踏襲）:
  - `href != null` → `loadUrl(href, true)`（**link 優先**＝`<a><img>` は遷移・従来どおり）。return。
  - else `videoOverlays.togglePlaybackAt(pageX, pageY)` が **true**（動画ヒット＝トグル済み）→ return。
  - else `imageNode >= 0` → `engine.loadImage(imageNode, cssWidth, scale)`（未取得画像 placeholder のタップ取得）。
- 座標/フィールド退避はしない（エコーバックで一貫・§9.2 の型）。
- **`onVideoRects(List<VideoInfo> videos)`**（新 Listener・destroyed ガード）: `videoOverlays.updateRects(videos, lastScrollY)`（非破壊 rect 更新）。

### 6. `android/.../VideoOverlayManager.java` — togglePlaybackAt を boolean 化＋非破壊 updateRects
- `void togglePlaybackAt` → **`boolean togglePlaybackAt`**: ヒットしてトグルした最初の overlay で `return true`、ヒット無しは末尾 `return false`。動作は不変（順序分岐の「動画を消費したか」を呼び手へ返すだけ）。
- **`Overlay.info` を `final` から可変へ**（rect 更新のため再代入可能に）。player/surface/prepared/userPaused/userPlaySeq/muted 等の状態フィールドは Overlay オブジェクトに紐づくため保持される。
- **`updateRects(List<VideoInfo> list, int scrollY)`**（新規・UI スレッド・**非破壊**）＝画像取得の reflow で動画矩形だけがずれ得るケースの追従:
  - **構造同一判定**: `list.size() == overlays.size()` かつ全 index で `list.get(i).src.equals(overlays.get(i).info.src)`（画像取得は `<video>` DOM を変えないため通常成立）。
  - **成立** → 各 `overlays.get(i).info = list.get(i)` に**差し替え**（pageX/pageY が新値へ）、pageW/pageH が変わっていれば TextureView の LayoutParams も更新（画像取得では video 寸法は属性由来ゆえ通常不変だが防御）。その後 `reposition(scrollY)`。**`clear()` を呼ばない＝再生/音声/pause/優先度を保つ**。
  - **不成立**（構造変化＝画像取得では想定外）→ 安全側で `setVideos(list, scrollY)` にフォールバック（rebuild）。
  - list/overlays とも空なら no-op（動画なしページはゼロコスト）。
- **注**: この非破壊経路は loadImage 専用。navigate（新ページ＝別構造）・rerender（回転）は従来どおり `setVideos`（rebuild）で、既存 device 検証済み挙動（rerender の Minor-4 rebuild 含む）を保存する。

## 検証方針（DEVELOPMENT §5）
- [x] `cargo test --workspace` 緑（**320 passed・警告ゼロ**＝前 316＋session 新規 4）。engine 無改変の非回帰。session 新規＝`hit_image_returns_node_in_placeholder_and_none_outside`・`load_image_fetches_only_clicked_node_and_removes_placeholder`（`PagesNet`）・`load_image_without_navigate_is_internal_error`・`load_image_out_of_range_node_is_harmless`。
- [x] `android/build_apk.sh`（javac＋.so armv7＋hand-roll APK）成功＝**jni.rs が armv7 でコンパイル**（`hitImage`/`loadImage` 検証）・javac 緑（警告は既存 source-8 廃止のみ）。
- [x] **実機 KYV43**（`tests/images.html` を `adb reverse tcp:8091`＋http.server で・logcat＋screencap）: **(a)** 裸 `<img>` placeholder タップ→**当該 URL だけ 1 fetch**（`img/stripes_48x32.png` のみ・logcat 実証）・当該画像表示・他 placeholder のまま ✓／**(b)** `<a><img>` タップ→**`basic.html` へ navigate**（画像取得でなく遷移＝リンク優先・logcat 実証）✓／**(c)** 取得後スクロール位置保持 ✓／**(d)** broken 参照タップ→**alt「（代替テキスト）」へフォールバック**（placeholder 消滅）✓。ロード時に画像 fetch が一切無い（load 遅延）も logcat で実証。
- [x] **動画状態の非破壊性**（Major 回収）: 独立設計レビューが `updateRects` の非破壊経路（`clear()` 不使用・`info` 差し替え＋`reposition` のみ）を実コードで CONFIRMED。loadImage は `notifyVideoRects`（onVideoRects）を通り navigate/rerender の rebuild 経路に触れない。device での動画同居スポット確認は follow-up（decisive な外形確認が難＝視覚で「非 rebuild」を判別しにくいため）。
- [x] 独立設計レビュー＝**REQUEST_CHANGES→回収→再レビュー APPROVE**（Major=notifyVideos 破壊を非破壊 updateRects へ・Minor 3=根拠訂正/テスト net/truncated 受容・Nit=handle==0 ガード・追加 Nit=pullVideos helper 抽出も採用）。
- [x] 独立コードレビュー＝**APPROVE with minor**（blocker/Major 0・reviewer が自身の `cargo test -p hal-android` 31 緑＋`cargo test --workspace` 全緑で裏取り）。Minor 1＝`jni.rs::loadImage` の doc 文言（arena 範囲外の正 node は CODE_INTERNAL でなく engine no-op で CODE_OK）を訂正＋本 doc §3 も併せて訂正（挙動はテスト済で正しく文言のみ）。Nit 2（全タップで hitImage 計算＝案 B の必然コスト・onVideoRects の reposition 二重＝冪等）は修正不要。観点＝鉄律（engine 無改変・diff 0 行）・座標一貫・順序（3 領域が layout で互いに素と確認）・スクロール保持・動画状態の非破壊性・スレッド契約すべて CONFIRMED。

## follow-up（本 closure 範囲外）
- リンク内 placeholder の取得手段（長押し等）＝roadmap/20 §8 follow-up（`<a><img>` は遷移優先ゆえ placeholder hit が dead）。
- 全取得トグル UI（`load_all_images`）の Android ボタン＝A3 per-site 記憶と併せて。
- placeholder caption に alt（roadmap/20 §8）。
