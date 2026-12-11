# implement/38 — ビューポート描画（帯の描画）の実装と検証の記録

> 状態: 実3 検証済（host 2026-12-05・実機 KYV43 2026-12-12） · 最終更新: 2026-12-12 · SoT: 契約は [`architecture/01 §6・§8`](../design/architecture/01_engine_pipeline.md)、JNI の受け渡しは [`roadmap/02`](../design/roadmap/02_android_port.md)。本 doc は課題・段取り・as-built・検証の記録。
> **これは何か**: closure **`viewport-render`**（T-12）。全ページを高さ上限 8,192px の 1 枚の RGBA に描いていたのをやめ、レイアウトとディスプレイリストまでを全ページで持ち、スクロール位置のまわりの帯だけをラスタライズする。設計 doc の roadmap/26 は 2026-12-12 に architecture/01 へ昇格して撤去した（撤去前の全文は commit `8272be1` の `docs/design/roadmap/26_viewport_render.md`）。

## 1. 課題（2026-12-05 に実コードで裏取り）

- **長いページが切れる**: `paint::MAX_PAGE_HEIGHT_PX = 8192` を超える分は描かれず、`Frame::truncated` で伝えるだけだった。CSS 幅 360・倍率 2 の Android では CSS で 4,096px（ニュース記事 1 本でも超える）で切れる。
- **Android のメモリ**: 全ページの RGBA を 3 か所に持っていた（Rust の `Frame::pixels`・Java の direct `ByteBuffer`・`Bitmap`）。幅 720px・高さ 8,192px で 1 か所 23.6MB、合わせて約 71MB。
- **再描画の無駄**: 画像を 1 枚取得するたびに、見えていない部分も含めて全ページを描き直していた。

## 2. 目標と非目標

- 目標: ①ページの高さで画素バッファが増えない ②8,192px の切り詰めをなくす（レイアウトの高さの上限は別に置く）③今の描画結果と画素単位で同じ ④スクロールは帯の中なら blit だけ。
- 非目標（[`04_backlog`](../design/roadmap/04_backlog.md)「ビューポート単位描画」行に残す）: 取得済み画像の破棄と再取得・スクロール域だけの画像の自動取得・ディスプレイリストの空間索引・JS 時の viewport 詐称。

## 3. 段取りと as-built（2026-12-05）

1. paint: `rasterize_band`・`rasterize_band_into`（呼び手のバッファへ描く）。帯＝全ページの切り出しを 7 通りの帯で確かめるテスト。文字のカリングを狭めるミュータントで失敗することを確かめた。
2. engine: `Page`・`layout_page`・`paint_band`・`paint_band_into`・`MAX_LAYOUT_HEIGHT_PX`。`render` は合成になり、reftest の一致は 122 のまま。18,000px のページの末尾の帯のテスト。
3. shellmin: `band_around`・`band_covers`（`BAND_SCREENS = 3`）。
4. shell-host: worker は `Page` を UI へ送り、UI が自分の Engine で帯を描く。最初は worker に帯を頼む形にしたが、独立レビューで「worker が取得で塞がっている間はスクロールが白くなる」（major）と「古い位置の帯が良い帯を上書きする」（minor）を指摘され、`Page` に画像の写しを持たせて UI が描く形に替えた（依頼・番号・ラッチが要らなくなった）。教訓は [`DEVELOPMENT §4.1`](../design/DEVELOPMENT.md) の 9。
5. hal-android: `Session` は `Page` を持つ（Android は engine thread が 1 本で、スクロールももともと取得の後ろに並ぶので形は変えていない）。JNI は `framePixels` を外して `bandHeight`・`bandCovers`・`paintBand`（direct ByteBuffer へ直接描く）を足した。`EngineThread` は blit の前に帯を確かめて描き直す（surfaceLock の外）。

独立レビュー（2026-12-05）: blocker 0・major 1・minor 2 を回収（上の 4）。残した nit: ①Android で回転の瞬間に古い画面の高さで帯を描くことがある（直後の rerender で直る・実機の回転では見えなかった）②文字のカリングは「baseline の上 2×size・下 1×size」を仮定する。

## 4. 検証

### 4.1 host（2026-12-05）

帯＝全ページの切り出し（性質テスト）・18,000px のページの末尾の帯・`tools/check.sh`・reftest 122（`tools/conformance.sh`）・APK のビルドが通過。

### 4.2 実機（KYV43・Android 7.1.2・2026-12-12）

- 接続: ネットワーク ADB（`adb connect <端末の IP>:5555`）。ネットワーク ADB では `adb reverse` が通らなかったので、端末から Mac の LAN の IP の `tools/device_verify_server.py`（0.0.0.0:8099）へ直接繋いだ。ページは `/long`（段落 400 個＋末尾の緑の箱「END」・先頭に `#end` へのアンカー・CSS で 20,000px 超）。
- APK: 新＝HEAD（`620e71d` の時点のコード）。旧＝Android を帯にする直前の commit `9ec7590` を別の worktree で `build_apk.sh`（同じ debug keystore で上書き）。

| # | 観測 | 結果 | 根拠 |
|---|---|---|---|
| ① | 末尾までスクロールできる | ✅ | 段落 400 の下に緑の「END」。途中（段落 95〜103・127〜135・257〜265・386〜394）にも白い帯なし。旧 APK はタイトルが「Long Page（一部のみ表示）」＝8,192px で切れる |
| ② | 速いスクロールで帯の描き直しの白い帯・引っかかりが悪化しない | ✅（判別力に限界） | 上向きのフリング 6 回の直後と 1 秒後で白い未描画域なし・画面は同一。screencap に約 0.3 秒かかるので、一瞬だけの乱れは捉えられない |
| ③ | 先頭の「末尾へ」で末尾へ飛ぶ | ✅ | `onLink anchorY=61858`（8,192px を大きく超える位置）→「END」が出る |
| ④ | メモリ（`dumpsys meminfo`・`/long` を表示中） | ✅ 減った | 下表 |
| ⑤ | 回転して戻しても崩れない | ✅ | 横向き・横向きでスクロール・縦に戻す、の 3 枚とも正しい縦横比で描かれた |

| APK | TOTAL PSS | Java Heap | Native Heap | Graphics |
|---|---|---|---|---|
| 旧（`9ec7590`・全ページ 1 枚） | 484,874 KB | 71,676 KB | 373,864 KB | 21,664 KB |
| 新（帯） | 416,038 KB | 37,276 KB | 339,092 KB | 21,128 KB |

- 新は約 69MB（14%）減った。減ったのは主に Java Heap（全ページの `Bitmap` と `ByteBuffer`）。
- **残りの Native Heap 約 339MB は帯と無関係**: 小さなページ（`/second`）でも 338,848 KB。`fontdue::Font::from_bytes` が NotoSansCJK（65,535 グリフ・18.7MB）の全グリフの輪郭を前もって展開するため（host の 64bit で同じフォントを読むだけで最大 RSS 462MB）。→ [`docs/Task.md`](../Task.md) T-29。
- 読み違いの記録: 最初の観測では ③ を「失敗」としたが、縮小した画面写真（`sips -Z 540`＝倍率 1/3.56）の座標を 2 倍で読み、タップがリンクの上に落ちていたためだった。`onLink` に一時的なログを入れて `tap view=54,28`（リンクより上）を見て分かった。正しい座標で通った（一時的なログは外した）。
- shell-host は、画面収録の権限が無いので目視の代わりに自動操作（`LB_AUTOSHOT`）で撮って確かめた（2026-12-12・T-30）。末尾・速いスクロール・「末尾へ」・読込中のスクロールの 4 項目が通り、帯の描き直しを止めた版では白くなる（負の対照）。手順と数値は [`docs/Task.md`](../Task.md) T-30。
