# implement/24 — ページ内リンク #anchor の Android UI（実スクロール）実装 Plan

> 設計正典＝[`architecture/01 §7 URL 解決`](../design/architecture/01_engine_pipeline.md)（同一ページアンカーの分類・絶対スクロール契約・L76）＋[`§8 engine API`](../design/architecture/01_engine_pipeline.md)（`Frame.links` の `anchor_y`＝目標 Y・`None`=navigate・L78-87）。旧 `roadmap/13` は architecture 昇格（2026-07-21）で撤去済み＝参照しない。engine は `LinkArea.anchor_y`（同一ページアンカーの目標スクロール Y・**physical px・scale 適用済**＝`lib.rs:285-291`）を既に出す。ホスト（shell-host）は `ClickAction::Anchor(y)`→`self.scroll = y.clamp(0, max_scroll())` を実装済み（`main.rs:637-639,984-985`）。**本 doc はその Android UI 配線のみ**（follow-up）。
> **現状の穴**: `hal-android/src/session.rs::hit_link` は `anchor_y=Some` のリンクを**意図的に skip**（`session.rs:108-113`・コメント「実スクロール UI は device follow-up」）＝アンカータップは現状 no-op（href=null→動画/画像判定へ素通り）。
> **鉄律の筋**: **engine crate は無改変**。追加は hal-android（`session.rs` 純ロジック＋`jni.rs` getter）と Java shell 層（scrollTo・onLink 分岐）だけ。scrollY の所有は engine thread のまま（`scrollTo` は絶対スクロール＝再フェッチせず再 blit のみ）。tap-to-load image（[`implement/23`](23_lazy_image_android_plan.md)）と同じエコーバック 1 往復に相乗りする。

## 方式

タップ 1 回の解決順を **link(navigate) → anchor(scroll) → video(tap play/pause) → image(placeholder 取得)** に拡張する。`<a>` は engine で `anchor_y` の有無により navigate リンク（`None`）と同一ページアンカー（`Some(y)`）に分かれ、両者は排他（`hit_link` は `anchor_y.is_none()` のみ返す・`hit_anchor` は `anchor_y.is_some()` のみ返す）。∴ href（navigate）と anchorY（scroll）は同時に立たない。3 領域（link/video/image）が互いに素なのは implement/23 で layout 確認済みで、anchor は link の一種ゆえ同様。

ホスト参照（`main.rs:637`）は `hit_link` が `ClickAction`（Navigate/Anchor 統合）を返す**単一走査**（`frame.links` 先頭一致）だが、Android の JNI は hitLink（String href）と分離済みゆえ **`hit_anchor`（int 目標 Y）を別 getter**として足し、EngineThread が 1 往復で両方 pull してエコーバックする（tap-to-load image の `hitImage` と同型）。**等価性の前提（レビュー Minor 回収）**: 2 独立走査（hitLink＝`anchor_y.is_none` 先頭一致・hitAnchor＝`anchor_y.is_some` 先頭一致）＋固定分岐順（href→anchorY）がホストの単一走査と等価なのは、**navigate リンク矩形とアンカーリンク矩形が互いに素**（あるタップ点が両方には入らない）という通常レイアウトの前提下のみ。ホストも `frame.links` 順走査で同じ前提に依存する。矩形が重複した場合は Android は href 優先で解決する（ホストは frame.links 順）。

## 変更ファイル

### 1. `crates/hal-android/src/session.rs` — 純ロジック 1 メソッド（host テスト可能）
- **`hit_anchor(&self, page_x: f32, page_y: f32) -> Option<i32>`**: `frame.links` を走査し `l.anchor_y.is_some() && l.rect.contains(page_x, page_y)` の最初のリンクの目標 Y を返す。値は `floor_i32(y)`（既存 `session.rs:128`・anchor_y は非負 physical px）。ホスト `hit_link`（`ClickAction::Anchor`）と同じ意味＝目標 Y は要素上端の page 座標（scrollY にそのまま代入するとその要素が viewport 上端に来る）。
- host テスト: navigate リンクとアンカーリンクを 1 本ずつ持つページで、(a) アンカーリンク中心で `hit_anchor` が `Some(y>=0)`・`hit_link` は `None`（既存 `hit_link_skips_in_page_anchor` と対）、(b) navigate リンク中心で `hit_anchor` が `None`・`hit_link` が href、(c) どちらでもない点で両方無し。

### 2. `crates/hal-android/src/jni.rs` — getter 1 本（読み取り＝session_ref）
- **`int hitAnchor(long h, int pageX, int pageY)`**: `session_ref`→`hit_anchor`→目標 Y（>=0）。**アンカー無し/無効ハンドルは -1**（有効な目標 Y は非負ゆえ -1 と衝突しない・Y=0＝ページ先頭は正当な値で -1 と区別可能）。`hitImage` と同型。

### 3. `android/.../NativeEngine.java` — native 宣言 1 本
- `static native int hitAnchor(long h, int pageX, int pageY);`（同一ページアンカーの目標スクロール Y・無しは -1）

### 4. `android/.../EngineThread.java` — hitLink 拡張＋scrollTo
- **`Listener.onLink`** を `onLink(String href, int anchorY, int imageNode, int pageX, int pageY)` に拡張（shell 内部契約）。javadoc に「anchorY＝hitAnchor の結果（-1=無し・>=0=同一ページアンカーの目標スクロール Y）」。
- **`hitLink(viewX, viewY)`** ブロックで、`hitLink`／`hitImage` に続けて `int anchorY = NativeEngine.hitAnchor(handle, pageX, pageY)` を**同一 pageX/pageY で** pull し、`onLink(s, anchorY, imageNode, pageX, pageY)` でエコーバック。
- **`scrollTo(int targetY)`** を追加（`scrollBy` と同型だが**絶対**指定）: `engineHandler.post` で `scrollY = targetY; clampScroll(); blit(); notifyScroll();`（再フェッチ・再 render しない＝再 blit のみ）。`clampScroll` が `[0, max]` に丸める（ホスト `y.clamp(0, max_scroll())` と同意味）。`handle==0` でも scrollY 操作は無害だが、blit/notify は既存 scrollBy と同じく handle 非依存で安全。

### 5. `android/.../BrowserActivity.java` — onLink 順序分岐にアンカーを追加
- `onLink(String href, int anchorY, int imageNode, int pageX, int pageY)`（destroyed ガード踏襲）:
  - `href != null` → `loadUrl(href, true)`（**link 優先**）。return。
  - `anchorY >= 0` → `engine.scrollTo(anchorY)`（**同一ページアンカー＝絶対スクロール**・navigate しない＝reload 退行防止）。return。
  - `videoOverlays.togglePlaybackAt(pageX, pageY)` が true → return。
  - `imageNode >= 0` → `engine.loadImage(imageNode, cssWidth, scale)`。

### 6. `tests/anchor.html`（新規・device 検証 fixture）
- 上部に `<a href="#bottom">最下部へ</a>`＋比較用 navigate リンク（`basic.html`）、filler 8 セクション、`<h2 id="bottom">最下部セクション</h2>`、**その後にビューポート 1 画面分以上の後続本文**（レビュー Minor 回収＝`anchorY < max_scroll` を保証し `#bottom` が**上端に着地**することを決定的に検証・末尾に置くと clamp で上端に届かず決定力を欠くため）。タップで `#bottom` が viewport 上端付近へスクロールすることを screencap で確認。
- **注（clamp の正常挙動）**: ページ末尾近傍のアンカーは `anchorY > max_scroll` となり `scrollTo` が `max_scroll` に丸めるため上端に届かない——これは**退行でなくホストと同一の正常挙動**（`y.clamp(0, max_scroll())`）。∴ 決定的検証は末尾から十分離れたアンカーで行う。

## 検証方針（DEVELOPMENT §5）
- [x] `cargo test --workspace` 緑（**321 passed**＝前 320＋session 新規 1）。新規＝`hit_anchor_returns_target_y_only_for_in_page_anchor`（アンカーは目標 Y・navigate は None・排他・遥か外は None）。engine 無改変の非回帰。
- [x] `android/build_apk.sh` 成功＝jni.rs の `hitAnchor` が armv7 でコンパイル・javac 緑（警告は既存 source-8 のみ）。
- [x] **実機 KYV43**（`tests/anchor.html` を `adb reverse tcp:8091`＋http.server で・logcat＋screencap）: **アンカーリンク「→ 最下部セクションへジャンプ」タップ→`#bottom`（赤 h2）が画面上端に着地**（後続本文が下に見える＝clamp されず上端着地）・**URL 不変・net fetch 一切なし**（reload 退行なし・scroll のみ）を実証 ✓。**navigate リンク「basic.html へ遷移」タップ→basic.html を fetch**（onLink 順序変更の回帰なし）✓。
- [x] 独立設計レビュー＝**APPROVE with minor**（Minor 3=正典リンク訂正〔roadmap/13 撤去済→architecture/01 §7・§8〕・fixture に後続本文追加で上端着地を決定化＋clamp 正常挙動明記・2 分割 getter 等価性の前提明記、を回収）。
- [x] 独立コードレビュー＝**APPROVE with minor**（blocker/Major/Minor 0・reviewer が自身の `cargo test -p hal-android` 32 緑＋`--workspace` 緑〔shell-host の 1 件は既存 flaky で再実行緑・本変更無関係〕で裏取り）。Nit-1＝host テストの `y>=0` が floor_i32 で自明成立ゆえ pass-through（`y==floor_i32(anchor_y)`）＋正値を締める assert に強化して回収。Nit-2（矩形重複時のホスト/Android 分岐差）は §方式で受容明記済み・観察（shell-host flaky）は本変更無関係ゆえ対応不要。観点＝鉄律（engine diff 0）・座標一貫・排他順序・scrollY 所有・reload 退行防止すべて CONFIRMED。

## follow-up（範囲外）
- スクロールアニメーション（現状は即時ジャンプ＝ホスト shell と同じ）。
- アンカー履歴（戻るでアンカー前スクロール位置へ）＝C ビューポート/状態層。
