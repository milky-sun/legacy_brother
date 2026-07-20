# 20 動画 — `<video>` プラットフォームオーバーレイ矩形 実装 Plan

> 設計正典: [`roadmap/03_video.md`](../design/roadmap/03_video.md)（設2→本 Plan で実装）。独立設計レビュー APPROVE 前提。
> 対象: `crates/layout`・`crates/engine`・`crates/paint`（hal/hal-host/shell-host は無改変＝鉄律の実証。engine は `<img>`/`Frame.links` の既存経路に相乗り）。
> 本 closure の到達点＝エンジンが `<video>` を置換インライン矩形として箱化し `Frame.videos`（矩形＋src＋poster）を出力・プレースホルダを RGBA に焼く（ホスト視覚検証可能）。**実再生バックエンドは次段**（[`roadmap/03 §6`](../design/roadmap/03_video.md)）。

## 配線（コードアンカー）

### layout（`crates/layout/src/lib.rs`・`inline.rs`）
- **`VideoBox`**（`lib.rs`・`ImageBox` の隣）: `node: usize`（video 要素 arena index＝engine が src/source を引く）・`poster: Option<usize>`（poster 画像ストア index）・`rect: Rect`・`link: Option<usize>`。
- **`LayoutTree.videos: Vec<VideoBox>`** を追加（`images` の隣・`#[derive(Default)]` で空初期化）。
- **`UnitKind::Video { poster: Option<usize>, w: f32, h: f32 }`**（`inline.rs`・`Image` の隣）。
- **既定寸法定数** `DEFAULT_VIDEO_W = 300.0`・`DEFAULT_VIDEO_H = 150.0`（CSS 置換要素の既定寸法。`lib.rs` に一元宣言）。
- **`video_display_size(el) -> (f32,f32)`**（`inline.rs`・`img_display_size` の隣）: width/height 属性（`img_display_size` と同じ正整数パース）→ 両方=そのまま・片方=既定アスペクト 2:1 で補完・無し=既定 300×150。**poster の intrinsic は使わない**（[`roadmap/03 §3.1`](../design/roadmap/03_video.md) の意図的簡略）。
- **`collect_units`（`inline.rs`）に `"video"` アーム**を `"img"` の隣に追加: poster ストア = `ctx.images.get(&id.index()).map(|r| r.store)`、`(w,h)=video_display_size(el)`、`UnitKind::Video{poster,w,h}` を push。**子孫を stack に積まない**＝置換要素（`<source>`/`<track>`/フォールバックは版面に出ない。`"img"` と同じく `_ =>` 降下アームに落とさないことで達成）。
- **`layout_children`（`lib.rs`）**: `<video>` を強制インライン扱いにする（`force_inline = el.name == "img" || el.name == "video"`）。`display:none` は既存分岐で隠れる。
- **`place_lines`（`inline.rs`）**: `Placed` に `video: Option<(Option<usize>, f32)>` を追加。
  - 行 ascent 計算: `max_img_h` を「画像＋動画の表示高の最大」に拡張（動画箱も行高に寄与）。
  - `UnitKind::Video` 処理は `Image` と同型（コンテナ幅クランプ等比・行あふれ flush・`line_w += dw`）。`Placed.video = Some((poster, dh))`。
  - flush_line ループ: `image` チェックの直後に `video` チェックを置き、`tree.videos.push(VideoBox{node: p.style, poster, rect: {x:cx, y:baseline-vh, w:p.w, h:vh}, link: p.link})`・`cx += p.w`・`continue`。

### engine（`crates/engine/src/lib.rs`）
- **`Frame.videos: Vec<VideoArea>`** を追加（`links` の隣）。
- **`VideoArea`**（`LinkArea` の隣・`#[derive(Debug, Clone)]`）: `rect: Rect`・`src: String`（絶対 URL）・`poster: Option<String>`（絶対 URL）。
- **`collect_images`（`lib.rs`）拡張**: DOM 走査の `el.name == "img"` に加え **`el.name == "video"` で `poster` 属性**を同経路で取得・デコード・ストア。ref は video 要素の arena index に張る（`img` と同じ表・`by_url` dedup／予算ガード共用）。data:/javascript: 除外も流用。
- **`collect_videos(doc, tree) -> Vec<VideoArea>`**（`collect_links` の隣）: `tree.videos` を走査し、各 `node` から src を解決（**`find_video_src(dom, node_index)`**＝`<video src>` 属性→無ければ最初の子 `<source src>`）、`resolve_href(&base, ..)` で絶対化。poster は `video.poster` 属性を **`find_attr(dom, node, "poster")`** で引き同基底で絶対化（`Option`）。src が解決不能な video は出力に含めない（寛容）。`find_href` は `find_attr` の特化に集約（重複除去）。
- **`collect_links` 拡張**: `tree.images` ループの後に **`tree.videos` ループ**を足す（`<a><video></a>` のリンク領域＝`<a><img></a>` と同型）。※当初 Plan の抜け——実装時の自テストで検出し追加（[`roadmap/03 §3.3`](../design/roadmap/03_video.md)）。
- **`render`（`lib.rs`）**: `let videos = collect_videos(doc, &tree)` を追加し、`scale != 1.0` のとき `links` と同じループで `v.rect = scale_rect(v.rect, scale)`。`Frame{..., videos}` に載せる。

### paint（`crates/paint/src/lib.rs`）
- **`build_display_list`（`lib.rs`）**: `tree.images` ループの隣（画像層＝テキストの前）で `tree.videos` を走査し各 video 矩形へ:
  1. `DisplayItem::Rect{rect, color: 暗色}`（箱塗り。定数 `VIDEO_PLACEHOLDER_BG`＝濃いグレー #222 相当）。
  2. poster があれば `DisplayItem::Image{rect, store}`（既存・箱に敷く）。
  3. 中央に再生マーカー: 既存 `Rect` の組み合わせで小さな明色の印（箱中央に一辺 min(w,h)*0.2 程度の明色矩形）。**新規プリミティブは足さない**。
- **`scale_display_list`（engine 側）は無改変**でよい（video も既存 `Rect`/`Image` 命令として出るため既存 match が拾う）。

## スキーマ（新規型の要点）
- `layout::VideoBox { node, poster: Option<usize>, rect, link }`
- `layout::UnitKind::Video { poster: Option<usize>, w, h }`（内部）
- `engine::VideoArea { rect, src: String, poster: Option<String> }`
- `engine::Frame { …, videos: Vec<VideoArea> }`

## 検証
- **layout 単体**（`crates/layout` テスト・`lay`/`lay_img` に倣った `lay_video` ヘルパ）: `<video>` の箱化（既定 300×150・width/height 属性・片側補完）・子孫（`<source>`/フォールバック text）が runs に出ないこと・poster ストアの有無・行高への寄与・`<a><video></a>` の link 伝播。
- **engine 単体**（`crates/engine` テスト・`BytesNet`/`MockNet`）: `Frame.videos` の件数・矩形・`<video src>` と `<source src>` からの src 絶対化・poster 絶対化・poster の collect_images 取得・scale=2 で矩形 2 倍・`parse_html`（about:）は poster を fetch しない。
- **paint 単体**: `tree.videos` にプレースホルダ 3 要素（箱＋poster＋マーカー）が出て描画順が画像層に入ること・poster 無しでも箱＋マーカーが出ること。
- **非回帰**: `cargo test --workspace`（既存 `<img>`/リンク/テーブル/charset テストを割らない）。
- **視覚**: `cargo run -p shell-host --example render_fixture -- file://<video fixture> out.png [幅] [scale]` の PNG を Read で視認（プレースホルダの位置・サイズ・poster）。
- **起動スモーク**: `perl -e 'alarm 5; exec @ARGV' ./target/debug/shell-host file://<video fixture>`（exit 142＝非 panic）。
- 実装後、独立コードレビューを APPROVE まで（[`DEVELOPMENT §5.4`](../design/DEVELOPMENT.md)）。
