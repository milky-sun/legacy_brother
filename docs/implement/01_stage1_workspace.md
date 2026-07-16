# Stage 1 実装 Plan — ワークスペース雛形 [2026-7-16-index]

> 状態: 実3 検証済 · 最終更新: 2026-07-16 · SoT: このdoc（契約は [`architecture/00`](../design/architecture/00_overview.md)〜[`02`](../design/architecture/02_hal_contract.md)。旧 roadmap/01 は MVP 完成で撤去——[`09`](09_mvp_verification.md)）
> 検証結果（2026-07-16）: `tools/check.sh` 全通過——workspace build ✔ / 単体テスト 11 件 ✔ / core 9 クレートの thumbv7em-none-eabihf ビルド（no_std 純度）✔ / shell-host 起動確認 ✔
> スコープ: roadmap/01 Stage 1 ＝ Cargo ワークスペース・core 群の no_std 骨組み・hal trait 定義・build/test スクリプト。

## 作るもの（コード列挙）

- ルート `Cargo.toml`（workspace・resolver=2）・`rust-toolchain.toml`（stable pin）
- core 群 9 クレート: `crates/{dom,html,css,style,layout,paint,urlmin,engine}` ＝ no_std 骨組み＋smoke test。`crates/hal` ＝ trait 定義（下記）
- std 側: `crates/hal-host`（lib・実装は Stage 6 スコープ）・`crates/shell-host`（bin・起動確認のみ）
- `tools/check.sh` ＝ build＋test＋no_std 純度検査

## no_std の書き方（規約）

- core 群は `#![cfg_attr(not(test), no_std)]`＋`extern crate alloc`。unit test はホスト（std あり）で走るため cfg_attr で切り替え、**no_std 純度はベアメタルターゲット（thumbv7em-none-eabihf＝std 不在）のビルド成功で機械的に証明**する（[`DEVELOPMENT §4`](../design/DEVELOPMENT.md) の担保の実装）。

## hal trait（architecture/02 §trait 契約の実装）

- `Net::fetch(&self, url: &str) -> Result<Response, NetError>`。`Response { body: Vec<u8>, final_url: String, content_type: Option<String> }`。`NetError` ＝ Dns / Connect / Tls / Timeout / Io / UnsupportedScheme を区別（アンカー: `crates/hal/src/lib.rs:Net`）
- `Storage::get(&self, key: &str) -> Option<Vec<u8>>` / `put(&mut self, key: &str, value: &[u8])`
- `Clock::unix_millis(&self) -> u64`
- `FontProvider::sans_font(&self) -> &[u8]`（CJK グリフを含むことが契約）

## 配線（依存グラフの固定）

engine → dom/html/css/style/layout/paint/urlmin/hal、html → dom、style → dom+css、layout → style、paint → layout、hal-host → hal、shell-host → engine+hal-host。逆向き依存なし（architecture/00 §クレート構成と依存方向）。Stage 1 で Cargo.toml に依存を宣言し、一方向グラフを最初に固定する。

## 検証

`bash tools/check.sh` ＝ ①workspace build ②workspace test ③core 9 クレートの thumbv7em-none-eabihf ビルド（no_std 純度）。3 つとも通れば Stage 1 完了＝roadmap/01 Stage 表を「完了」に更新し本 doc を `実3` へ。
