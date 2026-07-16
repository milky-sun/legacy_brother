# Stage 3 実装 Plan — CSS サブセット＋スタイル解決 [2026-7-16-render-pipeline]

> 状態: 実3 検証済 · 最終更新: 2026-07-16 · SoT: このdoc（契約は [`architecture/01 §CSS とスタイル解決`](../design/architecture/01_engine_pipeline.md)）
> 検証結果（2026-07-16）: check.sh 全通過——css 9 テスト・style 12 テスト（詳細度・継承・em・UA 既定・shorthand・寛容パース）・no_std 純度 ✔
> スコープ: roadmap/01 Stage 3 ＝ css（トークナイザ/パーサ）＋ style（カスケード・継承・UA 既定シート・計算値）。

## css（アンカー: `crates/css/src/lib.rs:parse_stylesheet`）

- 型: `Stylesheet { rules }` / `Rule { selectors, declarations }` / `Selector { compounds }`（子孫チェーン）/ `Compound { tag, id, classes }`（`*` は tag=None）。
- 詳細度 `(id数, class数, tag数)`。
- **寛容パース**: `/* */` 除去 → `@` 規則は `;` または対応括弧までネスト対応で読み飛ばし → セレクタは `,` 分割。**解釈できないセレクタ（擬似クラス・属性選択子）はそのセレクタだけ捨てる**（宣言ブロックは正しく消費）。`!important` は接尾辞を剥がして通常扱い。壊れた宣言は捨てて継続。
- **`>`（子結合子）は子孫近似**で受ける（過適用は稀で、無視して全落ちするより実サイトの見た目が保たれる——意図的簡略）。

## style（アンカー: `crates/style/src/lib.rs:compute`）

- `compute(&Dom, &[Stylesheet]) -> Vec<ComputedStyle>`（arena index 整列。dom に `NodeId::index()` を追加）。シート順は呼び手（engine）が UA → 文書順で渡す。
- `ComputedStyle`: display（Block/Inline/None）/ color / background / font_size / **bold**（UA シートの h1〜h6・b/strong 用。`font-weight` normal|bold を受ける——契約 §UA シートの「太字」の実装。描画は paint の疑似ボールド）/ margin・padding・border_width（Edges）/ border_color / width（Px|Percent|auto）。
- カスケード: 宣言を（origin: UA=0 < author=1, 詳細度, 出現順）で安定ソートし順に適用。
- 継承: color・font_size・bold は親から初期化。**初期 display は inline**（CSS 仕様どおり。ブロック性は UA シートが与える）。
- 値: 色＝#rgb/#rrggbb/rgb()/named 約 20 色/transparent。長さ＝px・em（font-size は親基準・box 系は自要素基準）・width のみ %。shorthand＝margin/padding 1〜4 値・border（幅と色を抽出）・background（色トークンのみ抽出）。**未知の display 値（flex 等）は block に fallback**（何も出ないより崩れた表示——意図的簡略）。`auto` マージンは 0 扱い（中央寄せ非対応）。
- **UA 既定シート内蔵**: 契約 §CSS の内容（body margin 8px・h1〜h6 段階＋太字＋マージン・p/ul マージン・li 字下げ＝ul padding-left 40px・a #0000EE）＋ `head/style/script/title/meta/link { display: none }`。

## テスト

css: ルール/複合セレクタ/詳細度/コメント/@media ネスト読み飛ばし/!important/擬似クラス捨て。
style: 詳細度勝敗・後勝ち・継承・em 解決・UA 既定（h1 サイズ・a 色・head 非表示）・shorthand 展開・width %・未知 display fallback・author が UA に勝つ。

## 検証

`bash tools/check.sh` 全通過。通過で Stage 3 完了（外部 CSS の fetch 配線は Stage 7 の engine 統合時）。
