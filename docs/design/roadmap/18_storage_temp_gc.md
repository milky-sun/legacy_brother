# HostStorage の temp 残骸 GC

> **これは何か**: atomic put（[`17…`——実 commit d1bea2c・architecture/02 §3](../architecture/02_hal_contract.md)）は temp 書き＋rename で本体の部分書きを防ぐが、temp 書き成功後〜rename 前、または temp 書き途中でプロセスが落ちると `.<key>.tmp.<pid>.<seq>` が dir に残留する（機能上は無害＝read/列挙経路が無いが単調累積）。`HostStorage` 初期化時にこの残骸を一掃する軽い GC を入れる。
> **昇格先**: [`architecture/02 §3 ホスト実装 hal-host`](../architecture/02_hal_contract.md) Storage 項に 1 文追記。
> **closure**: `hal-boundary`（既存・[`GLOSSARY`](../GLOSSARY.md)）。
> **状態**: 設2 設計議論中 · 最終更新: 2026-07-21 · SoT: このdoc（昇格までの一時 SoT）

## 1. 方針 [2026-7-21-hal-boundary]

`HostStorage::new` / `with_dir`（`create_dir_all` の直後）で、プロファイル dir 直下を 1 度だけ列挙し、**temp 命名に一致する残骸のみ**削除する:

- 対象＝ファイル名が `.` で始まり **`.tmp.` を含む**もの（put が作る `.<key>.tmp.<pid>.<seq>` に一致）。この 2 条件で本体キーファイル（`[A-Za-z0-9_-]` のみ・`.` を含まない）や無関係な dotfile を巻き込まない。
- **best-effort**: `read_dir`/`remove_file` の失敗は無視（GC 失敗で初期化を失敗させない・ブラウザ継続）。

## 2. 割り切り・限界 [2026-7-21-hal-boundary]

- **単一プロセス前提**: 起動時 GC は「前回クラッシュで残った stale temp」を掃除するのが目的。仮に別プロセスが同一 dir へ**生きた temp を書いている最中**に GC が走るとそれを消し得るが、被害はその put の rename 失敗（既に stderr ログ・本体は無傷）に留まる。shell-host は単一プロセスで同一プロファイルを開くため実害は無い（複数プロセス共有は将来課題＝atomic put の temp 一意化と同じ前提）。
- 2 つの `HostStorage` インスタンス（bookmarks/history 用・net_state 用）が同一 dir で順次 `new` されると GC も 2 度走るが冪等（2 度目は残骸なし）。
- **判定は構文的**（`.` 始まり＋`.tmp.` 含む）: プロファイル dir は本アプリ専用ゆえ put 経由の temp しか作らず実害は無いが、将来 dir を他用途と共有し `.foo.tmp.bar` 形の外部ファイルが置かれる設計になれば巻き込み得る。その時は pid 一致など判定を厳格化する（現状は over-engineering ゆえ構文判定に留める）。

## 3. 検証（ホスト完全検証）[2026-7-21-hal-boundary]

`crates/hal-host/src/storage.rs` の `#[cfg(test)]` に追加:
- `init_sweeps_orphan_temp`: dir に手で `.bookmarks.tmp.123.0` 相当の残骸と本体キーファイルを置き、`with_dir` 後に残骸だけ消え本体は残ることを確認。
- 既存テスト（roundtrip・put 系・traversal）は不変で緑。

`cargo test --workspace` 全緑を確認。

## 4. 昇格先の予約 [2026-7-21-hal-boundary]

検証後、[`architecture/02 §3`](../architecture/02_hal_contract.md) Storage 項に「初期化時に temp 残骸（`.tmp.` 中間ファイル）を掃除する」を 1 文追記し、本 doc・[`backlog`](04_backlog.md) の該当行・README 行を撤去する。
