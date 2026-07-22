# implement/28 — loading-panel（policy-panel 第1増分・Android overlay Loading タブ）

> 状態: 計画（設計正典＝[`roadmap/22`](../design/roadmap/22_resource_filter.md) §2/§7.2・design review APPROVE 済）· closure=`loading-panel`（`policy-panel` の第1増分）· 対象=実機（KYV43・API25/armv7 互換）

## 0. 位置づけとスコープ判断

roadmap/22 §7.2 の `policy-panel` は「overlay パネル＋topbar `app|URL|menu`＋Loading タブ＋P1 ポリシーの Java 露出（許可/blacklist 呼び手）」を束ねる。だが本セッションの調査で判明した非自明事実:

- **Android には永続層が皆無**（`hal::Storage` 実装なし・SharedPreferences 未使用・bookmarks/history も host 専用）。Android は現状 navigate/back のみの純ビューア。
- `resource_policy`（per-site 画像モード＋blacklist）は **host の `shell-host` バイナリの std モジュール**で、hal-android（`#![no_std]`）からは使えない。
- 鉄律の分界（[`DEVELOPMENT §1.2`](../design/DEVELOPMENT.md)「状態/UI/blacklist は shell」）に照らすと、**Android の shell は Java 層**。∴ per-site 永続は Android では Java（SharedPreferences）に建てる新サブシステム＝独立した相応の作業。

これを本 closure（UI パネル土台）と同一差分に詰めると巨大・査読困難。hal-android を増分 1〜5 に割った流儀に倣い分割する:

- **本増分 `loading-panel`（含む）**: ①topbar に app_icon エントリ点（Go 撤去・navigate は IME action へ一本化＝既配線）②overlay ボトムシート・パネル（§2 の土台・`contentFrame` 上に重ねる＝VideoOverlay と同機構）③**Loading タブ**＝`image_manifest` の全候補（下方の未スクロール分含む）を一覧し、per-item「取得」＋「全取得」。JNI に manifest getter＋バッチ `loadImages`（engine 無改変・getter パターン）。実機 screencap 検証。
- **繰り延べ（明記・follow-up）**: `policy-store-android`＝per-site 永続（「常に全取得」の再訪保持・blacklist 作成/マッチ・wildcard 昇格）＝Android 永続層（SharedPreferences ベースの Java shell store）を建てる。`menu_icon`（bookmarks/history/settings）も永続依存で別途。Cookies/Network タブ（§7.3）も別 closure。

**「常に全取得」の非永続版＝「全取得」（今このページの全候補を取得）は本増分に含む**（per-session の即時取得）。再訪をまたぐ Always と blacklist は永続が要るので follow-up。

## 1. 鉄律の遵守

- **crates/engine 無改変**: 既存 `Engine::image_manifest`（read-only getter・roadmap/22 P1 で追加済）と既存 `Engine::load_image` のみ使う。engine への新規 API・Frame 変更なし。
- **hal trait 無改変**: `hal::Net`/`hal::Storage` の trait 面は触らない。
- 新規は **hal-android の `Session`（OS adapter glue）＋JNI 境界＋Java shell** に閉じる。`Session` は Document を保持済（`doc: Option<Document>`）ゆえ manifest を getter で出せる。

## 2. Rust 側（`crates/hal-android`）

### 2.1 `Session`（session.rs）

- **manifest キャッシュ**: `manifest: Vec<ResourceCandidate>` を Session に持たせ、doc を差し替える箇所（`navigate`・`rerender`・`load_image`・後述 `load_images`）で `self.manifest = self.engine.image_manifest(&doc)` を再計算（`frame` と同じ epoch で更新＝index 空間は単一 render 内で安定＝単一 engine thread 契約と整合）。navigate 前は空。
  - 純関数 `image_manifest` の再計算ゆえ doc 不変なら決定的。キャッシュは count→index の 2 コールで同一スナップショットを保証する（video の `frame.videos` と同型）。
- getter: `image_manifest_len()->usize`・`image_manifest_node(i)->Option<usize>`・`image_manifest_url(i)->Option<&str>`（範囲外は None）。
- **バッチ取得** `load_images(&mut self, nodes: &[usize], css_width, scale)->i32`: doc を take→各 node を `engine.load_image(&mut doc, node, net)` でループ取得→**最後に 1 回だけ render**→doc 戻し。CODE_OK/CODE_INTERNAL（doc 未保持）。範囲外 node は engine 側で無害（既存契約）。1 render に畳むことで n 枚取得の n 回 reflow を避ける（host `fetch_images_for` の per-item ループを Android 用に 1-render 化）。
- host テスト（`PagesNet` 既存）: manifest len/url/node が DOM の全 img を過不足なく拾う・navigate 前は空・`load_images` で複数 placeholder が一括で外れる・空配列は no-op で CODE_OK・範囲外 node 無害。

### 2.2 JNI（jni.rs）＋`NativeEngine.java`

`frameVideo*` idiom（count＋per-index・UTF-8 `byte[]`）に揃える:

- `imageManifestCount(h)->int`（無効/Frame 前=0）
- `imageManifestNode(h,i)->int`（範囲外=-1）
- `imageManifestUrl(h,i)->byte[]`（UTF-8・範囲外/無効=null）
- `loadImages(h, int[] nodes, cssWidth, scale)->int`（エラーコード）

`int[]` の受けは jni-sys で `jintArray`→`GetIntArrayElements`/`ReleaseIntArrayElements`（unsafe・`// SAFETY:` 必須・既存 `framePixels` の direct buffer 扱いと同流儀）。null/空配列は空スライス扱い。

## 3. Java 側（`android/src/...`）

### 3.1 topbar（`BrowserActivity.buildUi`）

- `[app_icon][addressBar]` へ。**Go ボタン撤去**（IME_ACTION_GO は既配線＝機能欠落なし・§2 Nit）。app_icon = 左端の `Button`（文字「≡」or アイコン）→ `togglePanel()`。
- `menu_icon` は本増分では出さない（永続依存の browser ops は follow-up）。将来 topbar 右に足す余地だけ残す。

### 3.2 overlay パネル（新 `LoadingPanel` view or inline）

- `contentFrame`（FrameLayout・SurfaceView と video overlay の親）に**ボトムシート風の子 View** を足す（初期 GONE）。背後ページは描画継続（overlay ＝§2 ユーザー確定）。半透明背景＋下部に縦 `LinearLayout`（タイトル「読み込み」＋候補リスト `ScrollView`＋「全取得」＋「閉じる」）。
- **Loading タブのみ**（Cookies/Network は follow-up ゆえタブ切替 UI は最小＝単一ペイン。将来タブ化する余地をコメントで残す）。
- リスト行 = `[取得] <URL 省略表示>`。取得済み（manifest にあるが placeholder でない）判定は engine 側 image_areas と付き合わせが要り複雑ゆえ、本増分は**「取得」ボタン押下で当該 node を loadImage、押下後は行を淡色/「取得済」表示に更新**（楽観的・再 render 後の実状は次パネル開閉で再取得）。
- 「全取得」= 現 manifest の全 node を `loadImages` バッチで取得しパネルを閉じる（or リスト更新）。

### 3.3 EngineThread 配線

- `pullImageManifest()`（`pullVideos` と同型・engine thread 上で count→index）→ `List<ImageCandidate>`（新 immutable DTO＝node,int + url,String）を main へ post するための getter。パネルを開く時に engine thread へ要求し Listener で受ける（`onImageManifest(List<ImageCandidate>)` を Listener に追加）。
- `loadImages(int[] nodes, cssWidth, scale)`（`loadImage` 単数と同型・完了後 refreshBitmap/blit/notifyScroll/notifyVideoRects＝非破壊で動画状態保持）。
- 単数 `loadImage`（既存・placeholder タップ）はそのまま。パネルの per-item「取得」は既存 `loadImage(node,...)` を再利用（新規配線不要）。

## 4. 検証

1. **ホスト** `cargo test --workspace` 全緑（+ Session の manifest/load_images テスト）。lib clippy 0。
2. **APK ビルド** `android/build_apk.sh`（armv7/API19・現行エンジン込み）。
3. **実機 KYV43**（[[android-build-toolchain]] §実機テストの型）:
   - `adb reverse` + ホスト http.server で画像複数の fixture を出す。
   - app_icon タップ→パネル表示・背後ページ描画継続を screencap 視認。
   - 候補一覧が全 img（下方含む）を列挙・「取得」で当該画像描画・「全取得」で全描画を screencap 視認。
   - logcat で `loadImages`/manifest count を確認。
   - 回転でパネル状態が壊れないこと（最低限クラッシュしない）。
4. **非回帰**: 既存の placeholder タップ取得・リンク遷移・スクロール・動画が従来どおり。

## 5. 独立コードレビュー

engine 無改変（git diff で確認）・JNI unsafe の SAFETY・単一スレッド契約（NativeEngine 呼びが EngineThread 限定）・manifest キャッシュの epoch 整合・overlay のライフサイクル（onDestroy で参照を残さない）を観点に独立レビュー→回収。

## 6. 参考

- [`roadmap/22`](../design/roadmap/22_resource_filter.md)（§2 UI・§7.2 phasing）
- 既存 idiom: `frameVideo*`（jni.rs/NativeEngine/EngineThread.pullVideos）・`VideoOverlayManager`（overlay 機構）・`load_image`（Session/JNI）
- host 前身: `shell-host/src/main.rs` `fetch_images_for`/`maybe_autofetch`（per-item ゲート）
