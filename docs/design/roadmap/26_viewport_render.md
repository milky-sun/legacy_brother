# ビューポート描画 — 全ページの RGBA をやめ、見えている帯だけを描く [2026-12-5-viewport-render]

> 状態: 実2a（§4 の 1〜4 を実装・host で検証済み。実機の検証〔§5〕が残り・2026-12-05） · 最終更新: 2026-12-05 · SoT: このdoc
> **核心**: 今の描画は「ページ全体を高さ上限 8,192px までの 1 枚の RGBA に描き、shell が窓へ切り出す」（[`architecture/01 §6`](../architecture/01_engine_pipeline.md)）。これを「レイアウトとディスプレイリストまでは全ページで作って持ち、ラスタライズはスクロール位置のまわりの**帯**だけ行う」に変える。長いページが 8,192px で切れなくなり、Android のメモリが画面の大きさで決まるようになる。
> **昇格先予約**: 実装・検証後に [`architecture/01 §6`](../architecture/01_engine_pipeline.md)（描画モデル）・§8 engine API（`render` の分割）と [`architecture/02 §4 Android 実装`](../architecture/02_hal_contract.md)（JNI の帯の受け渡し）へ吸収。closure `viewport-render` を [`GLOSSARY`](../GLOSSARY.md) へ。
> 前提 doc: [`architecture/01 §4・§6・§8・§9`](../architecture/01_engine_pipeline.md)（レイアウト・ディスプレイリスト・遅延画像）・[`roadmap/19 §3`](19_threat_hardening.md)（状態とリソースの分離）・[`04_backlog`](04_backlog.md)「ビューポート単位描画」行。

## 1. 課題（実コード裏取り済） [2026-12-5-viewport-render]

- **長いページが切れる**: `paint::MAX_PAGE_HEIGHT_PX = 8192`。これを超える分は描かれず、`Frame::truncated` で伝えるだけ。CSS 幅 360・倍率 2 の Android では CSS で 4,096px（ニュース記事 1 本でも超える）で切れる。
- **Android のメモリ**: 全ページの RGBA を 3 か所に持つ。Rust の `Frame::pixels`、Java の direct `ByteBuffer`（`EngineThread.refreshBitmap`）、`Bitmap`。幅 720px・高さ 8,192px では 1 か所 23.6MB、合わせて約 71MB。Android 4 世代の端末の heap（48〜128MB）に対して大きすぎる。
- **再描画の無駄**: 画像を 1 枚取得するたびに、見えていない部分も含めて全ページを描き直す。

## 2. 目標と非目標 [2026-12-5-viewport-render]

- 目標: ①ページの高さで画素バッファが増えない（帯の大きさ＝画面の高さの定数倍）②8,192px の切り詰めをなくす（レイアウトの高さの上限は別に置く＝§3.3）③今の描画結果と画素単位で同じ（帯は全ページを描いて切り出したものと一致する）④スクロールは帯の中なら blit だけ。
- 非目標: 取得済み画像の破棄と再取得（画像ストアは全ページ分を持ち続ける。04_backlog の行に残す）・スクロール域だけの画像の自動取得・ディスプレイリストの空間索引（項目数が問題になったら考える）・JS 時の viewport 詐称（roadmap/19 §7）。

## 3. 設計 [2026-12-5-viewport-render]

### 3.1 engine API の分割

- `Engine::layout_page(doc, css_width, scale) -> Page`: スタイル解決・レイアウト・ディスプレイリスト（倍率を掛けた後）まで。`Page` はディスプレイリスト・物理 px の幅と高さ・リンク・動画・未取得画像の領域・**画像ストアの写し**を持ち、**画素を持たない**。今の `Frame` から `pixels` を除き、画像を足したものに当たる。画像ストアは 1 枚ずつ `Arc` に入れてあり（`Document::images: Vec<Arc<RgbaImage>>`）、写しは `Arc` の複製だけで画素は複写しない。
- `Engine::paint_band(&page, y0, h) -> Vec<u8>`: ページ座標 `y0` から高さ `h` の帯を RGBA に描く（`y0 + h` がページの高さを超えた分は白）。**`Page` だけで描ける**（Document を持たないスレッドでも、同じフォントの別の Engine で同じ画素になる）。
- `Engine::render(doc, css_width, scale) -> Frame` は残す（`layout_page` と `paint_band(0, min(高さ, 8192))` の合成）。内部ページの toolbar・reftest・既存のテストはこのまま使う。
- 当たり判定（`Frame::image_at`）は `Page` に移し、`Frame` からは委譲する。両 shell の当たり判定の定義は 1 か所のまま（T-05）。

### 3.2 paint の帯描画

- `paint::rasterize_band(list, width, y0, h, font, images)`: キャンバスに原点のずれ `y0`（整数）を持たせ、各描画命令は座標から `y0` を引いてから丸める。整数のずれは丸めと交換できるので、帯は全ページを描いて切り出したものと画素単位で一致する。帯と交わらない命令（矩形・画像の矩形、文字は baseline と文字の大きさから求めた縦の範囲）は飛ばす。
- 既存の `rasterize` は `rasterize_band(0, 高さ)` にする（実装を 1 本にする）。

### 3.3 高さの上限

- 画素の上限（8,192px）は帯の描画には掛けない。代わりにレイアウトの高さに上限 `MAX_LAYOUT_HEIGHT_PX`（物理 px・目安 1,000,000）を置き、超えたら `Page::truncated` を立てる。f32 の座標の精度（1,000,000 で 0.0625px）と、Android の `int` の scrollY に収まる大きさで決める。DOM の大きさは tokenizer の資源バジェット（roadmap/19 §5.1）で既に抑えてある。

### 3.4 shell の帯の持ち方

- 帯の高さは画面の高さの 3 倍（上下に 1 画面ずつの余白）。スクロール後の見える範囲が帯からはみ出したら、見える範囲を中央にして帯を描き直す。帯の中なら blit だけ。
- shell-host: worker は `Page` を UI へ送るだけ。UI はツールバー用の自分の Engine（同じフォント）で帯を描く。worker は次のナビの取得で塞がることがあり、帯を worker に頼むと、その間は今のページのスクロールが白くなるため（実装レビューの指摘・2026-12-05）。
- Android: JNI に `paintBand(h, y0, height, ByteBuffer)` を足し、Rust が direct ByteBuffer へ**直接**描く（`Frame::pixels` を経由しない＝コピーが 1 つ減る）。`Bitmap` と `ByteBuffer` は帯の大きさで確保する。幅 720px・画面 1,280px なら帯 3,840px で 1 か所 11MB、2 か所で 22MB（今の約 71MB から減る）。
- 画像の取得・再 render のときは `layout_page` をやり直し、今の帯の位置で描き直す（scrollY は保つ＝今の契約どおり）。

## 4. 段取り（closure の中の順） [2026-12-5-viewport-render]

1. paint: `rasterize_band` と、帯＝全ページの切り出しの性質テスト（いくつかの `y0`・端数の座標・画像・文字）。
2. engine: `Page`・`layout_page`・`paint_band`。`render` を合成に置き換え、既存のテストと reftest（`conformance.sh` の css_ok）が変わらないことを確かめる。
3. shell-host: 帯の保持と描き直し。8,192px を超える fixture をスクロールして最後まで描けることを確かめる。
4. hal-android: JNI の `paintBand` と `EngineThread` の帯。実機で長いページの最後まで描けること、`dumpsys meminfo` で前後のメモリを比べる。

## 5. 検証 [2026-12-5-viewport-render]

- host: 帯と全ページの切り出しが一致する（性質テスト）・8,192px を超えるページの帯が白で切れない・`Frame::truncated` の意味（レイアウトの上限）・既存のテストと reftest の下限。
- 実機（KYV43）: 長いページ（CSS で 10,000px 以上）を最後までスクロールできる・スクロールの引っかかり（帯の描き直し）が目に見えて悪化しない・メモリの減り。

## 6. 実装の記録（2026-12-05） [2026-12-5-viewport-render]

- paint: `rasterize_band`・`rasterize_band_into`（呼び手のバッファへ描く）。帯＝全ページの切り出しを 7 通りの帯で確かめるテスト。文字のカリングを狭めるミュータントで失敗することを確かめた。
- engine: `Page`・`layout_page`・`paint_band`・`paint_band_into`・`MAX_LAYOUT_HEIGHT_PX`。`render` は合成になり、reftest の一致は 122 のまま。18,000px のページの末尾の帯のテスト。
- shellmin: `band_around`・`band_covers`（`BAND_SCREENS = 3`）。
- shell-host: worker は `Page` を UI へ送り、UI が自分の Engine で帯を描く。最初は worker に帯を頼む形にしたが、独立レビューで「worker が取得で塞がっている間はスクロールが白くなる」（major）と「古い位置の帯が良い帯を上書きする」（minor）を指摘され、`Page` に画像の写しを持たせて UI が描く形に替えた（依頼・番号・ラッチが要らなくなった）。
- hal-android: `Session` は `Page` を持つ（Android は engine thread が 1 本で、スクロールももともと取得の後ろに並ぶので形は変えていない）。JNI は `framePixels` を外して `bandHeight`・`bandCovers`・`paintBand`（direct ByteBuffer へ直接描く）を足した。`EngineThread` は blit の前に帯を確かめて描き直す（surfaceLock の外）。APK のビルドは通した。
- 残り: 実機（KYV43）で長いページの末尾までのスクロール・帯の描き直しの引っかかり・`dumpsys meminfo` の前後比較。shell-host の目視（窓を開いての長いページのスクロール）。

## 7. 判断 [2026-12-5-viewport-render]

user の裁定が要るものは無い（描画結果は変えず、メモリと切り詰めだけが良くなる変更）。帯の高さ（画面の 3 倍）とレイアウトの高さの上限は、実機の測定で見直す。
