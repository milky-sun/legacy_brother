# implement/15 — 文字コード対応（charsetmin）実装記録

> 設計正典: [`architecture/01 §HTML パース契約`](../design/architecture/01_engine_pipeline.md)（closure: charset-decode・2026-07-21 昇格済。roadmap/07 は撤去）。
> 本 doc は実装のコードアンカー・配線・検証記録（[`DEVELOPMENT §2.1`](../design/DEVELOPMENT.md) routing）。

## 到達点

Shift_JIS(CP932)/EUC-JP のデコードと charset 検出をホスト側で実装・検証完了。実 SJIS/EUC-JP
ファイルが full pipeline で正しい日本語として描画されることを視覚確認済み。**純 no_std core のため
ホスト検証＝完全検証**（OS 依存ゼロ・Android でも同一コードが動く）。残＝architecture 昇格 ratify（人間）。

## 実装（コードアンカー）

- **新 core crate `charsetmin`**（no_std+alloc・依存ゼロ）:
  - `crates/charsetmin/src/lib.rs`: `Encoding{Utf8,ShiftJis,EucJp}`・`detect`（BOM→Content-Type→
    `<meta>` prescan(1024B)→UTF-8 fallback）・`decode`・`decode_document` 合成入口。ラベル正規化
    （`find_charset`/`label_to_encoding`）・prescan（`prescan_meta`）・WHATWG デコーダ
    （`decode_shift_jis`/`decode_euc_jp`・`jis_pointer_to_char`・`halfwidth_kana`）。
  - `crates/charsetmin/src/jis0208.rs`: **自動生成**の decode 表 `JIS0208: [u16; 11104]`
    （pointer→コードポイント。SJIS/EUC-JP 共有・NEC/IBM 拡張を内包）。
  - `tools/gen_jis0208.py`: WHATWG index-jis0208.txt から `jis0208.rs` を生成（再生成可能・
    出典 URL 明記）。生成物は checked-in。
- **配線**:
  - `crates/html/src/lib.rs:parse_document`: charset 検出→UTF-8 化してからトークナイズ（内部で
    `charsetmin::decode_document`）。UTF-8 前提の `parse` は内部ページ用に温存。
  - `crates/engine/src/lib.rs`: `Charset{Detect(Option<&str>)/Utf8}` を新設し `build_document` に付与。
    `load` の HTML 分岐＝`Detect(Content-Type)`／text 分岐＝自 `decode_document` 後 `Utf8`（二重
    デコード回避）／`parse_html`＝`Utf8`。
  - `Cargo.toml` workspace members に `charsetmin` 追加。`html`/`engine` に依存追加。

## 意図的逸脱（architecture/01 §HTML パース契約・旧 roadmap/07 §5）

- UTF-16・ISO-2022-JP・中韓レガシー・JIS X 0212（EUC-JP 0x8F 前置）・宣言なし統計判定は非対応
  （panic せず fallback/FFFD）。いずれも backlog 予約済み。

## 検証記録（ホスト決定的）

- **charsetmin 単体 13 件**（`cargo test -p charsetmin`）: ASCII/半角カナ/全角スペース/漢字（亜）・
  SJIS↔EUC の共有 pointer 一致・波ダッシュ U+FF5E・境界（lead 欠落/不正 trail）で FFFD・
  UTF-8 BOM 除去・検出優先順（BOM>ヘッダ>meta）・未知ラベル fallback・1024B 窓・コメント除外・
  decode_document end-to-end。
- **engine 結合 3 件**（`cargo test -p engine`）: `load` 経由で SJIS を meta 検出／Content-Type 検出／
  text-plain 経由で正しい Unicode が DOM に載る（`load_decodes_shift_jis_via_meta` ほか）。
- **全ワークスペース green**（`cargo test --workspace`）・既存挙動の回帰なし。no_std ビルド clean。
- **視覚検証**: `render_fixture` で `file://` の SJIS/EUC-JP 実ファイルを描画し、見出し・本文・
  波ダッシュ〜・全角記号（￥＠＃）とも正しい日本語で表示されることを PNG で確認（変更前は全 U+FFFD）。
