# implement/16 — インラインスタイル（`style` 属性）実装記録

> 設計正典: [`architecture/01 §CSS とスタイル解決`](../design/architecture/01_engine_pipeline.md)（closure: inline-style・2026-07-21 昇格済。roadmap/08 は撤去）。
> 本 doc は実装のコードアンカー・配線・検証記録（[`DEVELOPMENT §2.1`](../design/DEVELOPMENT.md) routing）。

## 到達点

`style` 属性のインラインスタイルを、あらゆるセレクタ由来スタイルより優先（origin=2）してカスケードに
注入。既存の値適用機構をそのまま再利用（新規プロパティなし）。ホスト検証・視覚確認まで完了。純計算
（style/css は no_std）でホスト検証＝完全検証。残＝architecture 昇格 ratify（人間）。

## 実装（コードアンカー）

- **css**: `crates/css/src/lib.rs:parse_declarations` を `pub` 化（宣言ブロック `name:value;…` の
  単体パーサ。`parse_stylesheet` と共用）。
- **style**: `crates/style/src/lib.rs:compute_element`——`el.attr("style")` を `css::parse_declarations`
  でパースし、各宣言を `matched` へ key `(2, (0,0,0), order)` で push（`order` は既存カウンタを継続
  インクリメント）。origin=2 が UA(0)/author(1) に優先。inline 群内は order でソース順を保証（安定
  ソート副作用に非依存）。パース Vec は関数スコープに束縛（借用寿命）。
- **無改変**: dom（`style` は汎用属性）・layout・paint・`value::apply_declaration`・font-size 2 パス。

## 意図的逸脱（architecture/01 §CSS とスタイル解決・旧 roadmap/08 §3）

- `!important` 非対応（`parse_declarations` が剥離）。inline 側も author セレクタ側の `!important` も
  通常宣言に落ち、author-important は inline に劣後する（`!important` 軸を持たないモデル）。backlog 予約。
- `style` 内の MVP 外プロパティ（`position` 等）は従来どおり無視。

## 検証記録（ホスト決定的）

- **style 単体 7 件**（`cargo test -p style`・計 19 green）: inline がセレクタ/UA に優先・
  `display:none`・`font-size:150%`（親 20px→30px）・同一プロパティ後勝ち（`color:red;color:blue`→blue）・
  ショートハンド→ロングハンド順（`margin:0;margin-left:5px`→左 5px）・未対応プロパティ無視・style 無し不変。
- **css 9 green**（`parse_declarations` 公開後も既存挙動不変）。
- **全ワークスペース green**・回帰なし。
- **視覚検証**: `render_fixture` で style 装飾ページを描画し、H1 navy（inline）・段落 gray（selector）・
  inline 段落の red 文字/silver 背景/padding・margin-left インデント・`display:none` 非表示を PNG 確認。
