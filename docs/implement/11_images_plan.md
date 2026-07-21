# 画像表示 実装 Plan・検証記録 [2026-7-17-images]

> 状態: 実3（2026-07-21 architecture 昇格済） · 最終更新: 2026-07-21 · SoT: [`architecture/01 §レイアウト/§描画/§engine API`](../design/architecture/01_engine_pipeline.md)（closure `images`・設計は昇格済。本 doc は配線・検証記録）
> 設計レビュー: 独立 Agent 2 観点（契約整合／実装十分性）で指摘反映済み・APPROVE。実装検証は下記（人間 ratify＝実3 昇格が残）。

## 配線（設計 → コード）

| 設計（architecture/01・旧 roadmap/05） | コード |
|---|---|
| デコード（magic 判別＋RGBA8 正規化＋寸法ガード） | `crates/imagedec/src/lib.rs:decode`・`RgbaImage`・`MAX_IMAGE_DIM` |
| 取得ガード（試行 32・総量 64MiB） | `crates/engine/src/lib.rs:MAX_IMAGE_FETCHES`・`MAX_DECODED_IMAGE_BYTES` |
| 画像ストア（Vec＋URL→index＋arena→ImageRef 表） | `crates/engine/src/lib.rs:collect_images`・`Document::images`・`Document::image_refs` |
| ImageRef／ImageBox／Unit 画像 variant | `crates/layout/src/lib.rs:ImageRef`・`ImageBox`、`crates/layout/src/inline.rs:UnitKind` |
| 寸法決定（属性→intrinsic→幅クランプ） | `crates/layout/src/inline.rs:img_display_size`（属性解釈）＋ place_lines 内クランプ |
| ベースライン式（行 ascent=max(text,img)） | `crates/layout/src/inline.rs:place_lines` の flush_line |
| Image 命令・最近傍 blit | `crates/paint/src/lib.rs:DisplayItem::Image`・`draw_image` |
| HiDPI スケール・リンク領域 | `crates/engine/src/lib.rs:scale_display_list`・`collect_links` |

## 検証記録（2026-07-17・実施済み）

| 種別 | 内容 | 結果 |
|---|---|---|
| 単体 | imagedec 4 件（PNG/JPEG 実データ・破損・非対応 GIF）・layout 6 件（ベースライン式・属性等比・幅クランプ・折り返し・リンク伝播・display:block）・engine 3 件（取得/重複排除/表・parse_html 不取得・画像リンク領域）・paint 1 件（命令順・最近傍 blit・範囲外 index 耐性） | 全通過（workspace 計 104 件） |
| 挙動保存 | 既存全テスト（img alt fallback 含む）を無修正ロジックで通過（呼び出し側の引数追加のみ） | 通過 |
| 純度 | check.sh 3 段（imagedec を core 群に追加・thumbv7em ベアメタル 10 クレート） | 通過 |
| 目視 | `tests/images.html` を render_fixture で PNG 化（scale=1/2）: インライン PNG/JPEG・width=96 等比拡大・800px→コンテナ幅縮小・alt fallback・リンク内画像（links=1）・HiDPI | 良好 |
| 実サイト | `https://www.wikipedia.org/` — ロゴ PNG が α 合成込みで描画・CJK リンク豆腐なし | 良好 |

**昇格済（2026-07-21）**: architecture/01 §レイアウト/§描画/§engine API・00 §クレート構成（imagedec）へ吸収済み（roadmap/05 は撤去）。
