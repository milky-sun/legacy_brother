# implement/17 — テーブルレイアウト実装記録

> 設計正典: [`architecture/01 §レイアウト`](../design/architecture/01_engine_pipeline.md)（closure: table-layout・2026-07-21 昇格済。roadmap/09 は撤去）。
> 本 doc は実装のコードアンカー・配線・検証記録（[`DEVELOPMENT §2.1`](../design/DEVELOPMENT.md) routing）。

## 到達点

`<table>` を行×列の格子として配置。列幅は fixed 風（明示尊重→残り均等）、colspan 対応、セルはブロック
整形、行高＝セル最大高で揃える。CSS（inline 含む）＋presentational hint（`width`/`bgcolor` 属性）で
スタイル。純計算（layout/style は no_std）でホスト検証＝完全検証。残＝architecture 昇格 ratify（人間）。

## 実装（コードアンカー）

- **layout 分岐**: `crates/layout/src/lib.rs:layout_children`——element の display match で `Display::None`
  の後に `_ if is_table`（`el.name=="table"`）を置き、inline グループ flush→`layout_table` へ委譲
  （`table{display:none}` は None 分岐で隠れる）。
- **`layout_table`**（新規・`crates/layout/src/lib.rs`）: table ボックス幾何（layout_block 規約）→
  `collect_rows`（thead/tbody/tfoot flatten）→行ごとに `collect_cells`（td/th・colspan）→`compute_col_widths`
  （fixed 風）→各セルを列 x・列幅で `layout_children`（ブロック整形）→行高でセル BlockBox を伸長→
  table/セル BlockBox。`depth+1` を伝播（MAX_DEPTH ガード）。
- **列幅** `compute_col_widths`: 明示 CSS width（Px/Percent）・width 属性を列へ（colspan は per=w/span で
  按分・first wins）、explicit_total を引いた remaining を未指定列へ均等配分。
- **presentational hint**: `attr_len`（`width` 属性・"140"/"140px"/"50%"・壊れ値 None）・`attr_color`
  （`bgcolor` 属性→`style::parse_color`）。背景は CSS→セル bgcolor→行 bgcolor の順。table width も
  CSS auto 時に width 属性を見る。
- **style**: `crates/style/src/value.rs:parse_color` を公開（`lib.rs` で re-export）。`parse_hex` に
  ASCII ガード（マルチバイト panic 修正）。`crates/style/src/ua.rs` に
  `tr,td,th,thead,tbody,tfoot{display:block}`・`td,th{padding:1px}`・`th{font-weight:bold}`。
- **無改変**: `BlockBox`/`TextRun`/`ImageBox`・paint・engine・`ComputedStyle`。新規描画命令なし。

## 意図的逸脱（architecture/01 §レイアウト・旧 roadmap/09 §4）

- `rowspan` 非対応（1 行占有）・`table-layout:auto`（内容ベース列幅）非対応（fixed 風）・
  `border-collapse` 非対応（separated）・`<caption>`/`<colgroup>`/`<col>`・`cellspacing`/`cellpadding`
  属性非対応（UA 既定）・セル寄せ（`align`/`valign`）は左上寄せ固定。いずれも backlog 予約。

## 検証記録（ホスト決定的）

- **layout 単体 10 件**（`cargo test -p layout`・計 31 green）: 2×2 格子位置・セル箱幅・colspan・明示幅列
  （CSS）・width 属性 hint・bgcolor 属性（セル/行継承・CSS 優先）・tbody flatten・空 table・display:none。
- **style 単体**（`parse_color` 公開・マルチバイト panic 回帰 2 件）。
- **全ワークスペース green**・回帰なし。
- **視覚検証**: `render_fixture` で (1) CSS 駆動テーブル（colspan ヘッダ・width:140px 列・セル背景/境界/
  padding・日本語折り返し・行高そろえ）(2) 属性駆動レガシー表（`width=`/`bgcolor=`/`<br>`）を PNG 確認。

## レビュー

独立レビューで `parse_hex` のマルチバイト panic（`bgcolor="#あ"`）を検出→ASCII ガードで修正・回帰追加。
