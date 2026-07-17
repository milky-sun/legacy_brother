# テーブルレイアウト — `<table>` の格子配置 [2026-7-18-table-layout]

> 状態: 実3 実装・検証完了 · 最終更新: 2026-07-18 · SoT: このdoc（独立レビュー: Blocker=parse_hex panic・Major=colspan 列爆発を回収→APPROVE。実装・ホスト検証完了＝[`implement/17`](../../implement/17_table_layout_plan.md)。純計算のためホスト検証＝完全検証。**残＝architecture 昇格 ratify（人間）**）
> **昇格予約**: 設計確定・実装・検証済で [`architecture/01`](../architecture/01_engine_pipeline.md) §レイアウトへ吸収する——「テーブルレイアウト」節を追加（格子モデル・列幅アルゴリズム・MVP 逸脱）。[`backlog`](04_backlog.md) の「テーブルレイアウト」行を撤去。本 doc を撤去。
> **核心**: レガシー日本語サイトは `<table>` を**レイアウトの主構造**（段組み・整形）に使う。現状 table/tr/td は普通のブロックとして縦積みされ、格子にならない。layout に **`layout_table`** を追加し、行（`<tr>`）×列（`<td>`/`<th>`）の格子として配置する。**列幅は fixed 風**（明示幅を尊重し残りを均等配分）、各セルはブロック整形コンテキスト、行高＝セル最大高。既存の `BlockBox`/`layout_children` を再利用し、engine/paint は無改変。
> 前提 doc: [`architecture/01 §レイアウト`](../architecture/01_engine_pipeline.md)（ブロック/インライン整形・ボックスモデル）。

## 1. 背景と要求 [2026-7-18-index]

- **課題**: レガシーサイトは CSS グリッド/flex 以前の世代で、段組み・フォーム整列・カード配置を `<table>` で作る。table を格子に配置できないと、セルが全て縦一列に潰れてレイアウトが崩壊する。[`inline-style`](08_inline_style.md)（`<td style=…>`）・[`charset-decode`](07_charset.md)（SJIS 本文）と組み合わさって初めて当時の表組みが再現できる。
- **要求（最小）**:
  1. `<table>`/`<tr>`/`<td>`/`<th>` を格子配置する。`<thead>`/`<tbody>`/`<tfoot>` は透過的な行グループとして flatten。
  2. **列幅**: 明示幅（CSS `width`——inline 含む・HTML `width` 属性）を尊重し、未指定列に残り幅を均等配分（table-layout: fixed 相当）。セル内容は列幅で折り返す。
  3. **`colspan`** を反映（複数列にまたがるセル。レイアウト table で頻出）。
  4. セルの背景・ボーダー・padding を反映（既存 `BlockBox`＋CSS＋presentational hint `bgcolor`）。行高＝行内セルの最大高で揃える。
- **スコープ外（明示・§4 で backlog 予約）**: `rowspan`（グリッド占有の複雑化——当面 1 行占有として扱う）・`border-collapse`（セル境界の共有——separated 固定）・`<caption>`/`<colgroup>`/`<col>`・`table-layout: auto`（min/max content ベースの列幅）・`cellspacing`/`cellpadding` 属性（既定値で代替）・入れ子 table の最適列幅。

## 2. 配置アルゴリズム [2026-7-18-table-layout]

🔗依存: render-pipeline（layout のブロック/インライン整形・`BlockBox`・`ComputedStyle`）

**決定: `layout_children` が `<table>` を検出したら `layout_table` に委譲する。table は block レベルの箱として親コンテナに縦積みされる（`layout_block` と同じ立ち位置）。**

`layout_table(ctx, tree, table_node, x, y, avail_width, depth) -> next_y` の手順:

1. **行の収集**: table の子を走査し、`<tr>` を行として集める。`<thead>`/`<tbody>`/`<tfoot>` は 1 段だけ潜って中の `<tr>` を拾う（flatten）。それ以外の子は無視（寛容）。
2. **列数の決定**: 各行のセル（`<td>`/`<th>`）を数え、`colspan`（既定 1・`el.attr("colspan")` を parse）を加味した最大列数 `ncols` を取る。
3. **列幅の決定（fixed 風）**:
   - table の内容幅 `table_w` を確定（`st.width`＝Auto なら `avail_width`・Px/Percent はそれ／HTML `width` 属性も presentational hint として補完）。
   - 各列の明示幅を集める: 列 c の幅ヒント＝その列に現れるセルの CSS `width`（inline 含む）または HTML `width` 属性の最初の指定（px は絶対・% は `table_w` 基準）。colspan セルは跨る列へ均等按分。
   - 明示列の合計を `table_w` から引き、**残りを未指定列に均等配分**（負にならないよう floor 0）。全列未指定なら単純に `table_w/ncols`。列幅の最小は 0。
4. **セルの配置**: 各行について、列 0 から順にセルを置く。セル i の x＝それまでの列幅累積、幅＝またがる列幅の合計（colspan）。セルは**ブロック整形**（`layout_children` をセル内容幅で呼ぶ）＋セルの border/padding（既定 padding は UA で `td{padding:1px}` 相当を用意。内部 table ボックスに margin は適用しない——CSS 2.1）。セルの `BlockBox`（背景＝CSS background or `bgcolor` hint・border）を予約。空きセル（列不足の行）はスキップ。
5. **行高の均一化**: 行内の全セル高の最大を行高とし、各セルの `border_rect.h` を行高に伸ばす（背景・ボーダーが行高で揃う）。次行の y は現行 y＋行高。
6. **table の箱**: table 自体の `BlockBox`（背景・ボーダー）を全行を囲う矩形で予約。戻り値＝table 下端＋margin。

```mermaid
flowchart TB
    T["layout_children: 子が table"] --> LT["layout_table"]
    LT --> R["行収集(tr・thead/tbody flatten)"]
    R --> C["列数(colspan 加味)"]
    C --> W["列幅(明示尊重→残り均等)"]
    W --> P["各セルを列 x・列幅で layout_children"]
    P --> H["行高=セル最大高→全セルを行高に伸長"]
    H --> B["table/セルの BlockBox 予約"]
```

## 3. 実装の当たり（アンカーは実装時に確定） [2026-7-18-table-layout]

- **layout の分岐（display:none を尊重）**: `crates/layout/src/lib.rs:layout_children` の element 分岐は `display` で match する（`Display::None => {}` が先頭）。table 検出は **`Display::None` の後・他の分岐より前**に guard `_ if el.name == "table"` を挿す（＝`table{display:none}` は None 分岐で隠れ、それ以外は name で `layout_table` へ委譲）。これで inline グループの flush→table→縦積み継続、という既存の `layout_block` と同じ立ち位置になる。`layout_table` は新規関数で `depth+1` を伝播（`MAX_DEPTH` ガード）。
- **セルは name で構造走査**（display 非依存）: `td`/`th`/`tr`/`thead`/`tbody`/`tfoot` は UA に規則が無く display 初期値=inline（`crates/style/src/value.rs` 初期値・現状テーブルが潰れる原因）。`layout_table` は**要素名で構造を辿る**ため、セルの display 値には依存しない。安全網として UA に `tr,td,th,thead,tbody,tfoot { display: block }` を足し、壊れた table 断片が inline 潰れせず縦積みされるようにする。
- **セルのブロック整形（content_width の二重計算回避）**: セルは `layout_block` に渡さず、`layout_table` が列幅からセルの border/padding を引いた **content 幅で直接 `layout_children` を呼ぶ**（`layout_block` は container_width から content_width を再計算するため列幅解釈が食い違う——だから流用しない）。セルの `BlockBox`（背景・border）は `layout_block` と同じ「先に予約→後で border_rect 確定」パターンで積む。
- **行高の後伸長（背景のみ・内容は上寄せ）**: 各セルの実 border 高を出し、行内最大＝行高。各セル `BlockBox.border_rect.h` を行高へ書き換える（背景・ボーダーが行高で揃う）。セル内容は上寄せのまま（valign 上寄せ＝§4 の割り切り。content 高と行高の差は下方の余白）。
- **presentational hint**: `<td width>`/`<table width>`（px・%）と `<td bgcolor>`/`<tr bgcolor>`/`<table bgcolor>`（色）を table 経路内で `el.attr`（属性名は小文字化保持）から読み、CSS 未指定時のフォールバックにする（レガシー table は属性指定が主流）。CSS（inline style 含む）が優先。
- **UA スタイル**: 上記の `tr,td,th,…{display:block}` に加え、`td,th { padding: 1px }`・`th { font-weight: bold }` を `crates/style/src/ua.rs` へ追加（`th` の中央寄せは MVP では左寄せのまま——§4）。
- **無改変**: `BlockBox`/`TextRun`/`ImageBox`・paint・engine・`ComputedStyle`。table は既存の箱型で表現でき、新しい描画命令・box 型は不要。

## 4. 意図的逸脱と backlog 予約 [2026-7-18-index]

- **`rowspan` 非対応**: セルは 1 行のみ占有（`rowspan` は無視）。複数行にまたがる縦結合は崩れる。グリッド占有モデルの本格化は **backlog 起票**（「table の rowspan」）。
- **`table-layout: auto` 非対応**: 列幅は明示尊重＋均等配分（fixed 風）で、内容量に応じた min/max content ベースの最適配分はしない。長い内容は列幅で折り返す。**backlog 起票**（「table の内容ベース列幅（auto）」）。
- **明示列幅が table 幅と不一致のときの挙動**: 明示合計＞table 幅なら各明示列はその幅を保ち横 overflow する（table 箱は table 幅基準・clamp/再配分しない）。明示合計＜table 幅かつ未指定列ゼロなら右側にデッドスペースが残る（余りを列へ再配分しない）。fixed の割り切り。
- **列数の上限（敵対的 colspan 対策）**: 列数は `MAX_TABLE_COLS`（1024）で頭打ち（`colspan` 合計での列配列メモリ増幅＝低メモリ機 OOM を防ぐ。合計は saturating で 32bit でも安全）。実 table で 1024 列超は非現実的。超過列のセルは切り捨てる。
- **セルの `display:none` 非尊重**: 構造は要素名（td/th）で走査するため、`<td style="display:none">` も 1 列を占有し背景が塗られる（レガシーで稀）。名前走査の堅牢性を優先した割り切り。
- **`border-collapse` 非対応**: separated 固定（セルは各自ボーダー）。隣接ボーダー共有・二重線回避はしない。**backlog 起票**。
- **`<caption>`/`<colgroup>`/`<col>`・`cellspacing`/`cellpadding` 属性**: 未対応（caption は描画しない・col 幅ヒント無視・spacing/padding は UA 既定）。需要が出れば **backlog 起票**。
- **セル寄せ（`align`/`valign`）**: `th` の中央寄せ含め左寄せ・上寄せのまま（テキスト整列は別 closure）。

## 5. 検証方針 [2026-7-18-index]

ホスト決定的（フェイク計測器）＋視覚:

- **単体（layout crate）**: 2×2 table が 4 セルを格子配置（各セルの x/y/w が行列に対応）・列数が行ごとに違っても最大列数で揃う・`colspan=2` のセルが 2 列幅を占有・明示 `width` 列が尊重され残りが均等・行高がセル最大高で揃う・`<tbody>` を挟んでも行が拾える・空 table で panic しない。
- **presentational hint**: `<td width="100">`・`<td bgcolor="#eee">` が反映（CSS 優先も確認）。
- **結合/視覚**: レイアウト table（段組み・セル背景・colspan ヘッダ）の HTML を `render_fixture` で描画し格子・色・折り返しを確認。回帰: 非 table ページが不変。

## 参考文献

- CSS 2.1 §17 Tables（table 整形モデル・行/列/セル・fixed/auto レイアウト）: <https://www.w3.org/TR/CSS21/tables.html>
- HTML Standard §Tables（`colspan`/`rowspan`・presentational 属性）: <https://html.spec.whatwg.org/multipage/tables.html>
