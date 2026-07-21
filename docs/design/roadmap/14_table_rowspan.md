# テーブル rowspan — 複数行にまたがるセル [2026-7-21-table-rowspan]

> 状態: 設計中（backlog「テーブル拡張」の rowspan を起票）· 最終更新: 2026-07-21 · SoT: このdoc
> **昇格予約**: 実装・ホスト検証済で [`architecture/01 §レイアウト`](../architecture/01_engine_pipeline.md)（table の記述に rowspan を追記・「rowspan…は非対応」を除去）へ吸収し、[`backlog`](04_backlog.md)「テーブル拡張」から rowspan を外す。本 doc を撤去。
> **前提**: [`architecture/01 §レイアウト`](../architecture/01_engine_pipeline.md)（table 格子・fixed 風列幅・colspan＝closure `table-layout`）。実装は `crates/layout/src/lib.rs` の `layout_table`／`collect_cells`／`compute_col_widths`。engine/paint 無改変。
> **核心**: レガシー表組みは `rowspan`（縦結合）も多用する。現状は無視され、下の行のセルが**間違った列にずれる**（占有を跨がないため）。`layout_table` を**グリッド占有モデル**へ拡張し、rowspan セルが占める格子を下の行がスキップして正しい列に流れるようにする。行高は上から確定でき、rowspan セルの箱高は跨ぐ行高の和とする。

## 1. 課題 [2026-7-21-table-rowspan]

🔗依存: render-pipeline（`layout_table`・`BlockBox`・列幅）

現 `layout_table` は各行を独立に左詰めで置き、`colspan` のみ加味する。`rowspan`（`<td rowspan=2>`）が上の行にあると、下の行のセルは**その列が空いている前提**で置かれ、本来スキップすべき占有列に入り込む＝レイアウトがずれる。列幅計算（`compute_col_widths`）も同じ占有無視の問題を持つ。

## 2. 方式＝グリッド占有を 1 度計算して列幅・配置で共有 [2026-7-21-table-rowspan]

**決定: 行×列のグリッド割り当て（占有追跡）を `build_grid` に括り出し、`compute_col_widths` と配置ループの両方がそれを使う（占有ロジックの二重化と不整合を排除）。**

### 2.1 セル収集（`collect_cells`）

- 戻りを **`(NodeId, colspan, rowspan)`** に拡張（現 `(NodeId, colspan)`）。`rowspan` は `el.attr("rowspan")` を正整数パース（`filter(>=1)`＋`unwrap_or(1)`＝**0/不正は 1**・colspan と同じ暗黙簡略）＋敵対的巨大値ガード `.min(MAX_TABLE_ROWSPAN)`。**`MAX_TABLE_ROWSPAN` を新設**（例 1000）し、あわせて既存 colspan のリテラル `.min(1000)`（`lib.rs:502`）も同定数へ寄せる（片側だけ定数化しない）。

### 2.2 グリッド割り当て（新 `build_grid`）

`build_grid(row_cells) -> (Vec<PlacedCell>, ncols)`。`PlacedCell { node, row, col, colspan, rowspan }`。

- **占有追跡** `occ: Vec<i32>`（列ごとの「最後に占有される行 index」・init `-1`）。列は必要に応じ push で伸ばす（`MAX_TABLE_COLS` で cap）。**`c >= occ.len()` は未占有（`-1` 相当）**として扱い、参照前に `occ` を伸ばすか while を抜ける（境界 panic 回避）。
- `nrows = rows.len()`（`collect_rows` 既知）。各行 `r` を上から: 列カーソル `c=0`。行のセルを順に:
  1. `c < MAX_TABLE_COLS && c < occ.len() && occ[c] >= r` の間 `c` を進める（上の rowspan が占有中の列をスキップ・cap で無限ループ無し）。
  2. `c >= MAX_TABLE_COLS` なら残りセルを捨てる（寛容）。
  3. **実効 rowspan** `eff_rs = rowspan.min(nrows - r)`（**Major 回収＝行数を超えない**・最終行の rowspan も安全）。セルを `[c, end)`（`end=(c+colspan).min(MAX_TABLE_COLS)`）に `PlacedCell { node, row:r, col:c, colspan:end-c, rowspan:eff_rs }` として push。
  4. `eff_rs>1` なら `occ[col] = r + eff_rs - 1`（`col in [c,end)`・必要なら occ を伸長）で下方占有を記録。`eff_rs==1` は占有更新不要（`occ[col]` は `< r`）。
  5. `c = end`。
- **`ncols` はグリッドで確定**（占有が右へ押し出すため、行の colspan 和の最大では過小になり得る＝`A(rowspan2,colspan2)` の下行が col2 以降に流れる例）。到達した最大列 `end` の最大値を `ncols`（`MAX_TABLE_COLS` cap）とする。
- 以降 §2.3/§2.4 は **`PlacedCell.rowspan`（＝eff_rs・行数内にクランプ済）**のみ使う。

### 2.3 列幅（`compute_col_widths` を grid ベースに）

- 引数を `&[PlacedCell]` と `ncols` に変え、各 `PlacedCell` の `col..col+colspan` に幅ヒントを按分（現ロジックと同じ・占有スキップは grid が解決済み）。列幅の残り均等配分は不変。

### 2.4 配置（行高の上からの確定＋rowspan 箱高）

グリッドを行順に処理し、行高 `row_h[r]` を確定しながら配置する。**内容は最終 y に 1 度だけ置く**（下記のとおり row_top は上から単調確定ゆえ再配置不要）。

- `row_h: Vec<f32>`（長さ `nrows`・init 0）・`row_top[r] = content_y + Σ row_h[0..r]`。
- 各 `PlacedCell` を `row` 昇順（同 row 内は col 昇順）に:
  - セル幅 `cell_bw = Σ col_w[col..col+colspan]`、`x = col_x[col]`、**box の y 原点 = `row_top[row]`**（rowspan セルも start 行 = `row`）、内容 y = `row_top[row] + cb.top + cp.top`（`row_top[row]` は確定済）。`layout_children` で内容を置き `content_h`→`cell_bh` を得る（内容はここで 1 度だけ配置＝最終位置）。BlockBox を予約し **`(block_index, row, rowspan, cell_bh)` を保持**（高さは全行確定後に設定）。
  - **`rowspan==1`**: `row_h[row] = max(row_h[row], cell_bh)`。
  - **`rowspan>1`**: この時点で行高に寄与させない（下記 growth で最終跨ぎ行が吸収）。
- 行 `r` の全セル配置後、**`r` で終わる rowspan**（`row + rowspan - 1 == r`）について: `available = Σ row_h[row..=r]`（当行 `row_h[r]` は rowspan==1 で確定済）。`cell_bh > available` なら **`row_h[r] += (cell_bh - available)`**（不足を最終跨ぎ行へ加える＝**追い出し growth**）。複数あれば順に。
- `row_h[r]` 確定 → `row_top[r+1]` 確定（上から単調・既配置セルの y は不変＝§2.5）。
- **全行後の高さ設定パス**: 保持した各 `(block_index, row, rowspan, _)` に対し **box 高 = `Σ row_h[row..=row+rowspan-1]`**（`row+rowspan-1 <= nrows-1`＝§2.2 のクランプで保証・スライス panic 無し）。`rowspan==1` は `= row_h[row]`。**内容は start 行の top に配置済み**（top 寄せ・内容が箱高を超えたら下方 overflow）。

### 2.5 なぜ位置の再配置が不要か

行高は上から確定し（rowspan の growth は**最終跨ぎ行**＝現在処理中の行にのみ加算・それ以前の行高は不変）、`row_top[r]` は単調に確定する。ゆえに各セル内容を配置する時点で自身の start 行 `row_top[start]` は既に最終値＝1 度の `layout_children` で正しい y に置ける（display item の後追い平行移動が要らない）。

## 3. 意図的割り切り [2026-7-21-table-rowspan]

- **不足は最終跨ぎ行へ加算**（CSS の厳密な行分配ではない・単純さ優先）。内容が箱高を超える稀ケースは下方 overflow（clip せず・ぶら下げと同じ寛容）。
- **rowspan 継続列だけの行は行高 0 になり得る**（その行に rowspan==1 セルが無い場合）。rowspan セルの箱が視覚を占めるので実害小（bounded）。
- **`MAX_TABLE_ROWSPAN`**（例 1000）で敵対的巨大 rowspan をガード（colspan と対称）。さらに **実効 rowspan を残行数にクランプ**（`eff_rs = rowspan.min(nrows - row)`＝§2.2）ので、行数超過 rowspan（`<td rowspan=2>` が 1 行表・最終行の rowspan 等の普通の不正 HTML）でも row_h スライスが範囲外にならず panic しない。
- rowspan と colspan の同時（`rowspan=2 colspan=2` の矩形結合）はグリッド占有が自然に扱う（`[c,end)`×`[r,r+rs)`）。

## 4. 検証方針（ホスト完全検証・実機不要） [2026-7-21-table-rowspan]

`crates/layout/src/lib.rs` の `mod tests`（`Fake` 計測器・`lay`）で決定的に:

- **列ずれ防止**: `<tr><td rowspan=2>A</td><td>B</td></tr><tr><td>C</td></tr>` で、C が**列 1**（B の下）に来る（A の下でない）＝C の `rect.x == B の rect.x`。rowspan 無視だと C が列 0 に入る誤り。
- **箱高**: A（rowspan=2）の `border_rect.h == row_h[0]+row_h[1]`（両行の和）。B・C の箱高は各行高。
- **矩形結合**: `rowspan=2 colspan=2` セルが 2×2 格子を占め、隣接セルが正しく流れる。
- **不足 growth**: rowspan セルの内容が跨ぐ行の素の高さ和を超えるとき、最終跨ぎ行が伸びて箱高＝内容高以上になる。
- **ncols 拡張**: `A(rowspan2,colspan2)` の下行に 2 セル → それらが col2/col3 に流れ `ncols>=4`。
- **行数超過 rowspan（Major 回収）**: `<table><tr><td rowspan=2>a</td></tr></table>`（1 行なのに rowspan=2）・最終行の rowspan・巨大 rowspan(=9999) で **panic せず**有限で返る（eff_rs が残行数にクランプ＝箱高は存在する行のみの和）。
- **非回帰**: rowspan 無しの既存テーブルテストが不変（`cargo test -p layout`）・`cargo test --workspace` 全緑。

## 参考文献

- HTML `<td>` の `rowspan`/`colspan`（グリッド占有の意味論）: <https://html.spec.whatwg.org/multipage/tables.html#attr-tdth-rowspan>
- CSS 2.1 §17 テーブル（行高・セル配置）: <https://www.w3.org/TR/CSS21/tables.html>
- 既存の同型: `layout_table`（closure `table-layout`・[`architecture/01 §レイアウト`](../architecture/01_engine_pipeline.md)）。
