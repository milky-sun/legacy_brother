# レビュー記録 — roadmap/16 HostStorage atomic 書き込み（設計レビュー）

> notes（人間の作業領域・設計源にしない）。独立 reviewer サブエージェントによる roadmap/16 の設計レビュー結果を保存したもの。回収状況は本文末尾。

- **日付**: 2026-07-21
- **対象**: `docs/design/roadmap/16_storage_atomic_put.md`（HostStorage.put の temp 書き＋rename 化）
- **裏取りコード**: `crates/hal-host/src/storage.rs`・`crates/shell-host/src/main.rs`（storage/net_state 生成 146-151）
- **総合評価**: **APPROVE**（blocker 0 / Major 0 / Minor 2 / 観察 1）

## 裏取りできた主張（すべて CONFIRMED）

1. put が `std::fs::write`（storage.rs:59）で非 atomic。truncate→複数 write の記述は正確。
2. 読み取りは寛容（main.rs:168-169/181-182 の `.ok()`＋`unwrap_or_default()`）。壊れた JSON は空扱い。
3. 2 インスタンス（storage・net_state）が同一 dir 共有・キー分離（roadmap/06 §8 の cookies/cache_ 系）。
4. temp 名 `.<key>.tmp.<pid>.<seq>` は `path_for` の許可集合 `[A-Za-z0-9_-]` 外（`.` 拒否）で get から読まれない。**crates 全体に `read_dir` が 0 件**で dir 列挙経路も無い。
5. fetchmin::StateStore::put（storage.rs:83-85）は `Storage::put` に委譲＝同じ atomic 化の恩恵を受ける。
6. rename は temp/本体とも `self.dir` 内＝同一 FS で POSIX atomicity 成立。
7. §3 の fsync スコープ外判断は技術的に正確（crash consistency と power-loss durability の切り分け）。過剰設計を能動的に回避。

## 指摘

- **Minor / PLAUSIBLE — Windows rename の事実誤認**（doc §3 末尾）: 「Windows の rename は宛先存在時にエラー」は生 `MoveFile`/`rename(2)` の話。Rust `std::fs::rename` は Windows で `MOVEFILE_REPLACE_EXISTING` 付き `MoveFileExW` を呼び既存を置換する。対象外ゆえ実害無しだが将来の移植者を誤誘導し得る。→訂正 or 削除。
- **Minor / CONFIRMED — クラッシュ残骸 temp の GC 記述なし**（doc §2/§4）: temp 掃除は put 内の失敗パス限定。temp 書き成功後〜rename 前や temp 書き途中でプロセスが落ちると `.tmp.` 残骸が単調累積（read_dir 不在で機能上は完全に無害＝読まれも列挙もされない）。この doc が対象とする「クラッシュ」こそが残骸を生む唯一ケースなのに言及が無い→「無害だが回収されない・起動時 GC は backlog」と既知の受容として明記推奨。
- **観察（defect でない）— temp 名の pid は現状冗長**（doc §2）: 現状 2 インスタンスは同一 pid・単一スレッドで `&mut self` 直列化ゆえ衝突しない。pid が効くのは将来の複数プロセス共有時のみ（doc も「将来に備え」と明記済み）。一意化は correctness 非依存（衝突しても write が temp 上書き＋rename が本体完全置換）で並行 writer の相互破壊回避のためだけ、と一言添えると根拠が締まる。

## 良い点

- crash consistency と power-loss durability を根拠付きで分離し fsync を「目的に過剰」と切った altitude 判断。
- キー検証を rename 前に先行させ「不正キーは temp も本体も作らない」を挙動不変で保つ。
- 昇格先（architecture/02 §3 Storage）の置換文言を §5 で予約済み・closure は既存 `hal-boundary` 再利用（新設せず）。
- 参照（roadmap/06 §8・10 §7・GLOSSARY）がすべて実文書と整合。

## 回収状況（2026-07-21）

- Minor 1（Windows rename）: roadmap/16 §3 を訂正済み。
- Minor 2（temp 残骸 GC）: roadmap/16 §3 に「無害だが未回収・起動時 GC は backlog」を明記済み。
- 観察: roadmap/16 §2 に「一意化は correctness 非依存」を追記済み。
- 汎用教訓は DEVELOPMENT §4.1 へ accrue・memory に薄い pointer（atomic-persistence-review-lens）。
