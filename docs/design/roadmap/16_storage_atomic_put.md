# HostStorage の atomic 書き込み

> **これは何か**: `HostStorage::put` が `std::fs::write` で本体ファイルを直接 truncate→書き込みするため、書き込み途中でプロセスが強制終了（クラッシュ・worker detach 中断——[`10 §7`](10_async_fetch.md)）すると**単一キーファイルが部分書き**になり得る。temp ファイルへ書き切ってから同一ディレクトリ内で rename する（POSIX rename は atomic）ことで、本体は常に「更新前の完全な内容」か「更新後の完全な内容」のどちらかに保つ。
> **昇格先**: [`architecture/02 §3 ホスト実装 hal-host`](../architecture/02_hal_contract.md) の Storage 項（実装機構を 1 文明記）。
> **closure**: `hal-boundary`（既存・[`GLOSSARY`](../GLOSSARY.md)）。新設しない。
> **状態**: 設3=実0 設計確定（独立設計レビュー APPROVE・Minor2＋観察1 回収・2026-07-21・デモ特例 §5.1） · 最終更新: 2026-07-21 · SoT: このdoc（昇格までの一時 SoT。昇格後は architecture/02）

## 1. 課題 [2026-7-21-hal-boundary]

`crates/hal-host/src/storage.rs` の `put` は `std::fs::write(&path, value)`。これは本体ファイルを開いて truncate し、`value` を書き込む。書き込みが複数 write syscall に分かれ、その途中でプロセスが落ちると、本体ファイルは**中途半端な長さ**で残る（`bookmarks`/`history`/`cookies`/`cache_*` の JSON が壊れる）。

読み取り側は寛容（`load_bookmarks`/`load_history_log` は壊れた JSON を空扱い・fetchmin の state も寛容）なので**致命的なクラッシュにはならない**が、部分書きは「保存したはずのブックマーク・履歴・Cookie が丸ごと消える」データ損失として観測される。書き込み中断の窓を消すのが目的。

- **主眼はプロセスクラッシュ耐性（crash consistency）**: kill・panic・worker detach 中断で本体が壊れないこと。
- **電源断 durability（fsync）はスコープ外**: 「まだ保存されていなかった」（＝更新前の完全な内容が残る）ことは許容する。プロセスクラッシュではページキャッシュが生き残り rename atomicity だけで「完全な旧 or 完全な新」が保証されるため、fsync は要らない（後述 §3 の設計判断）。

## 2. 修正方針 [2026-7-21-hal-boundary]

`put` を **temp 書き＋rename** に変える:

1. キー検証（`path_for`）を先に通し、不正キーは従来どおり reject（挙動不変）。
2. 同一ディレクトリ内に一意な temp パス（`.<key>.tmp.<pid>.<seq>`）を作り、`value` 全体を `std::fs::write` で書く。
3. temp への書き込みが成功したら `std::fs::rename(tmp, 本体)` で置き換える（同一ファイルシステム内・同一 dir なので atomic）。
4. temp 書き失敗・rename 失敗のいずれでも temp を掃除（`remove_file`・失敗は無視）し、従来どおり stderr へ記録（ブラウザは継続）。

temp 名を一意にする理由: 同一プロセス内では `put` が `&mut self` で直列化され衝突しないが、`HostStorage` は shell-host で 2 インスタンス（bookmarks/history 用と net_state 用）が同一 dir を共有する（キー空間は分離＝roadmap/06 §8）。将来同一キーを複数経路が書く設計変更に備え、`pid`＋プロセスグローバル `AtomicU64` の連番で temp 衝突を排除する。**一意化は correctness には非依存**（万一 temp 名が衝突しても後発の `std::fs::write` が temp を上書きし、rename が本体を完全置換する）で、あくまで並行 writer どうしの temp 相互破壊を避けるための安全策である。現状は単一プロセス・単一 worker スレッドゆえ衝突は起きず、`pid` が効くのは複数プロセスが同一プロファイル dir を共有する将来のみ。

`get`/`remove` は変更しない。temp 名は先頭 `.` と `.tmp.` を含むため `path_for` の許可集合（`[A-Za-z0-9_-]`）外で、`get` から誤って読まれることはない（temp 名は `path_for` を経由せず内部で直接構築）。

## 3. 設計判断: fsync をスコープ外にする根拠 [2026-7-21-hal-boundary]

- backlog の懸念は「プロセス強制終了・worker detach 中断」＝**プロセス寿命の中断**であって電源断ではない。プロセスが落ちても OS のページキャッシュ・inode は生存し、rename のメタデータ更新は単一操作としてカーネルが完結させる。したがって rename atomicity だけで「本体＝旧完全 or 新完全」が保証され、部分書きは消える。
- 完全な power-loss durability（電源断でも最新が残る）には temp の `sync_all`＋親 dir の fsync が要るが、これは**要求されていない**。書き込み頻度は低い（ブックマーク追加・ナビゲーションごとの履歴）とはいえ、mac の fsync は高コストで、目的（crash consistency）に対し過剰。
- **クラッシュで取り残される temp は無害だが回収されない**: temp 書き成功後〜rename 前、または temp 書き途中でプロセスが落ちると `.<key>.tmp.<pid>.<seq>` が dir に残留する。get は許可キー集合（`[A-Za-z0-9_-]`）外ゆえ読まず、crates 全体に `read_dir` が無く列挙経路も無い＝**機能上は完全に無害**だが、プロファイル dir にゴミが単調累積し得る。起動時に `.tmp.` prefix の残骸を一掃する軽い GC は over-engineering ゆえ本 closure ではやらず、[`backlog`](04_backlog.md) に残す（既知の受容）。
- Android の永続化は `hal-android` の別実装（Java/`SharedPreferences` 等）で、この `storage.rs` は開発ホスト（mac/linux）専用。生の `rename(2)`/`MoveFile` は宛先存在時に失敗し得るが、Rust の `std::fs::rename` は Windows でも `MOVEFILE_REPLACE_EXISTING` 付き `MoveFileExW` で既存を置換する（生 API と混同しない）。いずれにせよ Windows は本プロジェクトの対象外。

## 4. 検証（ホスト完全検証）[2026-7-21-hal-boundary]

`crates/hal-host/src/storage.rs` の `#[cfg(test)]` に追加:

- **既存不変** `roundtrip`・`remove_deletes_and_tolerates_missing`・`traversal_keys_rejected` は挙動不変で緑。
- **新規** `put_overwrites_atomically`: 既存キーに 2 回 put（別内容）→ 2 回目の内容が読める（rename 上書きが効く）。
- **新規** `put_leaves_no_temp_files`: put 後にプロファイル dir を列挙し、`.tmp.` を含む残骸ファイルが無いことを確認（rename 成功で temp が消える）。
- **新規** `put_rejects_invalid_key_without_temp`: 不正キー put で temp も本体も作られない（キー検証先行）。

部分書き耐性そのもの（クラッシュ注入）は単体テストで再現困難なため、「rename 経路を通り temp を残さない」ことをもって機構の正しさとする。

## 5. 昇格先の予約 [2026-7-21-hal-boundary]

検証完了後、[`architecture/02 §3 ホスト実装 hal-host`](../architecture/02_hal_contract.md) の Storage 項を次のように改め、本 doc と [`backlog`](04_backlog.md) の該当行を撤去する:

> **Storage**: `std::fs` の JSON ファイル（プロファイルディレクトリ配下）。`put` は temp ファイルへ書き切ってから同一 dir 内で rename する（atomic 置換）——プロセス中断で本体が部分書きにならないことを保証する。電源断 durability（fsync）はスコープ外。
