# Stage 5 実装 Plan — 描画（ディスプレイリスト→RGBA） [2026-7-16-render-pipeline][2026-7-16-cjk-text]

> 状態: 実3 検証済 · 最終更新: 2026-07-16 · SoT: このdoc（契約は [`architecture/01 §描画`](../design/architecture/01_engine_pipeline.md)・[`§テキストとフォント`](../design/architecture/01_engine_pipeline.md)）
> 検証結果（2026-07-16）: check.sh 全通過——paint 5 テスト（display list 順・矩形/ボーダー・**CJK グリフ実描画（豆腐でない）**・truncated・計測/キャッシュ）。**fontdue 込みのベアメタルビルド成功＝no_std 対応の機械検証**
> スコープ: roadmap/01 Stage 5 ＝ display list 生成・RGBA ラスタライズ・fontdue 統合・グリフキャッシュ・高さ上限ガード。

## 構成（アンカー: `crates/paint/src/lib.rs`）

- `fontdue = { default-features = false, features = ["hashbrown"] }`（no_std 契約。simd は armv7 移植を考え無効）。
- `DisplayItem` ＝ `Rect{rect,color}` / `Text{text,x,baseline,size,bold,color}`（所有データ・lifetime なし）。`build_display_list(&LayoutTree)` が BlockBox（背景→4 ボーダー矩形）→ TextRun の順に構築（背景が先＝下）。
- `FontCtx::new(font_bytes)` — fontdue Font＋**グリフキャッシュ**（キー＝(char, サイズ×4 量子化, bold)。BTreeMap＝no_std）。**layout::TextMeasurer を実装**（計測と描画で同一メトリクス——契約の計測インタフェース共有）。nbsp は空白の advance に写像。
- `rasterize(&DisplayList, width, content_height, &mut FontCtx) -> (Vec<u8> RGBA, height, truncated)` — 高さ `MAX_PAGE_HEIGHT_PX=8192` でクランプ・truncated フラグ（契約）。白背景。グリフはカバレッジ α ブレンド。**bold は 1px 右へ二重描画**（疑似ボールド——UA シート「太字」の描画実体。1 書体運用のため）。グリフ配置＝`x+xmin`・`baseline−(height+ymin)`（fontdue のベースライン基準メトリクス）。

## テスト

display list の構築順 / 矩形塗り＋クリップ / 実フォント（hal-host と同じ候補パス・無ければ skip）で「あ」を描画し非白ピクセルを確認 / truncated フラグ / advance・ascent が正 / キャッシュヒット。

## 検証

`bash tools/check.sh` 全通過（fontdue 込みで no_std 純度ビルドが通ること＝依存選定の検証を含む）。
