# インラインスタイル — `style` 属性の解釈 [2026-7-18-inline-style]

> 状態: 実3 実装・検証完了 · 最終更新: 2026-07-18 · SoT: このdoc（設計 Round2 APPROVE→実装・ホスト検証完了＝[`implement/16`](../../implement/16_inline_style_plan.md)。純計算のためホスト検証＝完全検証。**残＝architecture 昇格 ratify（人間）**）
> **昇格予約**: 設計確定・実装・検証済で [`architecture/01`](../architecture/01_engine_pipeline.md) §CSS とスタイル解決へ吸収する——「`style` 属性（インラインスタイル）は MVP 対象外（backlog）」を「**`style` 属性を author 由来の最優先スタイルとして適用**（セレクタより上位・`!important` 非対応）」に書き換え。[`backlog`](04_backlog.md) の「style 属性」行を撤去。本 doc を撤去。
> **核心**: `<p style="color:red">` のインラインスタイルは、要素に直付けされた author 宣言で、**あらゆるセレクタ由来スタイルより優先**する（CSS カスケードで inline は最上位 origin 相当）。現状のカスケードは `(origin, 詳細度, 出現順)` の安定ソート（`crates/style/src/lib.rs:compute_element`。UA=0・author=1）なので、**インライン宣言を origin=2 で注入**すれば既存機構がそのまま最優先で解決する。新規プロパティは不要（既存の値適用 `crates/style/src/value.rs:apply_declaration` を再利用）。
> 前提 doc: [`architecture/01 §CSS とスタイル解決`](../architecture/01_engine_pipeline.md)。

## 1. 背景と要求 [2026-7-18-index]

- **課題**: レガシー/簡易サイトは外部 CSS でなく `style="…"` で直接装飾することが多い（`<td style="background-color:#eee">` 等）。現状は無視されるため、色・余白・display 指定が反映されず素の見た目になる。テーブルレイアウト（別 closure）と組み合わさって初めてレガシー表組みが再現できる。
- **要求（最小）**: 要素の `style` 属性を宣言列としてパースし、**セレクタ由来の author スタイルより優先**して適用する。対応プロパティは現行 MVP セット（`color`・`background-color`・`font-size`・`display`・`margin`/`padding`/`border`・`width`）に限る（`apply_declaration` が解釈するもの）。
- **スコープ外（明示）**: `!important`（優先度の別軸——backlog）・`style` 属性内の未対応プロパティ（既存どおり無視）・属性値の CSS エラー回復の完全再現。

## 2. 方式 [2026-7-18-inline-style]

🔗依存: render-pipeline（css パーサ・style カスケード）

**決定: css に宣言ブロック単体パーサを公開し、style の `compute_element` が要素の `style` 属性を origin=2 で注入する。**

- **css**: 既存の内部関数 `crates/css/src/lib.rs:parse_declarations`（宣言ブロックのパーサ・`parse_stylesheet` が使用中）を**公開**する（`pub fn parse_declarations(&str) -> Vec<Declaration>`、または意味名 `parse_inline_style`）。インラインは中括弧無しの `name:value;…` 列なので、この関数がそのまま使える。
- **style**: `compute_element`（`crates/style/src/lib.rs:compute_element`）で、セレクタ由来宣言を集めた後に **`el.attr("style")` があれば `parse_declarations` でパースし、各宣言を `matched` へ key `(2, (0,0,0), order)` で push**（`order` は既存カウンタを継続してインクリメント）する。origin=2 が UA(0)/author(1) の上に来る。詳細度は origin が支配するため `(0,0,0)` でよい。
- **inline 宣言どうしの適用順＝ソース左→右を key で保証する**（順序値を全宣言同一にしない）。理由: `style="margin:0;margin-left:5px"` のようなショートハンド→ロングハンド合成では、適用順（後勝ち・`apply_declaration` ループ）が結果を左右する（順序が逆なら `margin:0` が `margin-left:5px` を潰して左 0px の誤り）。各 inline 宣言に増加する `order` を振れば key が一意になり、**安定ソートの副作用に依存せず key 自体でソース順が決まる**（fresh Agent が unstable sort や dedup へ差し替えても壊れない）。
- **借用寿命**: パースした inline 宣言 `Vec<Declaration>` は `compute_element` スコープに束縛し `matched` へ借用させる（sort→適用まで生存・早期 drop しない）。
- **属性値のデコード**: `style` 属性値は HTML tokenizer で文字参照デコード済み（`crates/html/src/tokenizer.rs` の属性値経路）。`parse_declarations` は追加デコードしないため**二重処理は起きない**（`<style>` 要素の rawtext とは別経路）。
- **font-size の 2 パス**: 既存実装は `matched` を 2 度走査（font-size 先行確定→全適用）。inline 宣言も `matched` に入るため、`style="font-size:..."` も em 基準解決に正しく乗る（追加処理不要）。
- **無改変**: dom（`style` 属性は既に汎用属性として保持・`el.attr("style")`）・layout・paint・値適用は無改変。変更は css の可視性 1 箇所＋style の注入数行のみ。

```mermaid
flowchart LR
    S["セレクタ由来宣言 (origin 0/1)"] --> M["matched"]
    I["el.style 属性 → parse_declarations (origin 2)"] --> M
    M --> SORT["(origin, 詳細度, order) でソート（key が順序を確定）"]
    SORT --> AP["font-size 2パス→ apply_declaration"]
```

## 3. 意図的逸脱と backlog 予約 [2026-7-18-inline-style]

- **`!important` 非対応**: origin/詳細度と直交する優先度軸で、現カスケードに無い。稀なので **backlog 起票**（「CSS `!important` の優先度」）。`parse_declarations` は `!important` を剥がして通常宣言化する（`crates/css/src/lib.rs`）ため、inline 側の `!important` は無視され、**author セレクタ側の `!important` も通常宣言に落ちて inline(origin=2) に劣後する**（本来 CSS では author-important が inline に勝つ）。`!important` 軸を持たないモデルとしては一貫だが、この二重の逸脱を明示する。
- **未対応プロパティ**: `style` 内の MVP 外プロパティ（`position` 等）は従来どおり無視（別 closure「CSS 拡張」）。

## 4. 検証方針 [2026-7-18-index]

ホスト決定的:

- **単体（style crate）**: `<p style="color:red">` が selector 由来の `p{color:blue}` を上書き（inline 優先）・`style="display:none"` が要素を消す・`style="font-size:200%"` が em 基準で効く・複数宣言（`color:red;background-color:#eee`）・未対応プロパティ無視・`style` 無し要素は不変。**順序依存（M1）**: 同一プロパティ二重指定 `style="color:red;color:blue"` は後者(blue)勝ち・ショートハンド→ロングハンド `style="margin:0;margin-left:5px"` は左 5px（ソース順が保たれる）。
- **単体（css crate）**: `parse_declarations` 公開 API が `name:value;…` を正しく分解（末尾セミコロン有無・空白・空値）。
- **結合/視覚**: `style` 装飾入り HTML を `render_fixture` で描画し反映を確認（回帰: 既存 UTF-8/外部 CSS ページが不変）。

## 参考文献

- CSS 2.1 §6.4 The cascade（origin と inline の優先）: <https://www.w3.org/TR/CSS21/cascade.html>
- CSS Style Attributes（inline style の定義）: <https://www.w3.org/TR/css-style-attr/>
