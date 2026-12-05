# 動画 — プラットフォームサーフェス合成 [2026-7-21-video-overlay]

> 状態: 実2b（第1 closure＝矩形＋プレースホルダ／第2 closure＝Android 再生バックエンド ともに実装・実機検証済／**§9 タップ play/pause・§10 unmute も実機検証済（2026-07-22・KYV43）**／ホスト再生バックエンドは未選定=次段）· 最終更新: 2026-07-22 · SoT: このdoc
> **第1 closure（矩形出力＋プレースホルダ）実装/検証済**: layout（`VideoBox`・置換インライン箱化）・engine（`Frame.videos`・`collect_videos`・poster 取得・リンク領域）・paint（プレースホルダ描画）。**engine API 二段〔load/render〕・hal/hal-host trait 面・shell-host は無改変**（鉄律の実証）。`cargo test --workspace` 全緑・`render_fixture` で 5 ケース視覚確認・HiDPI・起動スモーク非 panic。**設計＋実装レビュー 独立 APPROVE**。実装 Plan＝[`implement/20`](../../implement/20_video_plan.md)。
> **第2 closure（Android 再生バックエンド・§5/§6）実装/実機検証済**: engine 無改変で **shell 層のみ**で再生を実現（§2 の結論を実証）。hal-android に読み取り JNI getter（`frameVideo*`）追加＋Java shell に `VideoOverlayManager`（TextureView+MediaPlayer オーバーレイ・スクロール追従・ビューポート外 pause・同時再生上限）。実機（KYV43/Android 7.1.2）で H.264 再生・追従・複数同時・リンク内動画タップ透過遷移・遷移離脱破棄を screencap 検証。**設計レビュー（条件付き APPROVE→Major-1/Minor 回収）＋2a コードレビュー APPROVE**。実装 Plan＝[`implement/21`](../../implement/21_video_playback_plan.md)。current＝ミュート自動ループ再生。
> **タップ play/pause（§9・target）実装済・device 検証済**: engine 無改変で shell 層のみ（案 B＝既存 `hitLink` の href 有無で裸動画/link 内を判別）。`onLink` にページ座標をエコーバック（共有フィールド退避なし）・`VideoOverlayManager` に `userPaused`（sticky）／手動 play 優先（`userPlaySeq`）／未タップ時は旧単一走査へ短絡。**設計レビュー 条件付き APPROVE→回収・コードレビュー APPROVE**（Minor 2＋Nit 1 回収）。実装 Plan＝[`implement/22`](../../implement/22_video_tap_playpause_plan.md)。**device 検証済（2026-07-22・KYV43/Android7.1.2）**＝裸動画タップで `MediaPlayer: pause`↔`start`・リンク内動画タップは `AndroidNet::fetch basic.html` で遷移（play/pause でなく＝オーバーレイ透過・裸/link 判別を logcat 実証。§9.5）。
> **§10 タップ unmute 実装済・device 検証済（音声パス）**: 手動 play で `VideoOverlayManager` が `requestAudioFocus()`＋`setVolume(1.0,1.0)`（0→1）を発行し AudioPolicy が stream3 を startOutput＝**音声パス完全起動を logcat 実証**（2026-07-22・KYV43・§10.4）。**残（任意）**＝単一音源のクロス移動（別動画タップで前の音が止む）と実聴は未確認（音声パス起動は確認済）。
> **残**: ホスト再生バックエンド選定（§6・純 Rust/vetted・優先度低）・architecture 昇格 ratify（人間・§昇格先予約）・**API19（Android4.4）実機スモーク**（⚠️**機体調達不可が確定**＝user 2026-08-29「Android 4 は用意できなかった。手元の最低は Android 6」。∴ 恒久的に未実施のまま——下限の担保はビルド＋シンボル監査。詳細は [`roadmap/02` 冒頭](02_android_port.md)）・§10 単一音源クロス移動＋実聴（任意）。
> **核心**: `<video>` はエンジンにとって「**プラットフォームの動画サーフェスを重ねる矩形**」に過ぎない。エンジンは動画を復号せず、矩形の位置・サイズ（＋src/poster のメタ）を `Frame` に出すだけ。実際の再生（矩形へネイティブ動画ビューを重ね、スクロールに追従させ、play/pause を駆動）は**シェル・プラットフォーム層の責務**であり、リンク領域リスト（[`architecture/01 §8`](../architecture/01_engine_pipeline.md) の `Frame.links`）と blit（[`architecture/02 §1`](../architecture/02_hal_contract.md)）の既存パターンをそのまま踏襲する。
> **昇格先予約（改訂・§2 の結論を反映）**: 設計確定・実装・検証で ①[`architecture/01 §8 engine API`](../architecture/01_engine_pipeline.md)（`Frame.videos` の追加）＋[`§6 描画`](../architecture/01_engine_pipeline.md)（video 矩形プリミティブ／プレースホルダ）②[`architecture/02 §1 shell プラットフォーム層`](../architecture/02_hal_contract.md)（動画サーフェスの配置・追従を shell 責務として明記）へ吸収し、本 doc を撤去する。**HAL trait 表（[`02 §2`](../architecture/02_hal_contract.md)）へ `VideoSurface` 行は追加しない**——§2 の結論により、動画サーフェスは engine が借りる HAL trait ではなく shell 層の機能だからである。昇格時に [`02 §2`](../architecture/02_hal_contract.md) の予約記述（「VideoSurface は将来スロットとして予約……確定時に本表へ 1 行追加する」）を**撤回**し、「動画サーフェスは shell 層（§1）の機能ゆえ trait 表に載せない」旨へ置き換える。
> **前提**: [`architecture/00 §三層`](../architecture/00_overview.md)・[`01 §4 レイアウト`](../architecture/01_engine_pipeline.md)（置換インライン `<img>` の扱い＝本設計の下敷き）・[`01 §6 描画`](../architecture/01_engine_pipeline.md)（ディスプレイリスト・全ページ RGBA・blit）・[`01 §8 engine API`](../architecture/01_engine_pipeline.md)（`Frame`/`LinkArea`）・[`02 §1`](../architecture/02_hal_contract.md)（HAL trait と shell 層の二層区別）・[`roadmap/02 §確定方針`](02_android_port.md)（Android shell＝SurfaceView blit・タッチ JNI）。関連 backlog（[`04`](04_backlog.md)）＝「フォーム部品オーバーレイ」（input/button を同型の「プラットフォームオーバーレイ矩形」で借用——本 doc §2 の結論が同じ棚に載る）。

## 1. 課題と制約 [2026-7-21-video-overlay]

🔗依存: render-pipeline（ディスプレイリスト／`Frame` に video 矩形）; url-resolution（src/poster の絶対化）

`<video>` を「動く動画」として自前で再生するには **復号（H.264/VP8/…）・音声・タイミング同期**が要る。これらは巨大・危険・プラットフォーム依存であり、**鉄律（[`DEVELOPMENT §1.2`](../DEVELOPMENT.md)「動画復号はプラットフォーム機能へ委譲」）** により**エンジンは一切触れない**。エンジンが no_std 純粋計算である以上、コーデックも音声出力もエンジンには載らない。

したがって設計の骨子は当初調査（設0）どおり:

- **エンジンは `<video>` をレイアウト上「置換インライン要素の矩形」として箱化**し（`<img>` と同系——[`01 §4`](../architecture/01_engine_pipeline.md)）、矩形の位置・サイズと付随メタ（再生元 src・静止画 poster）だけを出力する。
- **再生の実体はプラットフォーム**: Android=`MediaPlayer`+`Surface`（[`roadmap/02`](02_android_port.md)）、ホスト=後日選定（§6）。
- ディスプレイリストを描画の中間表現に挟んである（[`01 §6`](../architecture/01_engine_pipeline.md)）のは、この矩形合成への進化点を確保するため。

**制約（鉄律の帰結）**:
- エンジンは動画を復号しない・音声を出さない・プラットフォームサーフェスを所有しない。出力は `Frame` に載る**純粋なデータ（矩形＋メタ）**に限る。
- エンジン API（同期二段 `load`/`render`——[`01 §8`](../architecture/01_engine_pipeline.md)）は無改変を目指す。`render` の戻り `Frame` に矩形リストを 1 本足すだけで、呼び手（shell）の契約面は `links` と同じ流儀で拡張される。

## 2. 論点＝動画サーフェスは HAL trait か shell 層か [2026-7-21-video-overlay]

当初（設0）は [`architecture/02 §2`](../architecture/02_hal_contract.md) が `VideoSurface` を**将来の HAL trait スロット**として予約していた。設計を詰めた結果、**これは HAL trait にすべきでない**と結論する。理由は「**その trait を借りる可搬な Rust 呼び手が存在しない**」——HAL trait の存在意義（[`02 §1`](../architecture/02_hal_contract.md)）に照らして空だからである。

### 2.1 HAL trait の存在条件（[`02 §1`](../architecture/02_hal_contract.md) の再確認）

HAL trait は「**エンジンと shell が共有する OS 機能**を列挙し、**同一の Rust コードがホストと Android で無改変に動く**よう実装を差し替える」ためにある。逆に、**画面 blit・入力・ウィンドウ生成は trait にしていない**——エンジンは画面を知らずピクセルバッファを返すだけで、blit と入力は**プラットフォームごとの shell 実装が各自の流儀で行う**（ホスト=winit+softbuffer、Android=Java の SurfaceView）から、共有する Rust 呼び手が無い。

### 2.2 動画サーフェスは blit と同じ側にある

| 側面 | 判定 |
|---|---|
| エンジンは動画サーフェスを呼ぶか | **否**。エンジンは復号せず、矩形（`Frame.videos`）を出すだけ。play/pause も駆動しない。 |
| 再生制御（play/pause/seek）を誰が起こすか | **shell**。ユーザのタッチ/クリックを shell がヒットテストして駆動する——スクロール・リンククリックが shell 責務なのと同じ（[`01 §8`](../architecture/01_engine_pipeline.md)「ナビ状態は shell」）。 |
| ホスト shell（Rust）はどう再生するか | shell-host が**ホスト再生バックエンドを直接使う**（§6）。shell-host 自身がホストプラットフォームであり、trait 抽象は要らない（winit/softbuffer を直接使うのと同じ）。 |
| Android shell（Java）はどう再生するか | Java が **`MediaPlayer`+`Surface` を直接駆動**する。エンジンの矩形は JNI getter（`paintBand`/`hitLink` と同型の `frameVideos`）で Java へ渡すだけ。Rust 側に動画 trait は介在しない。 |
| Java の `Surface` を Rust に渡す既存パターンはあるか | **無い**（`grep` で確認済——`ANativeWindow`/jobject Surface を Rust が受ける実装は皆無）。Android の描画は「**Surface は Java に留め、Rust は可搬な RGBA を pull で出す**」（当時は `framePixels`・2026-12-05 から帯の `paintBand`）モデル。動画も同型にすべき。 |

→ **可搬な Rust 呼び手が存在しない**。ホスト再生は shell-host（Rust ホスト）が直接、Android 再生は Java が直接。エンジンは矩形を出すだけ。ゆえに `VideoSurface` を **HAL trait（engine が `&dyn` で借りる面）にしても呼び手が無く、空の抽象**になる。

### 2.3 結論と方式選定

| 案 | 内容 | 判定 |
|---|---|---|
| A. HAL trait `VideoSurface` | engine が `&dyn VideoSurface` を借り、生成/破棄/play/pause を呼ぶ | **却下**。engine は復号もサーフェス操作もしない＝呼び手が無い。Net/FontProvider（engine が借りる入力）と本質が違う。 |
| B. shell 層の機能（採用） | engine は `Frame.videos`（矩形＋メタ）を出すだけ。サーフェス生成・配置・追従・再生制御は各 shell が自前で行う（blit と同列） | **採用**。既存の二層区別（[`02 §1`](../architecture/02_hal_contract.md)）に自然に嵌り、鉄律（engine 無知・OS は端に閉じる）を補強する。a-② の「UI 非停止＝shell 責務」（[`roadmap/10`](10_async_fetch.md)）と同型。 |

**採用＝案 B**。この結論は**「フォーム部品オーバーレイ」（[`04 backlog`](04_backlog.md)）にも波及する**——input/button/select も同じ「プラットフォームオーバーレイ矩形」であり、同様に engine が矩形を出し shell が部品を重ねる（HAL trait 化しない）。本 doc がその棚のパターンを確立する。

## 3. エンジンの矩形出力 [2026-7-21-video-overlay]

🔗依存: render-pipeline（`LayoutTree`/`Frame`/`DisplayList`）; url-resolution（src/poster 絶対化）

`<img>`（置換インライン画像）と `Frame.links`（矩形＋メタを `Frame` に載せる）の既存実装を雛形に、**同型の経路**を 1 本足す。

### 3.1 レイアウト（`crates/layout`）

- **`<video>` を置換インライン要素として箱化**する（`<img>` と同じく強制インライン扱い＝`layout_children` の `force_inline` 判定に `"video"` を足す）。`ImageBox`（配置済み矩形＋付随情報）と同型の **`VideoBox`** を `LayoutTree` に追加する（フィールド＝video 要素の arena index・配置矩形〔CSS px〕・poster の画像ストア index〔`Option`〕・最近傍 `<a>` の index）。
- **子孫を版面に流さない**: `<video>` の子（`<source>`・`<track>`・フォールバックテキスト）は**レイアウトの対象にしない**（置換要素ゆえ内部は箱の内側＝プラットフォームが描く）。`<img>` が子を持たないのに対し `<video>` は子を持つため、**layout の子降下（inline flatten の `<img>` 分岐と同型の `<video>` 分岐を足し、汎用降下アームに落とさない）で `<video>` を葉として止める**のが `<img>` との差分。
- **寸法決定**: `width`/`height` 属性（正整数のみ・`<img>` の `img_display_size` と**同じ属性パース規則**）があればそれ、無ければ**既定 300×150 CSS px**（CSS の置換要素の既定寸法——[参考](#参考文献)。intrinsic を持たない `<video>`/`<canvas>`/`<iframe>` の慣例）。コンテナ幅超過時は等比縮小（`<img>` の `max-width:100%` 相当の既存クランプを流用）。**`img_display_size` は intrinsic 寸法（`ImageRef`）を必須引数に取り video では呼べない**ため、**同じ規則を持つ video 用の寸法関数を新設**する（属性→既定 300×150→行詰め時の既存クランプ）。**意図的簡略**: poster の intrinsic 寸法に box を合わせることはしない（メタデータ取得前の慣例に倣い既定 300×150 を基準にし、poster は箱に scale して敷く）。

### 3.2 poster の再利用（既存画像パイプライン）

`<video poster="URL">` の静止画は、**既存の画像取得・デコード経路をそのまま再利用**する:
- `load` 時の画像収集（`collect_images`）を拡張し、`<img src>` に加え `<video poster>` の URL も取得・デコードして Document の画像ストアへ入れる。
- レイアウトの画像マップ（node index → 画像参照）に video の poster を載せ、`VideoBox.poster` はそのストア index を指す（`ImageBox.store` と同型）。
- 取得失敗・非画像・poster 無しは `None`（`<img>` の実体なし時と同じ寛容扱い）。

### 3.3 `Frame` への矩形出力（`crates/engine`）

- `Frame` に **`videos: Vec<VideoArea>`** を追加する（`links: Vec<LinkArea>` と同型）。`VideoArea` ＝ 矩形〔ページ座標・物理 px〕＋再生元 src〔絶対 URL〕＋poster〔絶対 URL の `Option`〕。
- **`collect_videos(doc, tree)`** を `collect_links` と同じ要領で作る: `tree.videos` を走査し、各 video 要素の arena index から src を引く（`<video src>` 属性、無ければ最初の `<source src>` 子）。`resolve_href` と同じ基底（最終 URL）で絶対化する。poster も同様に絶対化する。
- **scale 適用**: `render` 内で `scale != 1` のとき `links` と同じ位置で `scale_rect` を `videos` にも適用する（矩形はページ座標・物理 px が正準——[`01 §8`](../architecture/01_engine_pipeline.md)）。
- **リンク内動画のリンク領域**: `<a><video></a>` は `<a><img></a>`（[`01 §4`](../architecture/01_engine_pipeline.md)）と同じく `Frame.links` にも矩形を持つ。`collect_links` に `tree.videos` の走査を足す（VideoBox.link が Some のものを href 絶対化）。動画サーフェスが重なっても、poster/プレースホルダ上のクリックを shell がヒットテストで遷移に使える。
- エンジンは**純粋計算のまま**（Net/FontProvider を借りる以外の OS 依存を増やさない）。`videos` はデータであってサーフェスではない。

## 4. プレースホルダ描画 [2026-7-21-video-overlay]

再生バックエンド未選定（§6）でも「そこに動画がある」ことを**全ページ RGBA に焼く**ことで、ホストで視覚検証でき（`render_fixture` の PNG）、再生前の見た目も成立させる:

- **ディスプレイリスト生成（`crates/paint` の `build_display_list`）を拡張**し、`tree.videos` の各矩形に対し ①暗色の矩形塗り（`DisplayItem::Rect`・既存プリミティブ）で箱を塗り、②poster ストアがあれば `DisplayItem::Image`（既存・最近傍 scale blit）で poster を箱に敷き、③中央に小さな再生マーカーを置く。**新規ディスプレイリストプリミティブは追加しない**（既存の `Rect`/`Image` で足りる）。**マーカーは矩形近似**（`DisplayItem::Rect` は軸並行矩形塗りのみ——三角形▶は描けないため、中央に明色の小箱を置く矩形状の意匠にする）。三角形の再生記号が要る場合は将来のプリミティブ拡張として割り切る（本 closure は矩形近似）。
- 描画順は既存規約（背景→ボーダー→画像→テキスト）に**video を画像相当の層**として差し込む（テキストの下）。
- **再生時の合成との関係**: 再生バックエンドが載った段階では、このプレースホルダの上に**プラットフォームのネイティブ動画サーフェスが別レイヤで重なる**（Android=SurfaceView の z-order、ホスト=後日選定のオーバーレイ）。エンジンの RGBA はプレースホルダを焼くだけで、α 合成はしない（現行 blit は α 破棄の単純上書き——[`02 §1`](../architecture/02_hal_contract.md)）。**この割り切りにより paint に α 合成経路を新設せずに済む**。
- **src 無し `<video>` の非対称（意図的）**: paint は `tree.videos` の**全**矩形にプレースホルダを焼くが、`Frame.videos`（オーバーレイ先）は src 解決可能なものだけを載せる（§3.3 の寛容除外）。ゆえに src も `<source>` も持たない `<video>`（JS で後から src を差す modern site 等——本ブラウザは JS 非対応）は**プレースホルダ箱は出るが `Frame.videos` に対応領域が無い**。これは**意図的**——再生対象（src）が無い箱に重ねるサーフェスは存在しないため、視覚的な空箱として残すのが正しい（プレースホルダ＝ページの見た目、`Frame.videos`＝オーバーレイ先、で関心が別）。

## 5. スクロール追従と合成レイヤ [2026-7-21-video-overlay]

🔗依存: shell 層（`Frame.videos` を読む・サーフェス配置）

再生バックエンドが載った将来、**動画サーフェスをスクロールに追従させる**のは shell の責務。追従は既に確立した一次変換 1 本で足りる:

- **画面 Y = ツールバー高 + 矩形のページ Y − スクロール量**。これはリンクのヒットテスト（画面→ページ座標）`ページ Y = カーソル Y − ツールバー高 + スクロール量` の**完全な逆変換**であり、shell-host の redraw（現 Frame をスクロール量でスライス blit する箇所）と同一座標系。
- **shell の追従経路**: shell は `Frame.videos`（ページ座標）を保持し、redraw／スクロールのたびに上式で各動画の**画面矩形を再計算**し、プラットフォームの動画サーフェスをその位置・サイズへ移動する（Android=`SurfaceView`/`TextureView` のレイアウト更新、ホスト=選定バックエンドのオーバーレイ矩形更新）。**ページ Frame（RGBA）と動画サーフェスは別レイヤ**で、OS の合成器が重ねる。
- **ビューポート外のクリップ**: 画面矩形がツールバー帯やウィンドウ外にかかる場合、shell はサーフェスを隠す/クリップする（スクロールで画面外に出た動画を止める/隠すのは shell 判断）。
- **a-② の Frame/scroll モデルとの整合**: a-②（[`roadmap/10`](10_async_fetch.md)）で確立したとおり、**スクロールは UI スレッド側で現 Frame をスライス再 blit するだけ**（worker 往復・再 render 無し）。動画サーフェスの位置更新も同じ UI スレッドの redraw に相乗りする（worker に依頼を出さない）。ゆえに追従はネット非依存で滑らかに効く。

## 6. 再生バックエンドの選定（次段・未決） [2026-7-21-video-overlay]

**実際に動く動画**は本 closure の範囲外とし、次段へ分離する（§7 の割り切り）。

- **Android**: `MediaPlayer`+`Surface`（[`roadmap/02`](02_android_port.md)）。Java シェル層が `SurfaceView`/`TextureView` を動画矩形に配置し `MediaPlayer` に src を渡す。**設計のみ・実装は実機検証段で**（メモリ・コーデック対応は機種依存＝実測要）。
- **ホスト**: **未決**。純 Rust/vetted 前提（鉄律・[`DEVELOPMENT §1.2`](../DEVELOPMENT.md)）だが、動画復号＋音声同期の純 Rust スタックは巨大で、ホストは開発・検証用途ゆえ優先度が低い。候補調査（プラットフォームメディアフレームワーク委譲 vs 純 Rust デコーダ）を次段の Blocker として先に計測する（go/no-go は理屈で・規模は実測で——[`DEVELOPMENT §5.2`](../DEVELOPMENT.md)）。**本 closure ではプレースホルダ表示に留める**。

## 7. スコープの割り切り（target / current 二段） [2026-7-21-video-overlay]

skew を rollback でなく target/current の二段明示で透明化する（[`DEVELOPMENT §1.2`](../DEVELOPMENT.md)）。

- **target（最終像）**: `<video>` の矩形にプラットフォームのネイティブ動画が再生され、スクロールに追従し、タッチ/クリックで play/pause できる。**タップ play/pause（§9）・タップ unmute（§10）ともに Android 実装済・device 検証済（2026-07-22・KYV43）**。残る target はホスト再生（§6）。
- **current（本 closure で到達する所）**:
  - エンジンが `<video>` を置換インライン矩形として箱化し、`Frame.videos`（矩形＋src＋poster）を出力する（§3）。
  - poster/プレースホルダを全ページ RGBA に焼き、ホストで視覚検証できる（§4）。
  - スクロール追従・サーフェス配置は**設計として確定**し（§5）、実装は再生バックエンド選定（§6）と同じ次段へ分ける。
  - **「動く動画」は再生バックエンド選定（ホスト）／実機（Android=MediaPlayer）まで残る**。
- 進め方は既存と同一（[`DEVELOPMENT §5`](../DEVELOPMENT.md)）: 本 doc の設計を独立レビュー APPROVE → 実装できる分（§3・§4）を実装 → ホスト検証。再生バックエンドは次段 closure で起票。

## 8. 検証方針 [2026-7-21-video-overlay]

- **ホスト決定的テスト**（`cargo test`）: `<video>`（src 属性・`<source>` 子・poster 有無・width/height 属性有無・既定 300×150・子孫を版面に流さないこと）を含む HTML を `load`→`render` し、`Frame.videos` の件数・矩形・絶対化された src/poster を検証。既存 `cargo test --workspace` を非回帰に保つ。
- **視覚確認**（`cargo run -p shell-host --example render_fixture -- <file://…> out.png [幅] [scale]`）: `<video>` を含む fixture HTML をレンダリングし、PNG にプレースホルダ（poster が敷かれ／無ければ暗色箱＋再生マーカー）が正しい位置・サイズで出ることを Read で視認。scale≠1 での矩形の物理 px 一致も確認。
- **起動スモーク**（`perl -e 'alarm N; exec @ARGV' ./target/debug/shell-host <url>`）: `<video>` を含むページで非 panic（exit 142=SIGALRM 到達）。
- **非回帰**: 既存の `<img>`・リンク・テーブル等の描画が従前どおり（video 追加が既存経路を割らない）。
- **独立レビュー**（reviewer サブエージェント・[`DEVELOPMENT §5.4`](../DEVELOPMENT.md)）: まず**本設計 doc**を APPROVE まで（観点＝§2 の trait 却下判断の妥当性・他 doc 整合・既存実装整合・実装十分性）、実装後に**コード**を APPROVE まで（blocker/Major/Minor＋CONFIRMED/PLAUSIBLE）。
- **残（人間・次段）**: 実機での MediaPlayer 再生・ホスト再生バックエンド選定後の実再生・architecture 昇格 ratify。

## 9. タップ play/pause（target の実装・shell 層のみ・engine 無改変） [2026-7-21-video-tap]

🔗依存: shell 層（`VideoOverlayManager`・`BrowserActivity.onSingleTapUp`／`onLink`・engine `hitLink`）

§7 の target「タッチ/クリックで play/pause」を実装する。第2 closure（§5/§6）に続き **engine crate は無改変**——タップの解決も play/pause 制御も**すべて shell の責務**（§2 の結論の継続）。

### 9.1 方式＝shell ヒット判定（engine 無改変・案 B）

handoff の二択「engine に `VideoArea.link` を付与 / shell でヒット判定」のうち **shell ヒット判定（案 B）**を採る。

| 判断軸 | 案 A（engine に link 付与） | 案 B（shell ヒット判定・採用） |
|---|---|---|
| 「裸動画か link 内動画か」の判別 | engine が `VideoArea.link` を出す | 既存 `hitLink`（engine）が「その点にリンクがあるか」を返すので足りる |
| engine 改変 | **要**（`VideoArea` に href 追加＝データだが面拡張） | **不要**（既存 getter の再利用のみ） |
| video 矩形の保持 | — | shell が既に `VideoInfo`（ページ座標）で保持済み（第2 closure） |

→ **案 B**。link 内動画（`<a><video></a>`）は engine が link 矩形を video 上に載せる（§3.3）ため `hitLink` が href を返す。裸動画は link 矩形が無く href==null。**既存の同型経路だけで判別でき、engine を触らずに済む**（鉄律の継続）。

### 9.2 タップの解決順（link 優先）

`onSingleTapUp(viewX, viewY)`（SurfaceView 相対・非 clickable な TextureView をタッチ透過して届く＝第2 closure で実機確認済）で:

1. `engine.hitLink(viewX, viewY)` を発行（従来どおり非同期）。`EngineThread.hitLink` は engine thread 上で権威 scrollY を足して**ページ座標 `(viewX, viewY + scrollY)`** を作り `NativeEngine.hitLink` を呼ぶ（§5 の逆変換・既存実装）。
2. 結果コールバックを **`onLink(href, pageX, pageY)`** に拡張し、engine thread が**使ったページ座標をエコーバック**する（`onLink(href)` 単独から拡張＝shell 内部契約の変更）。
3. `onLink(href, pageX, pageY)`:
   - `href != null` → **リンク遷移**（従来どおり。link 内動画はここで遷移＝play/pause しない＝**link 優先**）。
   - `href == null` → `videoOverlays.togglePlaybackAt(pageX, pageY)` で video 矩形をヒットテストし、ヒットした overlay の play/pause を**トグル**（裸動画）。ヒット無しは no-op。

**link 優先の根拠**: link 内動画は遷移が第1 closure から確立した意味論。裸動画だけが新規にトグル対象。関心が綺麗に分離し、既存の link 遷移経路（`onLink`）を割らない（非回帰）。

**座標をエコーバックする理由（設計レビュー Minor 回収）**: `onLink` にページ座標を運ばせることで ①タップ座標を `BrowserActivity` の共有フィールドへ退避しない＝**連続タップでの座標取り違えが起きない**（フィールド上書きレース排除）②toggle 再ヒットテストが link 判定と**同一の権威 scrollY**（engine thread 所有）で行われる＝**scrollY 二重出所の不整合を排除**（shell 側 `lastScrollY` の遅延反映に依存しない）。ページ座標で解決するのでスクロール往復・overlay 再構築に頑健（stale 参照を持たない）。**座標系**: Android は touch listener が `surfaceView`（`contentFrame` 内・ツールバー LinearLayout の下）に付き、overlay も `contentFrame` 相対に配置されるため、§5 一般式の「ツールバー高」項は実質 0（`viewY + scrollY` で足りる）。

### 9.3 play/pause トグルの意味論（`VideoOverlayManager`）

- overlay ごとに **`userPaused`**（既定 false）＝ユーザが明示 pause したか。**sticky**（同一ページ表示中は保持。`navigate`/`rerender` の overlay 再構築でリセット）。
- **自動再生条件（`reposition`）を `onScreen && slot 内 && !userPaused` に変更**。`userPaused` の overlay は slot を消費しない（他動画が slot を使える）。**`userPaused` でも onScreen なら `VISIBLE` 静止**（GONE にしない＝poster/最終フレームを残す。現行の「上限超過は VISIBLE 静止」と同型）。
- **`togglePlaybackAt(pageX, pageY)`**: overlay を挿入順に走査し `pageX_v <= pageX < pageX_v + pageW_v && pageY_v <= pageY < pageY_v + pageH_v`（矩形内包・半開区間）で最初にヒットした overlay に対し:
  - **再生中**（`prepared && isPlaying`）→ `pause()`＋`userPaused=true`。
  - **停止中** → `userPaused=false`＋手動再生の優先度付与（`userPlaySeq = ++seq`）→ `reposition` 再評価。
- **同時再生上限下の手動再生優先**: `reposition` を現行の**単一走査**（挿入順に先頭 N 本を start）から **「onScreen 候補を抽出 → `(userPlaySeq desc, index asc)` でソート → 先頭 `MAX_CONCURRENT_PLAYBACK` 本に slot 割当」の構造**へ変更する（順序キー変更＝1 行差分でない・現行の走査ループを割らないよう明示）。手動 play した動画が最優先で slot を得、あぶれた自動再生分は pause（`VISIBLE` 静止）。`userPaused` は候補から除外（slot を消費しない）。
- **非回帰の担保**: 未タップ動画は全て `userPaused=false`・`userPlaySeq=0` ゆえ、順序キーは index 昇順＝**現行「先頭 N 本を再生」と完全一致**。第2 closure で実機検証済の既定挙動は不変（構成上の非回帰）。

### 9.4 意図的割り切り（skew の縮小）

- **ミュート維持**: 手動 play でも `setVolume(0,0)` のまま（音声フォーカス／複数動画の音の競合を避ける）。unmute は §10 で実装（さらなる target）。
- **sticky pause はページ単位**（再構築でリセット）。回転で再生位置が先頭へ戻るのは第2 closure と同じ既知割り切り（[`implement/21`](../../implement/21_video_playback_plan.md) Minor-4）。
- **タップ判定は単一点**（矩形内外）。fling/長押し等のジェスチャとは独立（`onSingleTapUp` のみ）。

### 9.5 検証（device 検証済 2026-07-22・KYV43）

- **ホスト**: engine 無改変ゆえ `cargo test --workspace` 非回帰（新規 Rust test 無し＝Java のみの変更）。`javac` コンパイル・`build_apk.sh` の APK ビルド成功。
- **実機（device 検証済 2026-07-22・KYV43/Android7.1.2）**: 裸動画タップで play↔pause トグル（`MediaPlayer: pause`↔`start`）・link 内動画タップは遷移（`AndroidNet::fetch basic.html`・トグルしない）を screencap／logcat 実証。**残（任意）**＝同時上限下の手動 play 優先・pause の sticky（スクロール往復で自動再開しない）の網羅確認。

## 10. タップ unmute（target の実装・shell 層のみ・engine 無改変） [2026-7-21-video-unmute]

🔗依存: shell 層（`VideoOverlayManager`・§9 タップ play/pause）

§9.4 の割り切り「手動 play でもミュート維持」を解き、**ユーザがタップ再生した動画の音声を鳴らす**。engine 無改変（§9 と同じく shell 層のみ）。

### 10.1 モデル＝単一・一時的な音源

- **音源は同時に 1 本だけ**（`soundOverlay`）。複数動画の音が混ざるのを防ぐ。
- **音声は一時的**: ユーザがタップ再生している動画が**実際に再生中**の間だけ鳴る。**pause・ビューポート外・音声フォーカス喪失・再生エラー（onError）・新ナビゲーション・破棄のいずれでもミュートへ戻し、音声フォーカスを放棄**する。これにより「音付きで見ていた動画がスクロールで画面外→自動でミュート」等が自然に成立し、状態が単純化する（scroll-back での意図せぬ再発音も防ぐ）。
- **自動再生は常にミュート**（`muted` 既定 true）。ブラウザの autoplay 規約（音付き autoplay 不可）とも整合。§9 の同時再生上限内の自動再生は無音のまま。

### 10.2 実装（`VideoOverlayManager`）

- `Overlay.muted`（既定 true）。再生時の音量は `setVolume(muted?0:1, …)`。
- manager: `AudioManager`（`container.getContext().getSystemService(AUDIO_SERVICE)`・null 可）・`OnAudioFocusChangeListener afListener`・`Overlay soundOverlay`・`boolean hasFocus`。
- **`setSound(o)`**（§9.3 の `togglePlaybackAt` **play 分岐**で呼ぶ）: `clearSound()` で旧音源をミュート＋フォーカス放棄 → **`audioManager==null`/`afListener==null` なら拒否扱い**（ミュート維持・音源にしない・Minor-2）。さもなくば **音声フォーカス要求**（レガシー API＝`requestAudioFocus(afListener, STREAM_MUSIC, AUDIOFOCUS_GAIN)`・minSdk19 で有効）。**GRANTED なら** `o.muted=false`・`soundOverlay=o`・`hasFocus=true`・`applyVolume(o)`。**拒否なら** ミュートのまま。
- **`clearSound()`**: `soundOverlay` があれば `muted=true`＋`applyVolume`＋`soundOverlay=null`。`hasFocus` なら `abandonAudioFocus(afListener)`＋`hasFocus=false`。冪等。
- **`pauseIfPlaying(o)`**: 先頭で `if (o == soundOverlay) clearSound()`。→ **どんな理由の pause（scroll 外・同時上限あぶれ・onPause・ユーザ pause）でも音声が止まる**（reposition が音源を pause した瞬間にミュート＋放棄）。
- **`afListener`**: `AUDIOFOCUS_LOSS`/`LOSS_TRANSIENT`/`LOSS_TRANSIENT_CAN_DUCK` で **`soundOverlay != null` を確認**（Minor-3）し、`soundOverlay.userPaused = true`（**durable pause**＝Minor-1：他アプリに譲ったら次 reposition でも無音再開せず止まったまま。ユーザ pause と同格の sticky）→ `pauseIfPlaying(soundOverlay)`（＝`clearSound`＋pause）。フォーカスコールバックは既定でメインスレッド＝UI スレッド不変条件を満たす。
- **`applyVolume(o)`**: player 準備済みなら `setVolume(o.muted?0f:1f, o.muted?0f:1f)`（**2 引数**・Minor-4・ISE ガード）。`startIfReady`／`onPrepared` の start 前にも適用（開始時に正しい音量）。
- **`releaseOverlay(o)`**: 先頭で **`if (o == soundOverlay) clearSound()`**（対象ガード付き・Nit-5＝将来の単一 release 経路で他音源のフォーカスを誤放棄しない）。`clear()`/`setVideos()`（先頭 `clear()`）/`onDestroy` は releaseOverlay 経由でフォーカスを確実に放棄（リーク防止）。

### 10.3 意図的割り切り

- **音源 1 本・一時的**（§10.1）。「複数動画に個別音量」「音付きのまま scroll 追従を跨いで保持」はしない。
- **duck 非対応**（`LOSS_TRANSIENT_CAN_DUCK` も pause 扱い＝単純化）。
- レガシー `requestAudioFocus`（API26 で deprecated だが minSdk/targetSdk=19 で正）。`AudioFocusRequest`（API26+）は使わない。

### 10.4 検証（device 検証済＝音声パス 2026-07-22・KYV43）

- **ホスト/ビルド**: engine 無改変ゆえ `cargo test --workspace` 非回帰。`javac`／APK ビルド成功。
- **実機（device 検証済＝音声パス 2026-07-22・KYV43）**: 手動 play（裸動画の再タップ）で `AudioManager: requestAudioFocus()`（`VideoOverlayManager`）＋`MediaPlayer: setVolume(1.0,1.0)`（0→1）＋`AudioPolicyManager startOutput(stream 3)` を logcat 実証＝**音声パスが no-op でなく完全起動**。自動再生は `setVolume(0,0)` 維持を確認。**残（任意）**＝別動画タップで音源が移る（前の音が止む）・フォーカス喪失/pause/scroll 外で無音化・遷移/破棄でフォーカス漏れ無し、および**実聴**（スピーカー出音は headless で不可）。

## 参考文献

- WHATWG HTML Standard「The video element」（`<video>`/`<source>`/`poster`/`src`・フォールバック内容の意味論の原典）: <https://html.spec.whatwg.org/multipage/media.html#the-video-element>
- CSS「Replaced elements」の既定寸法（intrinsic を持たない置換要素は 300×150 に既定化）: <https://www.w3.org/TR/CSS22/visudet.html#inline-replaced-width>
- Android `MediaPlayer`（プラットフォーム動画再生・Surface 合成）: <https://developer.android.com/reference/android/media/MediaPlayer>
- 既存の同型パターン: `Frame.links`／リンク領域（[`architecture/01 §8`](../architecture/01_engine_pipeline.md)）・置換インライン `<img>`（[`01 §4`](../architecture/01_engine_pipeline.md)）・shell 層 blit の二層区別（[`architecture/02 §1`](../architecture/02_hal_contract.md)）。
