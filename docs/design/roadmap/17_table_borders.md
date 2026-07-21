# テーブル罫線 — border 属性 hint と border-collapse

> **これは何か**: レガシーサイト定番の `<table border="N">`（外周＋全セルの罫線）を presentational hint として描き、さらに `border-collapse: collapse` 指定時にセル境界の**二重罫線を 1 本に**する。現状は UA スタイルに td/th のボーダーが無く、`border` 属性も無視されるため、`<table border=1>` の罫線が一切出ない（レガシーサイトの表がのっぺり）。セル配置は既に隣接（間隔 0）なので、罫線の付与と重複解消に絞る。
> **昇格先**: [`architecture/01 §4 レイアウト`](../architecture/01_engine_pipeline.md)（table の罫線モデル）＋ [`§3 CSS とスタイル解決`](../architecture/01_engine_pipeline.md)（`border-collapse` プロパティ 1 行）。
> **closure**: `table-borders`（新設・[`GLOSSARY`](../GLOSSARY.md) へ追加）。
> **状態**: 設3=実0 設計確定（独立設計レビュー 2R・Major2＋Minor4 回収→APPROVE・2026-07-21・デモ特例 §5.1） · 最終更新: 2026-07-21 · SoT: このdoc（昇格までの一時 SoT。昇格後は architecture/01）

## 1. 現状と課題 [2026-7-21-table-borders]

- **セル罫線が出るのは CSS 明示指定時のみ**: UA シート（`crates/style/src/ua.rs`）は `td,th{padding:1px}` のみでボーダー無し。`<table border="1">` の presentational hint も未実装（`value.rs` の `"border"` は CSS プロパティのパースで、HTML の `border` 属性は読まない）。
- **描画は各 BlockBox が 4 辺を独立に box 内側へ描く**（`crates/paint/src/lib.rs`）。セルは `col_x` で隙間なく隣接するため、CSS でセル罫線を付けると**隣接境界に 2 本**（左セルの右辺＋右セルの左辺）並ぶ＝二重罫線。
- `border-collapse` プロパティは style に存在しない（未パース）。

## 2. スコープ [2026-7-21-table-borders]

**やる**（3 点。いずれも style/layout 内で完結・paint 無改変・engine/hal 無波及）:
1. **`border` 属性 hint**: `<table border="N">`（`N>0`・値なしは `1` 相当）で、table 外周に `N` px・全セルに `1` px の罫線をデフォルト付与する。
2. **`border-collapse` プロパティ**: `collapse | separate` をパースし ComputedStyle に持つ（CSS 準拠でデフォルト `separate`）。値は **table ノードの ComputedStyle から読む**。CSS 上は継承プロパティだが、簡易実装では継承せず table への指定のみ有効とする（`td`/`th` への `border-collapse` 指定は無視——`layout_table` が table の計算値だけを見れば格子全体の方針が決まるため）。
3. **collapse の二重罫線 1 本化**: `collapse` 時にセル境界の重複辺を間引き、1 本にする。

**やらない**（別 backlog）: `border-spacing`（separate の隙間・現状 0 のまま）／`<caption>`・`<colgroup>`/`<col>`／`table-layout:auto`／セル罫線の outset 立体表現（単色 1 本で近似）。

## 3. border 属性 hint の規則 [2026-7-21-table-borders]

HTML rendering 準拠の簡易版。`layout_table` が table ノードの `border` 属性を整数解決し（`attr_len` 系・壊れた値は無視）:

- `border` 属性なし or `0` → 何もしない（現状どおり）。
- `N>0` → 以下を**presentational hint として適用**。**hint は author CSS に負ける**（CSS 2.1）ので、対象の CSS 由来 border が未指定（`border_width` が全 0）のときだけデフォルトを差し込む:
  - **table 外周**: `border_width` が全 0 なら 4 辺 `N` px、`border_color` はグレー（`#808080` 近傍）。
  - **各セル**: `border_width` が全 0 なら 4 辺 `1` px（`N` に依らず 1px＝HTML 規則）、`border_color` はグレー。

「未指定」判定は `border_width == Edges::default()`（全 0）で近似する（`border_color` は幅 0 なら描かれないので判定に使わない）。CSS で `td{border:2px ...}` 等があれば hint は差し込まず CSS を尊重。

**適用タイミング（重要）**: hint（table 外周・セル border）と §4 の collapse 辺間引きは、`layout_table` の**ジオメトリ／インセット計算より前に** table の実効 border（`st.border_width` 相当）とセルの実効 border（`cb`）へ畳み込む。table 側は `content_width`・`content_x`・`border_x` を、セル側は `ccontent_x`／`ccontent_y`／`cell_content_w` とセル `BlockBox` の push を、いずれも border 幅からインセットを引いて確定するため、確定後に `border_width` だけ差し替えると、ボックスがインセットを予約していないのに paint が内側へ N px を描き、外周罫線がセル内容に食い込む。早期に解決すれば `content_x = border_x + N`・`content_width = 親幅 - 2N - …` となり外周がセルの外に正しく出る（内部辺 0 化による 1px シフトはこれとは別問題で、§4 のとおり許容）。

**既知の限界（カスケード origin を追跡しない近似）**:
- `td{border:0}` の明示的 0 指定は幅 0 近似では「未指定」と区別できず、hint が 1px を復活させる（CSS 2.1 では presentational hint は author 宣言に負けるべきだが、幅 0 近似の限界）。
- `td{border-color:red}`（幅未指定）は `border_width` が全 0 のため hint が 1px＋グレーを注入し、赤でなくグレーの罫線になる（純 CSS では幅 0 で不可視ゆえ実害は小さい）。

## 4. border-collapse:collapse の 1 本化規則 [2026-7-21-table-borders]

セル配置（`col_x` 隣接）は変えず、**セルの `border_width` を辺単位で間引く**ことで重複を消す（`BlockBox.border_width` は `Edges` で辺ごとに 0 化可能・paint 無改変）。原則は「**各境界線はちょうど 1 辺だけが描く（both 禁止・欠落禁止）**」。外周の責務は table に実効外周 border があるかで分岐する——`table_has_frame` ＝ hint 適用後 or CSS 由来で table の `border_width` が非 0、と定義する。

**内部境界（隣接セル間）**:
- 縦の内部境界（列 `i` と `i+1` の間）は**左セル（列 `i`）の右辺**が描く。右セルの左辺は 0。
- 横の内部境界（行 `j` と `j+1` の間）は**上セル（行 `j`）の下辺**が描く。下セルの上辺は 0。

**外周境界（table の四辺に接するセルの最外辺）**:
- `table_has_frame` が**真** → 外周は **table の外周 border が描き、外周セルの最外辺は 0**（二重回避）。内部はセルの 1px 罫線、外周は table の `N` px 罫線。
- `table_has_frame` が**偽**（例: `table{border-collapse:collapse} td{border:1px}` で table 自身に枠が無い）→ 外周は **外周セルの最外辺が描く**（table に枠が無いので欠落させない）。

以上をセル 1 個の 4 辺ルールにまとめる（`col`/`colspan`/`row`/`rowspan` は `PlacedCell` の値・`ncols`/`nrows` は既知。rowspan は残行数へクランプ済で最終跨ぎ行 `row+rowspan-1 <= nrows-1`）:

| 辺 | 描くか |
|---|---|
| 右辺 | 最右列（`col+colspan==ncols`）**かつ** `table_has_frame` なら 0、それ以外は描く |
| 下辺 | 最終跨ぎ行（`row+rowspan-1==nrows-1`）**かつ** `table_has_frame` なら 0、それ以外は描く |
| 左辺 | 最左列（`col==0`）**かつ** `table_has_frame` が偽 なら描く、それ以外は 0 |
| 上辺 | 最上行（`row==0`）**かつ** `table_has_frame` が偽 なら描く、それ以外は 0 |

これで内部境界は必ず 1 本、外周境界は table 枠かセル最外辺のどちらか一方だけが描き、外周の欠落も二重も起きない。`separate`（デフォルト）時は間引かず各セルが 4 辺を描く（＝CSS 準拠の現状挙動・二重罫線のまま）。

描画位置は box 内側インセットのままで、1px 級のズレは許容（列幅は変えない）。

## 5. 検証（ホスト完全検証）[2026-7-21-table-borders]

- **layout 単体テスト**（`crates/layout/src/lib.rs`）:
  - `table_border_attr_adds_cell_borders`: `<table border=1>` の各セル BlockBox に `border_width==1`・table 外周に `N` px が付く（CSS 未指定時）。
  - `css_border_beats_attr_hint`: `td{border:3px}` があれば hint を差し込まず 3px を保つ。
  - `border_collapse_thins_internal_edges`: `<table border=1>`＋collapse で、内部セルは上辺・左辺が 0・右辺下辺のみ／`table_has_frame` 真ゆえ外周セルの最外辺は 0（table 枠が外周を担う）。
  - `css_collapse_no_table_border_keeps_outer_frame`: `table{border-collapse:collapse} td{border:1px}`（table に border 属性・CSS 枠なし＝`table_has_frame` 偽）で、最上行の上・最左列の左・最下行の下・最右列の右が**残る**（外周欠落しない＝Major-1 回帰）。内部辺は 1 本化。
  - `table_border_hint_sits_outside_cells`: `<table border=3>` で table BlockBox の `border_rect` が最左列セルの `x` より `N`(=3) px 外側に始まる（＝セルの content が外周 border 分インセットされ、外周罫線がセル内容に食い込まない＝Major-2 回帰）。
  - `separate_keeps_all_edges`: separate（デフォルト）は 4 辺とも残る。
- **style 単体テスト**: `border-collapse: collapse` が `ComputedStyle.border_collapse==true`・未指定/`separate` で false。
- **render_fixture 視認**: `<table border=1>`（separate・collapse 両方）と `td{border:1px}` の CSS table を PNG 出力して罫線を目視（この端末は screencapture 不可のため PNG を Read で確認）。
- `cargo test --workspace` 全緑を確認。

## 6. 昇格先の予約 [2026-7-21-table-borders]

検証完了後:
- [`architecture/01 §4 レイアウト`](../architecture/01_engine_pipeline.md) に table 罫線モデル（border 属性 hint＋collapse の辺間引き）を数文で吸収。見出しタグに `table-borders` を追加。
- [`§3 CSS とスタイル解決`](../architecture/01_engine_pipeline.md) に `border-collapse`（collapse/separate・デフォルト separate）を対応プロパティとして 1 行追記。
- [`GLOSSARY`](../GLOSSARY.md) に closure `table-borders` を追加。
- [`backlog`](04_backlog.md) の「テーブル拡張」行から `border-collapse` を除去（`<caption>`/`<colgroup>`/`table-layout:auto` は残置）。
- roadmap/17 と README の行を撤去。
