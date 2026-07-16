# Stage 2 実装 Plan — HTML サブセットパース [2026-7-16-render-pipeline]

> 状態: 実3 検証済 · 最終更新: 2026-07-16 · SoT: このdoc（契約は [`architecture/01 §HTML パース契約`](../design/architecture/01_engine_pipeline.md)）
> 検証結果（2026-07-16）: `tools/check.sh` 全通過——html 17 テスト・dom 3 テスト（入れ子・属性 3 形・entity・void・暗黙クローズ・回復・script/style・U+FFFD・日本語）・no_std 純度 ✔
> スコープ: roadmap/01 Stage 2 ＝ dom 型＋html トークナイザ/ツリービルダ・文字参照デコード・寛容回復・U+FFFD。

## dom（アンカー: `crates/dom/src/lib.rs`）

- **arena 方式**（`Vec<Node>` + `NodeId`）。no_std で `Rc<RefCell>` を避け、走査も速い。
- `NodeKind` ＝ Document（合成ルート）/ Element（name・attrs）/ Text / Comment。
- API: `create` / `append_child` / `node` / `node_mut` / `children` / `text_content`（`<title>` 取り出し等に使用。**再帰でなく明示スタック**——敵対的な深い入れ子でのスタックオーバーフロー予防）。

## html（アンカー: `crates/html/src/lib.rs:parse`）

- `parse(bytes: &[u8]) -> dom::Dom`。入口で `String::from_utf8_lossy`（**U+FFFD 置換の契約実装**）。
- モジュール分割: `entities`（文字参照）/ `tokenizer`（字句）/ `tree`（ツリー構築）。
- **tokenizer**: Text / StartTag（name・attrs・self_closing）/ EndTag / Comment。`<!DOCTYPE …>` と `<!…>` は読み飛ばし。孤立 `<` はテキスト（寛容）。タグ名・属性名は ASCII 小文字化。属性値は引用（`"` `'`）・非引用・値なしの 3 形。**バイト走査の停止文字はすべて ASCII** なので UTF-8 の途中で切れない（安全性の根拠）。
- **文字参照**: 名前付き最小セット（amp/lt/gt/quot/apos/nbsp）＋数値参照（`&#…;`・`&#x…;`、不正コードポイントは U+FFFD）。**テキストと属性値の両方**に適用（契約: `href` 内 `&amp;`）。未知の実体は literal のまま（寛容）。
- **rawtext**: `<script>` は終了タグまで読み飛ねて**破棄**（実行も保持もしない）、`<style>` は生テキストのまま Text 子として**保持**（Stage 3 の CSS 入力）。終了タグは大文字小文字非区別で検索。
- **tree**: open 要素スタック。void 要素（br/img/hr/meta/link 等 14 種）は push しない。暗黙の終了タグ＝①同名連続（p/li/dt/dd/option/tr/td/th）②ブロック開始が開いている `<p>` を閉じる ③見出し同士の相互クローズ。EndTag は スタックを上から検索し一致まで pop・**不一致は無視**（寛容）。EOF で全て暗黙クローズ。隣接 Text は結合。
- **空白は正規化しない**——生のまま保持（空白 collapse は layout の契約。architecture/01 §レイアウト）。

## テスト（単体・ホスト実行）

入れ子構造 / 属性 3 形＋href 内 entity / テキスト entity（数値参照・日本語） / void / 暗黙 p・li / 見出し相互クローズ / 未閉じタグ回復 / 不一致 EndTag 無視 / script 破棄（偽タグ入り） / style 保持 / コメント・DOCTYPE / 不正 UTF-8→U+FFFD / 孤立 `<` / ブロックによる p クローズ / 日本語テキスト保持。

## 検証

`bash tools/check.sh` 全通過（build・test・no_std 純度）。通過で roadmap/01 Stage 2 を完了に更新し本 doc を `実3` へ。
