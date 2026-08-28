---
name: atomic-persistence-review-lens
description: 永続化 atomic 化（temp+rename）をレビューする観点。crash consistency と durability の分離／再生成可能データは fsync しない／検出と fail-fast の分離／実装が複数 OS に増えるなら共有 crate／temp orphan。正典=DEVELOPMENT §4.1
metadata: 
  node_type: memory
  type: feedback
  originSessionId: 090ab13a-924a-4ef9-a12f-05fc55b5e9f5
  modified: 2026-07-22T08:24:25.611Z
---

ファイル永続化（設定/履歴/Cookie/キャッシュ）を temp 書き＋同一 dir rename で atomic 化する変更をレビューする時の判断軸。教訓の正典は `docs/design/DEVELOPMENT.md` §4.1（既出バグ族・項4）に accrue 済み。

**Why:** roadmap/16（HostStorage.put の atomic 化）の設計レビューで fsync 要否・temp orphan・Windows rename の 3 点が論点になった。過小（部分書きが残る）も過剰（不要な fsync でホスト性能を削る）も避ける軸を持つと判定が速い。

**How to apply:**
1. **crash consistency と durability を分離**して過不足を見る——プロセス死（kill/panic/detach）ならページキャッシュ・inode が生存し rename atomicity だけで「旧完全 or 新完全」が保証される（fsync 不要）。電源断まで守るなら temp の `sync_all`（＋rename 自体を守るなら親 dir fsync）が要る。要求がプロセス中断耐性なら fsync はスコープ外でよい。
   **判断は「データ種別 × 3 段」で**（出自＝closure `android-http-state` のコードレビュー M-2・2026-08-29）: ①crash consistency＝常に保証 ②電源断 durability＝**失うと困るデータ**（cookie/policy）は temp を fsync（電池抜きが日常のレガシー端末では非目標にできない） ③rename 自体の durability（親 dir fsync）＝「失われても旧完全」ゆえ非目標にできる。**さらに「再生成可能なデータ」（HTTP キャッシュ等）には fsync を課さない**——put 頻度が高い経路（1 ナビゲーションでサブリソースぶん）に fsync を入れると**単一 UI/engine スレッドを直列に塞ぐ**。API は既定 durable・呼び手が「再生成できる」と宣言したときだけ省く形にする（`put_volatile`／`put_fast`／`write_file_fast`）。
1-b. **「書ける」の検出を初期化に入れ、しかし検出と fail-fast は分ける**（出自＝同 closure の設計レビュー M-2＋コードレビュー M-3）——`mkdir` 成功 or EEXIST は「書ける」を意味しない（資源枯渇・権限・SELinux）。put→get→remove の 1 往復プローブ（**temp 名で行えば残骸は起動時 GC が回収**）で実検出する。ただし失敗を一律 fail-fast にすると「**一過性の ENOSPC でアプリが起動不能**」＝元の劣化（永続が効かない）より重い故障を作る。errno で分け、**一過性は degrade して継続・恒久的な設定不備は fail-fast**。
1-c. **実装が複数 OS に増えるなら、正しさのロジックを共有 crate へ切り出す**——キー字種・temp 名書式・GC 述語・採番が実装間で食い違えば必ず退行する（GC が本体を消す／temp が本体として読まれる）。OS 側に残すのは byte とファイル名を触る最小 trait だけ（実例＝`storemin`＋`RawFs`／hal-host=`std::fs`・hal-android=libc）。
2. **temp+rename は crash 時に orphan temp を残す**——GC 要否を確認し、残骸が read/列挙経路で拾われないか（許可キー集合外の名前・`read_dir` 不在）を裏取りする。
3. **`std::fs::rename` は Windows でも `MOVEFILE_REPLACE_EXISTING` で既存を置換**する。生 `rename(2)`/`MoveFile`（宛先存在で失敗）と混同した doc 記述を訂正する。
4. **旧→新へのデータ移行では「新の永続を確認してから旧を撤去」**——`Storage::put` が成否を返さない設計なら、put 直後の無条件 `remove(旧キー)` は put 失敗時に旧データを恒久喪失させる。**save 後に読み戻して新値の存在を確認**してから remove（未確認なら旧を残し次回再移行＝冪等・データ喪失回避）。出自=roadmap/22 resource-policy の `migrate_autofetch_sites` レビュー（2026-07-22・Minor）。
5. **破壊的 migration を共有コンストラクタ（`::new`）に置くと、読み取りだけのテストまで破壊的になる**——env 未設定時に実プロファイルへフォールバックする Storage だと `cargo test` が開発者データを silent 移行/削除しうる。コンストラクタ経由でストアを書く型は、テストを専用 profile dir＋直列ロックの RAII guard で隔離する（部分適用だと漏れる）。出自=同上。
