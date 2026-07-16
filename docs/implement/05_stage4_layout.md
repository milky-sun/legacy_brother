# Stage 4 実装 Plan — レイアウト [2026-7-16-render-pipeline][2026-7-16-cjk-text]

> 状態: 実3 検証済 · 最終更新: 2026-07-16 · SoT: このdoc（契約は [`architecture/01 §レイアウト`](../design/architecture/01_engine_pipeline.md)）
> 検証結果（2026-07-16）: check.sh 全通過——layout 15 テスト（縦積み・Latin/CJK/混在折り返し・br・空白 collapse・nbsp 不可分・リンク anchor・padding/border 座標・width px/%・巨大単語分割・img alt・display:none・背景）
> スコープ: roadmap/01 Stage 4 ＝ ブロック整形・インライン整形（空白正規化・Latin/CJK 混在折り返し）・テキスト計測 trait。

## 型と API（アンカー: `crates/layout/src/lib.rs:layout`）

- `TextMeasurer` trait（**計測インタフェース＝paint と共有**の契約実体。layout が定義し paint が fontdue で実装・テストは固定幅フェイク）: `char_advance(c, px, bold)` / `line_metrics(px) -> {ascent, descent}`。
- `layout(&Dom, &[ComputedStyle], viewport_width, &mut dyn TextMeasurer) -> LayoutTree`。
- `LayoutTree { blocks: Vec<BlockBox>, runs: Vec<TextRun>, height }`。`BlockBox`＝border 矩形＋背景色＋ボーダー（paint の入力）。`TextRun`＝配置済みテキスト（位置・baseline・サイズ・bold・色・占有矩形・**最近傍 `<a>` の arena index**——href 解決は engine の責務）。

## アルゴリズム

- **ブロック整形**: 縦積み。margin/border/padding のボックスモデル。width＝Auto（container から差引・`.max(0.0)` で負を遮断）/Px/Percent。**マージン相殺は非対応**（意図的簡略）。子は「連続する inline レベル（Text＋display:inline 要素）のグループ」と「block レベル」に分割し、グループごとにインライン整形。
- **インライン整形**: サブツリーを（テキスト・スタイル・リンク祖先）の平坦列に flatten →**空白正規化**（連続空白/改行/タブ→1 空白・行頭行末は落とす。U+00A0 は不可分）→ **折り返し単位**に分割（Latin＝空白区切りの単語・**CJK＝1 文字ずつ**。判定はコードポイント範囲: CJK 統合漢字・かな・CJK 記号・全角形）→ 行詰め。行高＝`font-size × 1.2` の行内最大値、baseline＝行内最大 ascent。**行幅超過の巨大単語は文字単位で強制分割**（無限ループ防止）。`<br>`＝強制改行。`<img>`＝alt をインライン化・無ければ 0×0（契約）。
- **display:none はサブツリーごとスキップ**（head/style/script が消える経路）。
- **再帰深さ上限 256**（敵対的入れ子でのスタックオーバーフロー予防。超過分は無視）。

## テスト（固定幅フェイク計測器: ASCII=0.5em・CJK=1.0em）

ブロック縦積み＋マージン / Latin 単語折返し / CJK 文字折返し / 混在 / br / 空白 collapse / display:none / リンク run の anchor index / padding・border の座標反映 / width px・% / 巨大単語の強制分割 / img alt / 背景 BlockBox / 全体 height。

## 検証

`bash tools/check.sh` 全通過。通過で Stage 4 完了。
