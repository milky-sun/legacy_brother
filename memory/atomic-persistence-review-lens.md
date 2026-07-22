---
name: atomic-persistence-review-lens
description: 永続化 atomic 化（temp+rename）をレビューする観点。crash consistency と durability の分離／temp orphan／std::fs::rename の Windows 挙動。正典=DEVELOPMENT §4.1
metadata: 
  node_type: memory
  type: feedback
  originSessionId: 090ab13a-924a-4ef9-a12f-05fc55b5e9f5
  modified: 2026-07-22T08:24:25.611Z
---

ファイル永続化（設定/履歴/Cookie/キャッシュ）を temp 書き＋同一 dir rename で atomic 化する変更をレビューする時の判断軸。教訓の正典は `docs/design/DEVELOPMENT.md` §4.1（既出バグ族・項4）に accrue 済み。

**Why:** roadmap/16（HostStorage.put の atomic 化）の設計レビューで fsync 要否・temp orphan・Windows rename の 3 点が論点になった。過小（部分書きが残る）も過剰（不要な fsync でホスト性能を削る）も避ける軸を持つと判定が速い。

**How to apply:**
1. **crash consistency と durability を分離**して過不足を見る——プロセス死（kill/panic/detach）ならページキャッシュ・inode が生存し rename atomicity だけで「旧完全 or 新完全」が保証される（fsync 不要）。電源断まで守るなら temp の `sync_all`＋親 dir fsync が要る。要求がプロセス中断耐性なら fsync はスコープ外でよい。
2. **temp+rename は crash 時に orphan temp を残す**——GC 要否を確認し、残骸が read/列挙経路で拾われないか（許可キー集合外の名前・`read_dir` 不在）を裏取りする。
3. **`std::fs::rename` は Windows でも `MOVEFILE_REPLACE_EXISTING` で既存を置換**する。生 `rename(2)`/`MoveFile`（宛先存在で失敗）と混同した doc 記述を訂正する。
4. **旧→新へのデータ移行では「新の永続を確認してから旧を撤去」**——`Storage::put` が成否を返さない設計なら、put 直後の無条件 `remove(旧キー)` は put 失敗時に旧データを恒久喪失させる。**save 後に読み戻して新値の存在を確認**してから remove（未確認なら旧を残し次回再移行＝冪等・データ喪失回避）。出自=roadmap/22 resource-policy の `migrate_autofetch_sites` レビュー（2026-07-22・Minor）。
5. **破壊的 migration を共有コンストラクタ（`::new`）に置くと、読み取りだけのテストまで破壊的になる**——env 未設定時に実プロファイルへフォールバックする Storage だと `cargo test` が開発者データを silent 移行/削除しうる。コンストラクタ経由でストアを書く型は、テストを専用 profile dir＋直列ロックの RAII guard で隔離する（部分適用だと漏れる）。出自=同上。
