# Stage 7 実装 Plan — urlmin・engine 統合・shell-host [2026-7-16-index]

> 状態: 実3 検証済 · 最終更新: 2026-07-17 · SoT: このdoc（契約は [`architecture/01 §URL 解決・§engine API`](../design/architecture/01_engine_pipeline.md)・[`00 §三層構造`](../design/architecture/00_overview.md)）
> 検証結果: urlmin 8・engine 6 テスト通過。描画の目視検証 OK（render_fixture の PNG——basic/japanese・実 https://example.com）。**ウィンドウでの対話操作も人間検証 OK（2026-07-17 user）**——スクロール末尾到達・リンククリック遷移・戻る。HiDPI 対応（CSS px レイアウト×物理 px ラスタライズ）も検証 FB を経て追加済み。総合記録は [`09_mvp_verification.md`](09_mvp_verification.md)
> スコープ: roadmap/01 Stage 7 ＝ urlmin（相対解決）・engine（load/render 二段）・shell-host（winit+softbuffer・ナビゲーション）。

## urlmin（アンカー: `crates/urlmin/src/lib.rs:Url`）

- `Url { scheme, host, port, path, query }`。fragment はパース時に捨てる。file:// は host 空（契約）。
- `parse`（絶対 URL）/ `resolve(base, reference)`（RFC 3986 サブセット: 絶対・`//`・`/`・`?`・相対＋dot-segment 除去。root 超えの `..` はクランプ）/ `Display`。fragment のみの参照は None（クリック無視の契約）。

## engine（アンカー: `crates/engine/src/lib.rs:Engine`）

- `Engine`＝セッションコンテキスト（FontCtx＝Font＋グリフキャッシュをナビ跨ぎ保持——契約）。`ensure_font(&dyn FontProvider)` で遅延構築。
- `load(url, &dyn Net) -> Result<Document, LoadError>`: fetch → Content-Type 分岐（html→パース / text 系→`<pre>` 包み / その他→Err）→ title 抽出（`<title>`・無ければ URL）→ **文書順のシート回収**（`<style>` テキスト・`<link rel=stylesheet>` は基底 URL で解決して fetch・失敗は無視）。
- `parse_html(bytes, base_url) -> Document`: エラーページ・内部ページ（about:）用のパース入口公開（契約）。
- `render(&Document, width) -> Frame { pixels(RGBA), width, height, links, truncated }`: UA＋文書シートで compute → layout（FontCtx が計測器）→ display list → rasterize。links＝run の rect（ページ座標）×href の絶対解決。

## shell-host（アンカー: `crates/shell-host/src/main.rs`）

- winit 0.30（ApplicationHandler）＋ softbuffer。**blit 時に RGBA→0RGB u32 変換**。HiDPI は物理ピクセル直描き（Plan 済みの割り切り）。
- ツールバー（高さ 28px）＝paint の DisplayList を直接使い自前描画（アドレスバー文字列）。
- 入力: 印字 ASCII→アドレスバー / Enter→遷移（scheme 無しは https:// 補完）/ Backspace / ホイール・PageUp/Down・↑↓→スクロール / Cmd(Ctrl)+R リロード / Cmd+[ ]・Alt+←→ 戻る/進む / クリック→リンクヒットテスト（スクロールオフセット加味——ページ座標契約）。
- **履歴スタックは Document を保持**（戻る/進む・リサイズで再フェッチしない——契約）。エラーページは履歴に積まない。
- 取得はナビゲーション時のみの同期実行（MVP 割り切り・timeout 15s）。

## テスト・検証

urlmin 単体（解決の全ケース）・engine（MockNet で title/外部 CSS 回収/リンク絶対化/text-plain 包み/エラー）。shell は build＋起動スモーク（本検証は MVP チェックリストで実施）。`bash tools/check.sh` 全通過。
