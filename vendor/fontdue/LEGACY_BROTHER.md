# vendor/fontdue — legacy_brother での改修

crates.io の `fontdue` 0.9.3（MIT OR Apache-2.0 OR Zlib・同梱の `LICENSE-*`）の写し。
workspace の `Cargo.toml` と `tools/conformance/Cargo.toml` の `[patch.crates-io]` で差し替えている（`tools/conformance` の lock も 0.9.3 に揃えた＝それより新しい版を固定していると patch が使われない。`cargo tree -i fontdue` に vendor のパスが出ることで確かめる）。

## 改修（docs/Task.md T-29・2026-12-12）

上流の `Font::from_bytes` は cmap（と gsub）が指す**全グリフの輪郭**を前もって作って持つ。
Android の NotoSansCJK（65,535 グリフ・18.7MB）では Native Heap が約 339MB 常駐していた。

- `Font` は全グリフの代わりに、フォントのバイト列の写しとグリフ数を持つ。
- `metrics_indexed`・`rasterize_indexed`・`rasterize_indexed_subpixel` は、要るたびに `Font::glyph` でその 1 つだけ輪郭を作る（作り方は上流の `generate_glyph` と同じ）。輪郭は持たない（paint がラスタ済みのグリフを `(文字, 大きさ)` ごとに cache している）。
- `settings.load_substitutions` は読み込む範囲を広げるだけの設定なので、意味を持たなくなった。
- 上流と振る舞いが違う所（どちらも壊れたフォントか、文字を経ない呼び方でだけ出る）:
  - 上流が前もって作らなかったグリフ（cmap にも gsub にも無い index）は、上流では既定値（空）、遅延版では本物の輪郭になる。文字から引く経路（`rasterize(char, px)`）では出ない。
  - cmap か gsub がグリフ数以上の index を指す壊れたフォントは、上流では `from_bytes` が Err、遅延版では読み込めてその文字が空のグリフになる。`*_indexed` に範囲外の index を渡すと、上流は panic、遅延版は空のグリフ。
- `lib.rs` に `#![allow(warnings)]`（vendor した crate は path 依存なので cargo の `--cap-lints` が効かず、上流のコードの警告がビルドの出力を埋めるため）。改修で使わなくなった `table::load_gsub` は、上流との差分を小さく保つために消さずに残した。
- workspace の `exclude` に入れてある（`vendor/fontdue` の中で `cargo test` を回せるように）。

上流との差分は `git log -p -- vendor/fontdue` で見られる（最初の commit が公開版そのまま）。

## 確かめたこと（2026-12-12）

上流（crates.io の 0.9.3）と遅延版を 1 つの実行ファイルに並べて、文字ごとに比べる道具が `tools/fontdue_compare/`。
vendor を更新したら回す: `cd tools/fontdue_compare && cargo run --release -- <フォント> [collection_index]`。
cmap の全文字＋無い文字 1 つ × 大きさ 6 通り（9・12・16・21.5・32・48px）の `rasterize` の Metrics と画素、`horizontal_line_metrics`、`glyph_count` を比べる。

| フォント | 形式 | 比べた数 | 違い |
|---|---|---|---|
| NotoSansCJK-Regular.ttc（KYV43 の `/system/fonts`）index 0 | CFF・TTC | 44,649 文字 × 6 | 0 |
| Arial Unicode.ttf（macOS） | glyf | 38,918 文字 × 6 | 0 |
| Hiragino Sans GB.ttc（macOS）index 1 | TTC の 2 つ目の face | 36,915 文字 × 6 | 0 |

- `settings.scale` を既定（40）から変えた場合は測っていない（paint は既定のまま使う）。
- host（64bit）で NotoSansCJK の全文字をラスタライズした後の最大 RSS が 463MB → 42MB、`from_bytes` が約 370ms → 約 11ms。
- 実機（KYV43）の数字は [`docs/design/architecture/01 §5`](../../docs/design/architecture/01_engine_pipeline.md)。
- 独立レビュー（2026-12-12）: major 1（`tools/conformance` の lock が 0.9.5 を固定していて patch が効いていなかった→ 0.9.3 に揃えた）・minor 4・nit 3 を回収。glyph が cache に無いときの 1 字の費用は上流 10〜36µs、遅延版 23〜28µs（host・同じ桁）。
