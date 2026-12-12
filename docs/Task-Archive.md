# タスク台帳の archive — 掃いたタスクの記録

> [`Task.md`](Task.md) から掃いた **`done` と `dropped`** の節の記録。書式・欄の語彙は `Task.md` の「書式」と同じで、掃いた日を `archived:` 欄に持つ。
> 節は逐語で移す。`T-nn` は id で参照されるので、こちらへ移っても参照は切れない（`T-nn` で grep する）。

---

### T-01 タスク台帳を立てる

- status: `done`
- archived: 2026-12-04
- blockedBy: `—`
- order: 0
- 本文: code-as-doc の `docs/tasks.md` / `docs/tasks-archive.md` に倣い、`docs/Task.md`（正本）と `docs/Task-Archive.md` を新設した（2026-12-04 user 指示）。DEVELOPMENT §2.1 の routing・CLAUDE.md・memory/MEMORY.md から辿れるようにした。初期タスクは 2026-12-04 の見直し（テスト・no_std 純度・clippy・code-as-doc の観測）と 2026-08-29 handoff §5・§6 から起こした。
- 受入: ①`Task.md` に T-02 以降が 1 タスク 1 節で並ぶ ②CLAUDE.md と DEVELOPMENT §2.1 から辿れる
- SoT: `docs/Task.md`

---

## 2026-12-12 に掃いた分

> 元の Task.md の節（`##`）ごとにまとめた。節の前置き（出所・表・規律）も一緒に移した。

### 〔元の節〕コードの直せるところ（2026-12-04 の見直しで起票）

出所: 2026-12-04 の見直し。code-as-doc（read-only・repo の写しに適用）の same-name-body 在庫で、同名かつ本体が同一（類似度 1.0）または近い（0.8 以上）宣言の組を 46 組観測し、実コードで裏取りしたもの。

#### T-02 fetchmin 内の同一関数（`is_ip`・`policy_for`）を 1 つにする

- status: `done`
- archived: 2026-12-12
- blockedBy: `—`
- order: 1
- 本文: `crates/fetchmin/src/cookie.rs:is_ip` と `crates/fetchmin/src/policy.rs:is_ip` が同一本体。`Jar::policy_for` と `EgressGuard::policy_for` も同一本体。同じ crate の中なので、片方へ寄せて他方は呼ぶだけにする。判定が片側だけ変わる改修を防ぐ。
- 受入: ①`is_ip` の定義が fetchmin 内に 1 つ（`grep -n "fn is_ip" crates/fetchmin`）②`policy_for` の本体が 1 つ ③`tools/check.sh` 全通過・テスト件数が減らない
- 結果 2026-12-04: `is_ip` は `crates/fetchmin/src/policy.rs:is_ip`（`pub(crate)`）の 1 定義にし、`cookie.rs` は import して使う。直接の単体テストが無かったので `is_ip_accepts_only_dotted_quad_of_short_digit_labels` を足した（変異 `== 4`→`>= 4` で赤になるのを確認して戻した）。**`policy_for` は寄せない**: 本体の字面は同じだが、`Jar` は `CookiePolicy`、`EgressGuard` は `EgressPolicy` を別の map から引く別の関数で、共有すると 1 行のために generic を足すことになる（code-as-doc の same-name-body が字面だけで「同一」と出した偽陽性）。受入②は「本体 1 つ」でなく「意味が別なので 2 つのまま」で閉じる。
- 実測 2026-12-04: `tools/check.sh` 全通過・テスト 578 → 579
- SoT: コード

#### T-03 shell-host 永続テストの既知フレーク（env ベース TestProfile の競合）を直す

- status: `done`
- archived: 2026-12-12
- blockedBy: `—`
- order: 2
- 本文: 並列実行で稀に shell-host の永続テストが落ちる（`--test-threads=1` では常に緑）。原因は env 変数でプロファイルを切り替える `TestProfile` がプロセス共有の環境を書き換えること（2026-08-29 handoff §6）。テストごとに独立したプロファイルを渡す形にし、gate を決定的にする。以降のタスクで何度もテストを回すので先に直す。
- 受入: ①`TestProfile` がプロセス環境（`std::env::set_var`）を書かない ②`cargo test -p shell-host` のテストバイナリを 2 プロセス同時に 5 回走らせて全緑 ③テスト件数が減らない
- 結果 2026-12-04: **原因は env でなく temp dir の名前だった。** `TestProfile` は Mutex で同一プロセス内を直列化していたが、dir 名がテスト名だけ（`$TMPDIR/lb_shell_*`）なので、同時に走る**別プロセス**（2 つの `cargo test`・worktree・agent の並走）が互いの dir を `remove_dir_all` で消していた。修正前のバイナリを 2 プロセス同時に走らせると `bookmark_and_history_decision_links_work_on_host` と `bookmark_persists_across_restart` が落ちるのを再現した。
  - `EngineWorker::with_profile(Option<&Path>)` を足し、テストは dir を引数で渡す（`TestProfile::worker()`）。env の書き換えと `PROFILE_LOCK` は撤去した（直列化が無くなり shell-host のテストは約 40 秒 → 約 20 秒）。
  - dir 名は `<name>.<pid>`。同じ形（固定名の temp dir）が `hal-host`（storage・net）と `hal-android`（storage・net）のテストにもあったので同様に pid を付けた。`.html` のファイルは拡張子で content-type を決めるので pid を拡張子の前に入れる。
- 実測 2026-12-04: 修正後、shell-host のテストバイナリを 2 プロセス同時に 5 回 → 10/10 緑（25 passed）。`tools/check.sh` 全通過・579 件
- SoT: コード・DEVELOPMENT §4.1（バグ族「テストの temp パスはプロセス間で一意に」）

#### T-04 `HostNet` と `AndroidNet` の同一アクセサを共有化する

- status: `done`
- archived: 2026-12-12
- blockedBy: `—`
- order: 3
- 本文: `cookie_policy_list`・`cookie_views`・`set_cookie_policy`・`set_egress_policy`・`set_egress_once`・`set_force_revalidate`・`take_pending_request`・`request_log` が `crates/hal-host/src/net.rs` と `crates/hal-android/src/net.rs` で本体同一。fetchmin の状態を包むだけの層なので、共有の no_std crate（fetchmin 側）へ寄せ、両 Net は委譲だけにする。共有 crate に寄せる範囲は「綴りだけでなく解釈と適用まで」「資源予算は寄せない」（DEVELOPMENT §4.1 系の教訓）に従う。
- 受入: ①上記アクセサの本体が 1 か所 ②`tools/check.sh` 全通過（no_std 純度を含む）③`cargo build -p hal-android --target armv7-linux-androideabi` が通る ④テスト件数が減らない
- 結果 2026-12-04: 新しい型 `fetchmin::NetState<S: StateStore>`（`crates/fetchmin/src/state.rs`）に、状態の束（state・jar・egress・log・armed・force_revalidate）と、上記アクセサ・`arm_egress_gate`・`fetch_spec`・fetch の前後処理（`begin_fetch`＝対話 gate の判定、`end_fetch`＝once の消去とログの詰め）・`mode()` を置いた。`HostNet` と `AndroidNet` は `NetState` を 1 つ持って委譲するだけになった（両 net.rs で 276 行減・73 行増）。
  - 残したもの: `Net::fetch` の本体（host は file:// の記録、Android は logcat への出力と `run_fetch` のテスト口がある）と、connector・時刻・応答の写像。fetch は `NetState` の公開フィールドを借りて組む。
  - ログの上限は**引数で渡す**（host 256・Android 64）。資源予算は OS 依存の量なので共有しない。
  - `arm_egress_gate` は Android の意味（`None` で解除・**解除時は pending を消さない**）に揃えた。host の `HostNet::arm_egress_gate(&str)` は `Some` を渡すだけで挙動は不変。ただし **host shell は解除を呼ばない**（arm が次のナビまで残り、サブリソースの URL が偶然 top-level と一致すると gate が立つ）——両 shell の差なので T-05 で揃える。
  - `cap_log_vec` とそのテストは fetchmin へ移した。
- 実測 2026-12-04: 変更前後でテスト名の集合が一致（581 名・ignored 含む）。変異（`begin_fetch` の対話判定を常に false）で hal-android 3 件・hal-host 1 件が赤になり、共有した本体が両側のテストで縛られていることを確認して戻した。`tools/check.sh` 全通過・579 件。`cargo build -p hal-android --target armv7-linux-androideabi` 成功
- SoT: コード（`crates/fetchmin/src/state.rs` のモジュール doc）

#### T-05 両 shell に重複した制御（決定ハンドラ・`hit_image`・ブックマーク/履歴の load/save）を寄せる

- status: `done`
- archived: 2026-12-12
- blockedBy: `—`
- order: 4
- 本文: （T-04 からの承継）host shell は `arm_egress_gate` を解除しない（Android は 1 ナビで解除）。両 shell の差なので揃える。
  `crates/shell-host/src/main.rs` の `EngineWorker`/`App` と `crates/hal-android/src/session.rs` の `Session` で、`hit_image`(0.979)・`load_bookmarks`(0.964)・`handle_resend`(0.952)・`save_bookmarks`(0.944)・`handle_cookie_decision`(0.933)・`record_history`(0.923)・`handle_history_decision`(0.921) が近い本体（括弧内は類似度）。綴りの解釈は既に `pagemin` にあるが、解釈結果を状態へ適用する部分が両側に残っている。適用（純ロジック部分）を `shellmin` / `pagemin` へ寄せ、shell 固有（戻り値の型・再ナビ・永続 I/O）は各 shell に残す。何を寄せないかは着手時に本文へ追記する。移設は逐語コピー＋同居 commit で挙動保存を立証する（DEVELOPMENT §5.5）。
- 受入: ①寄せた関数ごとに本体が 1 か所 ②移設前後でテスト関数名の集合を diff し、消えたテストの移設先が全てある ③`tools/check.sh` 全通過 ④Android ビルドが通る ⑤実機で回帰なし（**T-09 へ承継**）
- 結果 2026-12-04: 寄せたもの（共有先 → 両 shell は 1 行の呼び出し）
  - 永続の読み書き: `shellmin::{load, save, update}`＋trait `Persisted`（`crates/shellmin/src/persist.rs`）。キー・寛容な読み・「空でも remove せず put」・「変化が無ければ書かない」が 1 か所。ブックマークの追加/削除・履歴の記録/消去は `update` の 1 行になった。両 shell の `load_*` は型を固定する 1 行の別名として残した（呼び出し箇所とテストを書き換えないため）
  - 画像プレースホルダの当たり判定: `engine::Frame::image_at`
  - 再送の解釈・ログ参照・編集: `pagemin::resend_spec`（両 shell は `fetch_spec` で送るだけ）
  - egress の arm の寿命: host shell も load 後に `arm_egress_gate(None)` で解除する（Android と同じ 1 ナビ）。`HostNet::arm_egress_gate` の引数を `Option<&str>` にした。意味は `NetState` のテスト `arm_makes_only_the_anchored_url_interactive_until_unarmed` で固定
- 寄せなかったもの:
  - `hit_link`: 意味が違う（Android は同一ページアンカーを返さない＝reload 化を防ぐ。host は `ClickAction::Anchor` でスクロールする）
  - 決定ハンドラの振り分け（prefix 判定と `navigate`/`navigate_inner` への再ナビ）: 戻り値の型（`Option<UserEvent>` と JNI の `i32`）と再ナビの経路が shell 固有。中身（解釈・適用）は上で共有済みなので、残る重複は振り分けの数行だけ
  - `handle_cookie_decision`: 既に `pagemin::parse_cookie_decision` と `set_cookie_policy` の 2 行
- 実測 2026-12-04: テスト名の集合は追加 6・削除 0（`tools/check.sh` 全通過・579 → 585）。armv7 ビルド成功。変異: `image_at` を常に None → engine・hal-android が赤／`resend_spec` が編集を無視 → pagemin・hal-android が赤／`update` が書かない → shellmin・hal-android・shell-host が赤。**shell-host には hit_image と再送の編集を縛るテストが無い**（前の 2 つの変異で緑のまま）。共有元のテストで縛ったので shell 側の残りは 1 行の配線だけ
- SoT: コード（各共有モジュールの doc）

#### T-06 `starts_with_ignore_case` の重複（charsetmin・engine）を確認して寄せる

- status: `done`
- archived: 2026-12-12
- blockedBy: `—`
- order: 5
- 本文: `crates/charsetmin/src/lib.rs` と `crates/engine/src/lib.rs` に類似度 0.81 の同名関数。意味が同じなら依存方向（engine → charsetmin が既にあるか）を確かめて 1 つにする。意味が違うなら名を分けて理由を本文に残す。
- 受入: ①どちらかの結論が本文にある ②寄せた場合は定義 1 つ・`tools/check.sh` 全通過
- 結果 2026-12-04: **寄せない。** 意味（ASCII 大小無視の前方一致）は同じだが、型が違い（charsetmin は `&[u8]`・engine は `&str`）、本体は 2 行、用途は charset 検出の `<meta` 探索と URL scheme（`data:`・`javascript:`）の判定で別。寄せると charset の crate に URL 判定用の公開 API が生える。code-as-doc の類似度 0.81 は字面の近さで、重複の害（片方だけ直す改修）が起きる規模ではない。
- SoT: 本節

#### T-07 clippy の既存 doc-debt を片付ける

- status: `done`
- archived: 2026-12-12
- blockedBy: `—`
- order: 6
- 本文: 2026-12-04 の `cargo clippy --workspace --all-targets` で約 20 件（`chunks_exact` の定数幅・複雑な型・`repeat().take()`・`video_rect_px` 未使用〔host では android cfg の呼び手が見えない〕など）。挙動を変えない機械的な直しだけ行い、判断が要るものは本文に残す。
- 受入: ①`cargo clippy --workspace --all-targets` の warning 0（残すものは理由つきで本文に列挙）②`tools/check.sh` 全通過
- 結果 2026-12-04: host の `cargo clippy --workspace --all-targets` 19 件と armv7 の `cargo clippy -p hal-android --target armv7-linux-androideabi` 1 件を 0 にした。挙動を変えない直し（`sort_by_key`・範囲 for を slice の反復へ・`is_some_and`・`repeat_n`・冗長な closure・`assert!`・`to_vec`・型の別名 `CascadeKey`/`Handler`・match guard）。
  - **理由つきで allow にしたもの**: ① `clippy::chunks_exact_to_as_chunks`（imagedec・paint・engine の crate 属性）——勧めの `as_chunks` は Rust 1.88 の API。言語機能・新しい std API への依存を増やさない方針（hal-android が trait upcasting を避けたのと同じ判断）② `hal-android/src/storage.rs` の `unnecessary_cast`——`c_char` は armv7 で u8・host で i8 なので target によって不要に見えるだけ ③ `video_rect_px` の dead_code（host のみ）——呼び手の `jni` は android target でだけ build される
  - MSRV は宣言が無い。宣言するなら `clippy.toml` の `msrv` で①の allow を外せる（判断は user）
  - clippy を `tools/check.sh` に入れて 0 を保つ（user 裁定 2026-12-04）→ 段 4/4 に `cargo clippy --workspace --all-targets -- -D warnings` を足した。違反を 1 件入れると gate が exit 101 で止まるのを確認。android target は NDK が要るので gate に入れず、APK ビルド時に手で回す
- 実測 2026-12-04: clippy の警告 host 0・armv7 0、`tools/check.sh` 全通過（585 件・ビルド警告 0）
- SoT: コード

#### T-08 入口の文書を実装に追いつかせる（architecture 昇格）

- status: `done`
- archived: 2026-12-12
- blockedBy: `—`
- order: 7
- 本文: README の crate 構成表と `architecture/00` に `storemin`・`pagemin`・`shellmin` が無い。`roadmap/README.md` の表に 22・23・24 が無く、06（残＝hal-android 配線）と 21（設2）の状態が古い。roadmap/24 は実3 検証済で昇格予約（architecture/01 のリンク契約・00 の crate 一覧・本 doc 撤去）が書かれている。DEVELOPMENT §2.5.1 の昇格チェックリストに従って片付ける。architecture は人間監修の層なので、変更点は完了報告で列挙する（デモ段階の特例 §5.1）。T-04/T-05 で crate の責務が変わるので、それらの後に行う。
- 受入: ①README・architecture/00 の crate 一覧が `Cargo.toml` の members と一致 ②roadmap/README の表が roadmap/ の実ファイルと一致し状態が各 doc の状態行と一致 ③roadmap/24 の昇格予約 4 点が済む
- SoT: README・architecture/00・01・roadmap/README・GLOSSARY
- 結果 2026-12-04:
  - crate 一覧: README と `architecture/00 §3` に `storemin`・`shellmin`・`pagemin` を足し、`fetchmin` に `NetState` を書いた。`architecture/00` に新節 **§3.1 両 shell が共有する crate**（解釈と適用まで寄せる・資源予算は寄せない・意味が違うものは寄せない）を置いた。GLOSSARY の「core 群」を `tools/check.sh` の `CORE` と一致させた
  - roadmap/24 の昇格: ①`architecture/01 §7` に「内部生成ページの `about:` href は verbatim」の契約と理由を追記し、「http/https/file のみ」は基底がパースできるページに適用と明記 ②crate 一覧（上記）③GLOSSARY の在処を architecture へ張り替え ④roadmap/24 を撤去。§1（欠陥の実測）と §4（検証計画）は `implement/35` 付録 A へ、§5 の backlog は `04_backlog` へ移した。参照はコード 9 か所（Cargo.toml・コメント）と implement/35〜37・roadmap/21・22・memory を張り替え、日付つきの handoff は当時の記録として残した
  - `roadmap/README.md`: 22・23 を足し、各行の状態を doc の状態行に合わせた（02 実装中・06 実3・20 設3=実3）。21・22・23 は**状態行そのものが設計時点のまま**（phasing は実装・検証済）なので「⚠️ T-14」と注記した
  - 既存のリンク切れ 1 件（`04_backlog` の `GLOSSARY.md` 相対パス）を直した
- 実測 2026-12-04: README・architecture/00 の crate 一覧と `Cargo.toml` の members の差 0（スクリプトで照合）。roadmap/ の実ファイルと索引の差 0。変更した 14 文書の相対リンク切れ 0。`tools/check.sh` 全通過
- 承継: roadmap/06・20・21・22・23 の状態行の更新と architecture 昇格は T-14 へ

### 〔元の節〕実機（KYV43）

#### T-09 実機で回収分と T-04/T-05 の回帰を確認する

- status: `done`（2026-12-05・手順 3 は T-11 へ承継）
- archived: 2026-12-12
- order: 8
- 本文: 2026-08-29 handoff §5-1 の未実施分 ①A→B→BACK→⟳ で履歴が 2 行のまま ②BACK 由来のナビが gate されて「今回だけ許可」を押しても履歴が増えない ③「常に画像取得」トグル ON で blacklist 済み URL がサーバに来ない。加えて T-04/T-05 で触った経路（cookie/履歴/ブックマークの決定・再送・画像タップ）の回帰。再現手順と検証サーバは `implement/37 §8.3`。端末は KYV43、ネットワーク ADB で `10.88.115.107` に接続する（2026-12-04 user）。判別力は「修正だけ revert した APK で落ちる」まで確認する（DEVELOPMENT §4.1 系の教訓）。
- 準備 2026-12-04: `android/build_apk.sh` は SDK から `platforms/android-34` が消えていて javac が 288 エラーで落ちた（API 面が引けない）。既定を `android-35` に直してビルド成功（`android/legacy_brother.apk`・1.5MB・commit `1f21e20` の時点のコード）。adb は `~/Library/Android/sdk/platform-tools/adb`（PATH に無い）。
- 検証サーバ: `tools/device_verify_server.py`（前回は scratchpad にだけ置かれて消えていたので repo に置いた。経路と接続手順は docstring）。判定は受信ログ（標準出力と `/log`）で取る。
- 手順（2026-12-04 起票）:
  1. 履歴 ①: `/` → second → BACK → ⟳ → `about:history` が 2 行のまま（Page One・Second Page）
  2. 履歴 ②: BACK で戻った先が gate される並び（`/redir` → 同意ページ）で「今回だけ許可」→ `about:history` の行が増えない
  3. ③「常に画像取得」ON で blacklist 済み URL がサーバに来ない — **今は実機で作れない**: blacklist を作る UI が無く（T-11）、`debuggable` でないので state ファイルにも書けない。host と Android のテスト（wire で assert）では固定済み。T-11 で UI ができてから実機で確かめる
  4. 回帰（T-04/T-05 で触った経路）: `/set` → `about:cookies` で 127.0.0.1 を Deny → 再訪で受信ログの cookie が `-`／`about:network` の再送（nocookie）で受信ログに cookie 無しの再送が 1 行／`/two` で画像タップ → その 1 枚だけ受信／ブックマーク追加・削除・履歴全消去（2 段）が一覧に反映し、force-stop 後も残る
  5. 判別力: 1. を `navigate_reload` の record=false だけ戻した APK で踏み、履歴が 3 行になることを確認
- 受入: ①手順 1・2・4 の各項目の合否が受信ログか画面で取れている ②手順 5 で revert APK が落ちる ③手順 3 は T-11 へ承継したことが本文にある
- 実測 2026-12-05（KYV43・Android 7.1.2・USB 接続。ネットワーク ADB の `10.88.115.107:5555` は時間切れで繋がらず。APK は commit `22dd85a` のコード）:
  - 接続: 端末は機内モードで Wi-Fi も無いので、ネットは gnirehtet（`brew install gnirehtet`・ADB 経由の逆テザリング・初回だけ端末で VPN 許可を**指で**押す＝adb の tap は効かない）で Mac から共有。T-09 自体は `adb reverse tcp:8099` だけで足りる
  - 署名: 端末に入っていた APK と `android/debug.keystore` の署名が違い上書きできなかった（`INSTALL_FAILED_UPDATE_INCOMPATIBLE`）。user 了承の上で uninstall → install（端末内の state は消えた）
  - 手順 1 ✅: 受信ログ `GET /second` → BACK で `GET /` → ⟳ で `GET /`。`about:history` は 2 行（Page One・Second Page）のまま
  - 手順 2 ✅: `/redir` の並びでは BACK 先が着地先 `/landing`（同一 site＝gate が立たない）になり作れなかった。検証サーバに `/flip`（`/arm` の後だけ cross-site 302）を足し、`/flip` → second → `/arm` → BACK で同意ページ → 「今回だけ」。受信ログ `GET /flip`（BACK）→ `GET /flip`・`GET /landing?utm_source=verify&keep=1`（決定後の再ナビ）。履歴は前後とも 3 行（Second Page・Flip・Page One）で Landing が増えない
  - 手順 4 ✅: cookie は Deny 前 `cookie=sid=1` → Deny 後 `cookie=-`／`about:network` の「cookie 無しで再送」で受信は 1 行・`cookie=-`／`/two` で画像 1 枚タップ → `GET /img/a.png` の 1 行だけ／ブックマーク追加・削除（1 タップ＝implement/37 の仕様どおり）・履歴全消去（確認ページ「9 件…元に戻せません」→ 消す）が force-stop 後も保たれた
  - 判別力 ✅: `navigate_reload` の record を true に戻した APK で手順 1 → 履歴 3 行（Page One が 1 行増える）。`handle_egress_decision` の record を true に戻した APK で手順 2 → Landing が 1 行増える（3 → 4 行）。どちらも修正入りの APK を入れ直して終えた
  - 気づき（不具合ではない）: 履歴の時刻は UTC 表示（implement/37 §8.3 の仕様どおり）。画面が 15 秒で消灯し、消灯中の tap は黙って落ちる（検証中は `screen_off_timeout` を延ばした）。アドレスバーへの `adb shell input text` は日本語 IME（iWnn）が変換してしまうので、about: ページは ≡ パネルから開く
- SoT: implement/37 §8・handoff

### 〔元の節〕機能（handoff 2026-08-29 §5 の残）

#### T-10 host follow-up

- status: `done`（2026-12-05・T-24〜T-27 に分けた）
- archived: 2026-12-12
- blockedBy: `—`
- order: 10
- 本文: 後続 hop の spec のログ化／same-site 再付与の enforce／内部ページの `#` アンカー／内部ページを履歴（戻るスタック）に積まないかの検討。着手時に個別タスクへ分ける。
- 受入: 着手時に分けたタスクごとに書く
- SoT: architecture/02 §6.4・04_backlog（roadmap/23・24 は撤去済み）
- 結果 2026-12-05: T-24（後続 hop のログ）・T-25（内部ページの `#` アンカー）・T-26（内部ページと戻るスタック）・T-27（same-site の redirect で外した cookie が付け直る件）に分けた

#### T-24 redirect の後続 hop で送ったものを通信ログに残す

- status: `done`（2026-12-05）
- archived: 2026-12-12
- blockedBy: `—`
- order: 10
- 本文: `RequestRecord` は最初の hop の spec しか持たず、redirect の 2 hop 目以降に何を送ったか（same-site で jar から付け直った cookie・egress が剥がした後の query）が `about:network` で見えなかった。代わりに「原則 egress guard が抑止」という推測の文言で開示していた。
- 受入: ①後続 hop の記録が wire に出したバイト列と一致（fetchmin のテスト）②`about:network` が hop 順に URL・cookie・param を出し、推測の文言を出さない（pagemin のテスト）③再送リンクは最初の hop だけ ④`tools/check.sh` 通過
- SoT: architecture/02 §6.4
- 結果 2026-12-05: `RequestRecord.later_hops`（hop 順・最大 `MAX_REDIRECTS` 件）を足し、fetchmin の観測者を全 hop を控える `SpecCapture` に替えた。httpmin は wire へ書く直前の spec を観測者に渡すので、strip 後・再付与込みの実送出が残る。`about:network` は「hop N: URL」と、その hop の cookie・param を並べる
- 実測 2026-12-05: fetchmin `log_later_hops_match_wire`（3 hop・hop 2 は same-site で `sid=1` が付け直り・hop 3 は cross-site で `utm_source` を strip）で記録と wire が byte 一致。pagemin `network_page_lists_later_hop_sends` 通過

#### T-25 内部ページの `#` アンカー

- status: `done`（2026-12-05）
- archived: 2026-12-12
- blockedBy: `—`
- order: 22
- 本文: `about:` の内部ページは基底 URL として parse できないので、同一ページ内のアンカー（`#foo`）が効かない。`make_link` が生の `final_url` を持たないので、署名の変更が要る（04_backlog「内部ページの拡張」①）。内部ページは今のところ短く、困っている画面は無い。長い内部ページ（通信ログなど）に目次を付けるときに一緒にやる。
- 受入: `about:` の内部ページで `<a href="#id">` が `anchor_y` 付きの LinkArea になる（両 shell は `anchor_y` でスクロールするので shell の変更は要らない）
- SoT: architecture/01 §7・04_backlog
- 結果 2026-12-05: `make_link` に生の `final_url` を渡し、基底がパースできず `about:` で始まるページでは href に `final_url`（fragment を除く）を載せた。それ以外のパース不能は今までどおり落とす。テスト `internal_page_anchor_links_resolve`。目次を付ける長い内部ページはまだ無い

#### T-26 内部ページを戻るスタックに積むか

- status: `done`（2026-12-05・今のまま積む）
- archived: 2026-12-12
- blockedBy: `—`
- order: 10
- 本文: `about:network`・`about:history` などの内部ページを開くと、host・Android とも通常のページと同じく戻るスタックに積む。積まないようにするか検討した。
- 受入: 判断と理由が本文にある
- SoT: 本台帳
- 結果 2026-12-05: **今のまま積む**（判断は自分でした。挙動を変えないので裁定を待たない）。理由: ①Firefox・Chrome も `about:` ページを履歴に積み、戻るで元のページへ帰れるのが利用者の期待どおり ②積まないと「通信ログ → 再送 → 戻る」で一覧へ帰れない ③egress の同意画面はすでに積んでいない（host は `show_egress_consent` が overlay に置くだけ）。履歴の消去の確認ページ `about:history-clear` は通常の遷移として積まれるが、戻ると履歴一覧へ帰れるのでこれも今のままでよい。閲覧履歴（`about:history`）に内部ページを残さないのは既存どおり（`navigate_records_history_but_not_internal_pages`）

### 〔元の節〕標準適合（2026-12-04 起票）

出所: 2026-12-04 の見直し。DEVELOPMENT §1「spec カバレッジは現役・安定を先に」と roadmap/19 §4 は**どの spec を参照するか**を決めているが、**どこまで適合しているかを測る手段**が repo に無い。各 crate の doc は「〇〇のサブセット」と宣言するだけで、範囲の内側で何割通るか・範囲の外を踏んだとき安全に倒れるかは、手書きの単体テストしか根拠が無い。ブラウザの標準には**公開の適合テスト集**があるので、それで測る。

| 領域 | crate | 参照 spec | 公開テスト集（ライセンス） |
|---|---|---|---|
| URL | urlmin | WHATWG URL（主要ブラウザの実装基準）／RFC 3986（現行の宣言） | WPT `url/resources/urltestdata.json`（BSD-3-Clause） |
| 文字コード | charsetmin | WHATWG Encoding（label 表・Shift_JIS/EUC-JP の decoder） | WPT `encoding/`（`legacy-mb-japanese/` ほか・BSD-3-Clause） |
| HTML パース | html | WHATWG HTML §13.2（tokenizer・tree construction） | html5lib-tests `tokenizer/`・`tree-construction/`（MIT） |
| HTTP キャッシュ | fetchmin | RFC 9111 | httpwg cache-tests（BSD-3-Clause） |
| Cookie | fetchmin | RFC 6265（bis） | WPT `cookies/`（http-state の後継・BSD-3-Clause） |
| CSS・レイアウト | css・style・layout | CSS 2.1 | W3C CSS 2.1 test suite・Acid1/Acid2（reftest） |
| TLS | hal-host・hal-android | RFC 8446・証明書検証（RFC 5280） | badssl.com の負例ホスト群 |

共通の規律:
- テスト集は**宣言したサブセットで分母を切る**。範囲外のケースは「通らなくてよい」が「panic せず・安全側に倒れる」ことは測る（鉄律＝壊れた入力で落ちない）。範囲の切り方（除外の規則）は測る前に書く。
- 結果は**一致率（分子/分母）**で `実測` 行に書く。率そのものを上げることは目的にしない。落ちたケースから、現役サイトに効くもの・安全に効くものを起票する。
- テスト集を repo に取り込むか（vendor）・実行時に取りに行くかは T-15 で決める。決まるまでは scratchpad の写しで測る。

#### T-17 urlmin を WPT の URL テストで測る（RFC 3986 と WHATWG URL の差を洗う）

- status: `done`
- archived: 2026-12-12
- blockedBy: `—`
- order: 11
- 本文: urlmin は RFC 3986 のサブセットだが、主要ブラウザとサーバ側の多くの URL ライブラリは WHATWG URL に従う。両者は `\` の扱い・前後の空白と制御文字の除去・host の正規化（大文字・末尾 `.`・数値 IPv4 の別表記）・既定 port の省略・percent-encode の集合で異なる。**host の解釈がずれると egress/cookie/site policy の判定先がずれる**ので、安全の面でも測る価値が高い。`urltestdata.json` の各ケース（input・base → href と各成分、または failure）を urlmin に通し、一致・不一致・範囲外を分類する。
- 受入: ①全ケースを分類した表（一致・不一致・範囲外・panic）②panic 0 ③不一致のうち host 成分に関わるものの一覧と、それぞれ「直す／WHATWG に寄せない理由」の判断 ④直すものは起票
- SoT: architecture/01 §7（宣言の更新）・本台帳
- 範囲の切り方（測る前に固定）: base・input・期待 href の scheme がすべて http/https/file（base 無し・scheme 無しの input は可）。fragment だけの input は契約（クリック無視）ゆえ範囲外。比較は fragment を除いた href と host 成分。
- 結果 2026-12-04: 安全に効き、かつ RFC 3986 と WHATWG URL が一致して定めるものを直した（`architecture/01 §7` に契約を追記・closure `url-conformance`）。
  - userinfo を host に含めていた（`http://good.com@evil.com/` の host が `good.com@evil.com`）→ 捨てる。接続は DNS 失敗で閉じていたが、policy・cookie・表示の判定先がずれていた
  - 数値形式の IPv4（`0x7f.1`・`2130706433`・`127.1`）が名前扱いだった → dotted-quad に正規化・不正なら拒否。OS の resolver は 127.0.0.1 として繋ぐので、per-host policy を別表記で迂回できた
  - 範囲外の port（`:65536`）が `None` に落ちて**既定 port へ黙って繋いでいた** → 拒否
  - 絶対 URL の path の dot-segment を除いていなかった・相対解決では逆に空セグメント（`//`）まで潰していた → RFC 3986 §5.2.4 どおりに直した（Wayback 形式の `/web/2020/https://…` が壊れない）
  - 既定 port を省いていなかった・空の port を host に含めていた → 直した
- 実測 2026-12-04（WPT `27bce59` の urltestdata.json・915 件・範囲外 323 件を除く 592 件）: 修正前 一致 145・正しく拒否 57（計 202）→ 修正後 一致 173・正しく拒否 104（計 277）。panic 0。修正で一致から外れたのは 8 件で、全部 userinfo を含む期待 href（host は一致・資格情報を捨てる意図どおり）。単体テストは WPT の期待値から 4 件（18 件中）。`tools/check.sh` 全通過
- 残る不一致 315 件の内訳: file: の細部（Windows ドライブ文字など）99・host の Unicode/percent（IDNA・禁止文字）78・IPv6 リテラル 33・path/query の percent-encode 集合 26・scheme の後の `/` の数の寛容（`http:example.com`）22・userinfo を捨てる（意図）22・`\` を `/` 扱い 12・その他 19・空の参照/空の query 4。採否は T-22 へ

#### T-22 URL と文字コードの WHATWG 寄せの採否を決める（T-17・T-18 の残り）

- status: `done`
- archived: 2026-12-12
- blockedBy: `—`
- order: 15
- 本文: T-17 で直さなかった差。主要ブラウザは WHATWG URL に従うので、寄せるほど実サイトで同じ URL に着く。一方で urlmin の契約（RFC 3986 サブセット）を広げることになる。おすすめを付ける。
  1. **`\` を `/` として扱う**（http/https）: 実ページの href に混ざることがある。今は同一 host の path として解決されるので安全側。**おすすめ: 寄せる**（小さい・全ブラウザ共通）
  2. **非 ASCII の path/query を percent-encode する**: 今は UTF-8 のまま wire に出している（RFC 9112 の request-target は ASCII のみ）。バイト列は同じなので多くのサーバは通る。**おすすめ: wire に出す直前（httpmin の request line）だけで encode し、`Url` の表示は日本語のまま**にする（アドレスバーと履歴が `%E6…` にならない）
  3. **IDNA（日本語ドメイン→punycode・全角英数と `。` の正規化）**: `日本語.jp` に繋がらない。UTS #46 の表が要り、no_std の容量予算に効く。**おすすめ: backlog に起票し、表の大きさを見てから決める**
  4. **空の参照（`href=""`）を基底に解決する**: 今は契約で「クリック無視」。ブラウザは同じページを再読込する。**おすすめ: 今の契約のまま**（誤タップで再取得しない方が軽量ブラウザに合う）
  5. **IPv6 リテラル**: roadmap/02 の既知の非対応。backlog のまま
  6. **scheme の後の `/` の数の寛容**（`http:example.com`）・**host の禁止文字の拒否**（`%`・`[` など）: 実サイトでまれ。後者は拒否しても安全側なので、1 と一緒に入れてよい
  7. **charset 宣言の無い文書の fallback**（T-18）: 今は UTF-8 固定。日本語環境のブラウザは Shift_JIS 系に倒すか自動判定する。**おすすめ: UTF-8 として不正なバイト列が出たら Shift_JIS/EUC-JP を試す最小の判定を backlog に起票**
  8. **ISO-2022-JP・windows-1252** は宣言済みの範囲外のまま（label で来ても UTF-8 として読む）。**おすすめ: backlog のまま**
- 受入: 1〜8 の各々に採否が書かれ、採るものは起票されている
- SoT: architecture/01 §2・§7・roadmap/04_backlog
- 裁定 2026-12-04: user「おすすめで行きましょう」＝1〜8 すべておすすめどおり
- 結果 2026-12-04: 1（`\` を `/`）と 6 の後半（host の禁止文字の拒否）を urlmin に、2（非 ASCII は wire でだけ encode）を httpmin の `to_wire` に入れた。3（IDNA）・5（IPv6）・7（宣言の無い文書の推定）・8 は backlog の「標準適合の残り」行。4（空の参照）は今の契約のまま。6 の前半（`http:example.com` の寛容）は採らない（実サイトでまれ）。契約は architecture/01 §7
- 実測 2026-12-04: WPT 範囲内 592 件で期待どおり 277 → 387。新たに外れた 4 件は IPv6 リテラル（以前も DNS に `[2001::1]` を名前として流して失敗していた＝拒否に変わっただけ）。単体テスト 3 件追加

#### T-18 charsetmin を WHATWG Encoding と WPT で測る

- status: `done`
- archived: 2026-12-12
- blockedBy: `—`
- order: 12
- 本文: 検出の入口（HTTP の charset・`<meta>`）は **label 文字列**で来る。WHATWG Encoding の label 表（`sjis`・`x-sjis`・`windows-31j`・`ms932`・`csshiftjis`・`x-euc-jp` など）をどこまで受けるか、未知の label で UTF-8 fallback に倒れるかを測る。decoder は WPT `encoding/legacy-mb-japanese/` の期待値（不正バイト列の U+FFFD 置換の位置と個数を含む）と突き合わせる。
- 受入: ①Shift_JIS・EUC-JP の label 全件の受否表 ②decoder の一致率（分母＝範囲内のケース）③不一致の分類と起票
- SoT: architecture/01 §2・本台帳
- 測り方: WPT `encoding/legacy-mb-japanese/` は index から期待値を作る形式なので、同じことを直接した。WHATWG の `index-jis0208.txt`（2024-09-18 版）と Encoding Standard の decoder アルゴリズムを Python で書き写した参照 decoder で、全 1 バイト（256）・全 2 バイト（65,536）・lead 域＋任意＋`A`（32,768）の列の期待値を作り、`charsetmin::decode` と突き合わせた。EUC-JP の `0x8F`（JIS X 0212）始まりの 544 件は宣言済みの範囲外として除いた。
- 結果 2026-12-04:
  - **文字の割り当ての差は 0**（正しいバイト列はすべて一致）
  - 差はエラー処理だけだった: Shift_JIS は未定義の 2 バイトの trail が ASCII のとき**その英字を消していた**（1,820 件）。EUC-JP は非 ASCII の不正 trail で FFFD を 2 つ出していた（6,522 件）→ WHATWG どおりに直した
  - label: WHATWG の表のうち `csshiftjis`・`ms_kanji`・`cseucpkdfmtjapanese`・UTF-8 の別名 4 つが無く、UTF-8 fallback に落ちていた → 足した（`architecture/01 §2`・closure `charset-conformance`）
- 実測 2026-12-04: Shift_JIS 98,560/98,560・EUC-JP 98,016/98,016 一致（修正前 96,740・91,494）。単体テスト 3 件追加。`tools/check.sh` 全通過
- 残（採否は T-22 の 7・8）: ①**宣言の無い文書の fallback**。WHATWG はロケール依存で、日本語環境のブラウザは Shift_JIS 系に倒す（実際は自動判定）。こちらは UTF-8 固定なので、charset 宣言の無い古い日本語ページが化ける。おすすめ: UTF-8 として不正なバイト列が出たら Shift_JIS/EUC-JP を試す最小の判定を backlog に起票 ②**ISO-2022-JP・windows-1252（西欧）**は宣言済みの範囲外のまま。label で来ても UTF-8 として読むので化ける

#### T-16 html を html5lib-tests で測る

- status: `done`
- archived: 2026-12-12
- blockedBy: `—`
- order: 13
- 本文: html は「WHATWG の完全なエラー回復は求めない」と宣言している。tokenizer テスト（状態遷移・文字参照・属性）と tree-construction テスト（暗黙の終了・入れ子の修復）を通し、**範囲内の一致率**と、範囲外で panic・無限ループ・巨大メモリを起こさないこと（roadmap/19 の資源予算）を測る。範囲外の切り方（`<script>` の扱い・foreign content・template など）を先に書く。
- 受入: ①tokenizer・tree-construction それぞれの一致率 ②panic・時間超過 0 ③現役サイトで効く不一致（例: 暗黙の `</p>`・テーブルの foster parenting）の起票
- SoT: architecture/01 §2・本台帳
- 範囲の切り方（測る前に固定）: `<script>`（中身を捨てる契約）・foreign content（svg/math）・template・frameset・RCDATA/RAWTEXT 要素（textarea/title/xmp/plaintext/iframe/noembed/noframes/noscript）・CDATA を含むケース、tokenizer の Data state 以外の初期状態・`doubleEscaped`、tree の `#document-fragment`・`#script-on` は範囲外。tree は html/head/body を外して子を持ち上げ、DOCTYPE と空白だけの Text を落として比較（このパーサは html/head/body を補わない契約）。tokenizer は private なので、計測側がソースを `#[path]` で取り込んだ（repo は無改変）。
- 結果 2026-12-04: 実サイトの表示に効き安く直せる 4 点を直した（`architecture/01 §2`・closure `html-conformance`）
  - `<?xml version="1.0"?>` で始まる XHTML 文書で、宣言が**本文に文字として出ていた** → 捨てる
  - タグ名を英数字で切っていた → カスタム要素 `<my-app>` が要素 `my`＋属性 `-app` に割れていた
  - `<pre>` 直後の改行を捨てず、コードの先頭に空行が出ていた
  - 数値参照 `&#146;`（’）・`&#150;`（–）など 0x80–0x9F を制御文字にしていた（Word 由来の古いページで化ける）。0・範囲外・桁あふれも WHATWG どおり U+FFFD に
- 実測 2026-12-04（html5lib-tests `c5495c5`・WPT `27bce59`）: tokenizer 範囲内 6,696 件で 一致 4,193 → 4,301。tree 範囲内 992 件で 一致 455 → 500。ケース単位で悪化 0・改善 145。panic 0・200ms 超 0。単体テスト 4 件追加。`tools/check.sh` 全通過
- 残る不一致: tokenizer は名前付き参照 2,232（`namedEntities.test` の表全件）・その他 147・タグ名の細部 16。tree は html の外のコメント位置など 145・table（foster parenting・暗黙 tbody）124・書式要素の修復（adoption agency）66・ブロックと `<p>` の暗黙クローズ 51・名前付き参照 30・head 内要素 24・select 21・リスト 12・その他 19。採否は T-23 へ

#### T-23 HTML パーサの WHATWG 寄せの採否を決める（T-16 の残り）

- status: `done`
- archived: 2026-12-12
- blockedBy: `—`
- order: 16
- 本文: T-16 で直さなかった差。architecture/01 §2 は「WHATWG の完全なエラー回復は求めない」と宣言しているので、寄せるかは表示への効き目と容量で決める。おすすめを付ける。
  1. **名前付き文字参照**: 今は 6 個だけ。`&copy;`・`&hellip;`・`&mdash;`・`&raquo;`・`&yen;`・`&rarr;` などが**文字のまま表示される**。WHATWG の表は 2,231 個で、名前と code point の表にすると数十 KB。**おすすめ: 実サイトでよく出る 100〜250 個に絞って入れる**（全件は容量の割に効かない）。`;` 無しの旧形式（`&nbsp`・`&copy`）もこのとき一緒に
  2. **table の foster parenting と暗黙の `<tbody>`**（124 件）: `<table>` 直下の文字や要素が表の前に出ない。レイアウトの table 実装の前提に関わる。**おすすめ: 暗黙の tbody だけ先に入れ、foster parenting は実サイトで崩れを見てから**
  3. **書式要素の入れ子の修復（adoption agency）**（66 件）: `<b><p>x</b>y</p>` のような誤った入れ子で太字の範囲がずれる。アルゴリズムが大きい。**おすすめ: backlog**
  4. **`<p>` の暗黙クローズの対象を WHATWG の全リストへ**（51 件の一部）・`<button>`・`<li>` の入れ子: 表の追加だけで済むものが多い。**おすすめ: 入れる**（安い）
  5. **html の外のコメント位置・head 内要素の移動**（169 件）: 描画に出ない。**おすすめ: 対応しない**
- 受入: 1〜5 の各々に採否が書かれ、採るものは起票されている
- SoT: architecture/01 §2・roadmap/04_backlog
- 裁定 2026-12-04: user「おすすめで行きましょう」＝1〜5 すべておすすめどおり
- 結果 2026-12-04: 1（名前付き参照を HTML 4.01 の集合＋旧形式へ・`entity_table.rs` は WHATWG `entities.json` から生成・`lang`/`rang` は WHATWG の値）・2 の前半（暗黙の tbody/tr）・4（`<p>` を閉じる要素の全リスト・button scope・`<li>`/`<dd>`/`<dt>`・`<button>`）を入れた。2 の作業中に、`</td></tr>` を省いた表で**次の行が前のセルの中に入れ子になる**既存の不具合を見つけ、同じ「in table」規則で直した。2 の後半（foster parenting）と 3 は backlog、5 は対応しない。契約は architecture/01 §2
- 実測 2026-12-04: tokenizer 4,301 → 4,680・tree 500 → 583（範囲内 6,696・992）。前回比でケース単位の悪化 0・改善 461。単体テスト 5 件追加

#### T-21 TLS の負例を badssl.com で確かめる（host・実機）

- status: `done`（2026-12-05）
- archived: 2026-12-12
- blockedBy: `—`
- order: 14
- 本文: 期限切れ・host 名不一致・自己署名・未知のルート・失効・弱い鍵/古いプロトコルの各ホストへ繋ぎ、**全部拒否する**ことを確かめる（rustls の既定に任せている前提の確認）。拒否したときに shell がどう表示するかも見る。実機は T-09 の後に同じ手順で行う。
- 受入: host で負例ホスト全件が接続拒否・正例（`badssl.com` 本体など）が接続成功。実機は T-09 後に同じ表を埋める
- SoT: roadmap/02（TLS）・本台帳
- 結果 2026-12-04（host・`hal_host::HostNet` から直接・badssl.com の負例 25・正例 11）:
  - **負例 25 件中 24 件を拒否**（期限切れ・host 名不一致・自己署名・未知のルート・中間証明書の欠落・SHA-1 中間・RC4・3DES・NULL・DH 480/512/1024・既知の不正ルート 6 種・TLS 1.0/1.1）
  - 接続したのは `revoked`（失効した証明書）の 1 件。**失効を確認していない**（rustls の既定・curl の既定も同じく接続する）
  - 正例 11 件中 9 件に接続。`sha384`・`sha512` は curl でも検証に失敗する＝badssl.com 側の証明書の不備で、こちらの問題ではない
  - 初回はタイムアウトが多発したが badssl.com 側の遅延（同じ時間帯に curl もタイムアウト）。タイムアウトだけ 2 回まで再試行して取り直した
  - 表示: host は「通信エラー: Tls」、Android はエラーコード -3。**拒否の理由（期限切れか host 名不一致か）が利用者に分からない**
- 結果 2026-12-05（実機・KYV43 の legacy_brother で各 URL を `am start` で開き、logcat の `AndroidNet::fetch` の結果を拾う。ネットは gnirehtet で Mac から共有＝経路は host と同じ）:
  - **負例 25 件中 24 件を拒否**（`fetch error=Tls`）。接続したのは host と同じく `revoked` の 1 件だけ
  - 正例 11 件中 9 件に接続。`sha384`・`sha512` は host・curl と同じく失敗（badssl.com 側の不備）
  - 表示: 拒否は navigate のエラーコード -3（Tls）。理由は host と同じく分からない（backlog「標準適合の残り」）
  - 巡回の途中で `no-common-name` が「接続」と出たが、logcat の消去が間に合わず直前の `revoked` の行を拾った読み違いだった。URL で絞って単独で取り直すと拒否（証明書は 2020-06-22 に期限切れ・curl も期限切れで拒否）。巡回スクリプトは scratchpad の使い捨てで repo には置いていない
- 見つけたこと（起票は T-15 の表と一緒に判断）: ①失効確認（OCSP/CRL）をするか。軽量ブラウザとして通信が増える・Chrome も OCSP を常用しない。**おすすめ: しない**（理由を architecture/02 に書く）②TLS エラーの理由を表示するか（rustls のエラー種別を `NetError` に載せる必要がある＝hal 契約の変更）③rustls を 0.23.48 以上に上げると `rustls::crypto::ring::default_provider` が非推奨（耐量子の鍵交換が無い）になる。上げるときに provider の選び方を見直す
- 裁定 2026-12-04（おすすめどおり）: ①失効確認はしない（理由を architecture/02 §3 に書いた）。②TLS エラーの理由の表示・③rustls 更新時の provider は backlog の「標準適合の残り」行。計測器は `tools/conformance/src/bin/tls.rs`（`bash tools/conformance.sh --tls`）

#### T-15 適合の測り方を roadmap に起票し、テスト集の取り込み方を決める

- status: `done`
- archived: 2026-12-12
- blockedBy: `—`
- order: 17
- 本文: T-16〜T-18・T-21 の結果をまとめ、領域ごとの「参照 spec・宣言したサブセット・一致率・既知の不一致」を 1 枚の表にした roadmap doc を起票する。テスト集を repo に vendor するか（ライセンスは MIT/BSD-3 で可・サイズとリポジトリの肥大が論点）、`tools/` のスクリプトが版を固定して取りに行くか、`tools/check.sh` に入れるか（入れるなら一致率の下限を gate にする）を決める。**どれにするかは user が決める**。
- 受入: roadmap doc があり、表が T-16〜T-18・T-21 の実測と一致する。取り込み方の決定が DEVELOPMENT か roadmap に書かれる
- SoT: roadmap（新規）・DEVELOPMENT
- 決定 2026-12-04（user「おすすめで」を受け、おすすめを示していなかったこの項は次の案で実装）: テスト集は **vendor しない**（WPT の tree テストだけで数 MB・ライセンス表記が増える）。計測器を `tools/conformance/`（本体 workspace の外・lock は本体と同じ版にそろえた）に置き、`tools/conformance.sh` が**版を固定して** `.data/`（追跡しない）へ取り、下限と比べる。ネットワークが要るので `tools/check.sh` には入れない
- 結果 2026-12-04: roadmap/25 を起票（領域ごとの表・測り方の規律・採った判断・残り）。DEVELOPMENT への吸収は運用が安定してから（roadmap/25 の昇格先予約）
- 実測 2026-12-04: `bash tools/conformance.sh` が全下限以上で exit 0。urlmin の数値 IPv4 正規化を一時的に外すと 387 → 336 で exit 1（下限が働くことを確認・元に戻した）

#### T-19 HTTP キャッシュと Cookie を httpwg cache-tests と WPT で測る

- status: `done`（2026-12-05）
- archived: 2026-12-12
- blockedBy: `—`
- order: 19
- 本文: どちらもテスト用サーバを立てて UA 側の振る舞いを観測する形式。fetchmin は host で単体の connector を差し替えられるので、テストサーバの応答を再生する harness を作れば実機なしで測れる。RFC 9111・6265 のうち実装した範囲で一致率を出す。
- 受入: 範囲内の一致率と不一致の分類・起票
- SoT: roadmap/25 §1・`tools/conformance.sh`（roadmap/06 は architecture/02 §5 へ昇格済み）
- 結果 2026-12-05:
  - 計測器: `tools/conformance/src/bin/cache.rs`（cache-tests のサーバ `handle-test.mjs` を模擬 Connector として再現し、模擬時刻で fetchmin の `fetch` を回す。判定の種類と依存は `results.mjs` に合わせた）と `cookies.rs`（http-state の parser テスト）。cache-tests の定義は JS なので `export_cache_tests.mjs`（node）で JSON にする。`conformance.sh` に組み込み、下限を固定した
  - Cookie は WPT の `cookies/` を使わなかった（大半が `document.cookie` と fetch を使う JS のテストで、このブラウザでは走らない）。代わりに http-state の parser テストを使った
  - 直したもの（fetchmin）: ①HTTP の日付を 3 形式だけ受ける（Cookie 用の寛容な解析で、不正な Expires を未来と読んでいた・required 8 件）②delta-seconds の桁あふれを 2^31 に・Age はリストの先頭・不正は無視（required 3 件）③保存時の年齢に apparent_age を入れる（check）④空の Cookie Path が前の Path を上書きする（http-state PATH0030）。計測器の誤り 1 件（キャッシュから返した要求の「前の応答ヘッダ」）も直した
  - 残り: required の 1 件は、範囲外にした「ヘッダの保持」テストへの依存で不合格になるもの。optimal の 9 件（200 以外の heuristic キャッシュ 8・stale-while-revalidate 1）は 04_backlog「標準適合の残り」⑧へ。check（挙動の観察）は合否ではない
- 実測 2026-12-05: Cookie 214/214（修正前 213）・optional 4/4・panic 0。HTTP キャッシュ required 67/68（修正前 55）・optimal 61/74（修正前 57）・check yes 23/56・panic 0。範囲外は cache-tests 480 件のうち 282 件（内訳は計測器の出力）。Expires の解析だけを元に戻すミュータントで required 59 となり、`conformance.sh` が下限割れで失敗することを確かめた。`tools/check.sh` 通過

## 2026-12-12 に掃いた分（2 回目・T-28 の forms-post と昇格の後）

> 元の Task.md の節（`##`）ごとにまとめた。この時点で Task.md の未完了のタスクは無くなった。

### 〔元の節〕機能（handoff 2026-08-29 §5 の残）

#### T-27 same-site の redirect で、外した cookie が jar から付け直る件

- status: `done`（2026-12-12）
- archived: 2026-12-12
- blockedBy: `—`
- order: 11
- 本文: 04_backlog「サイトごとの制御の残り」⑤。T-24 で、付け直った cookie は `about:network` の hop ごとの表示で見えるようになった。
- 判断 2026-12-12（Claude・user 指示「標準を調べて自分で判断できるなら進めて」で T-27-1 を閉じた）: **B＝再送の連鎖では後続の hop も cookie を付けず、応答の Set-Cookie も jar に保存しない。** 根拠は Fetch Standard: 「cookie 無しで再送」は credentials mode "omit" に当たる。redirect は同じ request で main fetch をやり直すので mode は連鎖の全 hop に残り、HTTP-network-or-cache fetch の includeCredentials は各 hop で false になる（Cookie を付けない）。HTTP-network fetch は Set-Cookie の保存を「includeCredentials が true なら」に限る。起票時の推奨 A（保存は続ける）は、再送の応答がログイン中の cookie を上書き・削除して**元のログイン状態を壊し得る**ので採らない（「ログインしていない状態ならどう見えるか」を見る用途で、見ただけで状態が変わるのは逆）
- 受入: ①再送の連鎖で same-site の 2 hop 目に Cookie が付かない（wire で確認）②再送の応答の Set-Cookie が jar に入らない ③通常の閲覧（再送でない取得）の cookie の送受は変わらない ④`tools/check.sh` 通過
- 結果 2026-12-12: `RequestSpec` に `omit_credentials`（Fetch の credentials mode "omit"）を足した。立てるのは Cookie を外す編集（`strip` の `drop_cookies`・`Edit::DropHeader("Cookie")`）だけで、もともと Cookie の無い spec の「そのまま再送」は立てない（区別しないと、cross-site の AlwaysAllow 先へ cookie を運ぶ既存の契約まで変わる）。httpmin `fetch_with` は hop 0 の spec にこれが立っていれば連鎖の全 hop で jar を外す。両 shell は fetchmin の `fetch_spec` を通るので、どちらも同じに変わる。`about:network` の開示文・architecture/02 §6.4 を直した
- 実測 2026-12-12: fetchmin `fetch_spec_nocookie_resend_omits_credentials_on_whole_chain`（hop 2 に Cookie なし・再送の応答の `Set-Cookie: sid=LOGGEDOUT` と `other=2` が jar に入らず、次の通常の取得で `sid=1` が付く）・`fetch_spec_asis_resend_without_cookie_still_uses_jar`・httpmin `dropping_cookie_sets_omit_credentials`。`opts.jar = None` を消す負の対照で前者が落ちる。旧 `fetch_spec_same_site_redirect_readds_cookie` は置き換え、`log_later_hops_match_wire` は omit でない再送に替えて「jar から付けた cookie が記録に出る」を保った
- SoT: architecture/02 §6.4

#### T-11 blacklist の作成 UI（P2 policy-panel の残）

- status: `done`（2026-12-12）
- archived: 2026-12-12
- blockedBy: `—`
- order: 18
- 本文: `add_blacklist_url`／`promotion_suggestions` に production の呼び手が無い。あわせて「ユーザー明示の全取得が blacklist を上書きする」非対称を再判断する（両 shell 対称）。
- 受入: ①両 shell で、表示中のページの画像をブロック・一覧から外す・昇格提案を適用できる（同じ pagemin のページ）②ブロックした URL を自動取得が取らない（wire で確認）③全取得の扱いが裁定どおり ④`tools/check.sh` 通過 ⑤実機でパネルの「ブロック」から操作できる
- SoT: architecture/02 §6.5・roadmap/22
- 状態 2026-12-05: ①②④⑤は済み。③は裁定待ち（T-11-1）。
- 判断 2026-12-12（Claude・T-11-1 を閉じた）: **A＝「全取得」（host の Cmd+I・Android の「全取得」・「常に全取得」の ON 化）は blacklist を守る。1 枚ずつのタップ取得は blacklist に関わらず取る。** 標準の決めは無い（利用者の設定の解釈の問題）。先例の uBlock Origin は、ブロックした要求を利用者が個別に許可するまで一切通さず、「まとめて許可」の操作はフィルタを素通りしない。blacklist は利用者自身の明示の決定で、「全取得」はそれを 1 件ずつ覆す意図までは持たない。1 枚だけ見たいときの逃げ道はタップ取得に残る
  - 作ったもの: 内部ページ `about:blocklist`（`pagemin::blocklist`）。開いた時点のページを対象（host と画像候補）として shell が控え、決定リンク `about:block/<add|remove|promote>/<idx>` の後も控えを使う。shellmin に `remove_blacklist_at`・`apply_promotion`（覆われる `Exact` を消す）を足した。入口は host が Cmd+J、Android がパネルの「ブロック」
  - 一覧ページには「全取得とタップの 1 枚取得はブロックに関わらず取得する」と今の挙動を書いた。裁定で変えたら文言も直す
- 実測 2026-12-05: shellmin `remove_blacklist_at_and_prune`・`apply_promotion_drops_covered_exacts`、pagemin の blocklist 5 件、shell-host `blocklist_links_work_on_host`、hal-android `blocklist_add_is_respected_by_autofetch_on_the_wire`（ブロックした `ads.png` を再起動後の自動取得が取らない）が通過。控えの使い回しを外すミュータントは host のテストが検出（Android は決定後に内部再ナビで戻るので控えを取り直さない）
- 結果 2026-12-12（③）: shellmin に `load_all_explicit`（host の Cmd+I）・`load_images_explicit`（Android のパネルの「全取得」＝node の列）を足し、どちらも blacklist に入った URL を取らない。両 shell はこれを呼ぶだけ。1 枚のタップ取得（`load_image`）は今までどおり取る。`about:blocklist` の説明文を「『全取得』でも取得しない・1 枚だけ見たいときはタップ」に直した。architecture/02 §6.5・roadmap/22 を直した
- 実測 2026-12-12: hal-android `explicit_fetch_all_respects_blacklist_but_tap_does_not`（wire: 全取得で a.png だけ・ads.png はタップで取る）・shellmin `load_all_explicit_respects_blacklist`（file:// は全部取る）。shellmin の除外を外す負の対照で前者が落ちる。実機は未確認（パネルの「全取得」の経路は Rust の `load_images` 1 か所で、Java は変えていない）
- 実測 2026-12-05 実機 KYV43（`bae51b2`〜`53e302e` の APK・検証用サーバ `/two`）: パネルの「ブロック」→ 一覧に a.png・b.png の 2 件 → b.png をブロックすると「ブロック中」になり、一覧に「外す」の行が出る → `/two` で「常に画像取得」を ON にすると、サーバのログは `GET /img/a.png` の 1 行だけ（b.png は取得しない）→ OFF に戻して「外す」で一覧は空。5 段すべて期待どおり

#### T-12 ビューポート描画

- status: `done`（2026-12-12・shell-host の目視は T-30 へ承継）
- archived: 2026-12-12
- blockedBy: `—`
- order: 21
- 本文: 全ページの RGBA（高さ上限 8,192px）をやめ、レイアウトとディスプレイリストまでを全ページで持ち、スクロール位置のまわりの帯だけをラスタライズする。設計は roadmap/26（2026-12-05 起票・2026-12-12 に architecture/01 §6・§8 へ昇格して撤去）。POST・Referer は T-28 に分けた。
- 受入: roadmap/26 §5 の host の検証（帯＝全ページの切り出し・8,192px を超えるページを最後まで描く・既存のテストと reftest の下限）。実機の検証（長いページ・メモリ）は実験機を繋いだときに行う
- SoT: architecture/01 §6・§8（契約）・implement/38（記録）
- 経過 2026-12-05: roadmap/26 §4 の 1〜4 を実装した（paint の帯描画・engine の `layout_page`/`paint_band`・shellmin の帯の置き方・shell-host と hal-android の帯）。host のテスト（帯＝全ページの切り出し・18,000px のページの末尾の帯・worker の帯の依頼）・`tools/check.sh`・reftest 122・APK のビルドは通過。**残り: 実機の確認**（長いページの末尾まで・帯の描き直しの引っかかり・メモリ）と shell-host の目視。実験機を繋いだら行う
- 経過 2026-12-05（独立レビュー）: blocker 0。major 1（shell-host で帯を worker に頼むと、worker が次のナビの取得で塞がる間、今のページのスクロールが白くなる）と minor 2（古い位置の帯が良い帯を上書きする・UI 側の帯の処理にテストが無い）を回収した＝`Page` に画像の `Arc` の写しを持たせ、shell-host は UI が自分の Engine で帯を描く。nit（32 bit での長さの桁あふれ）も直した。残した nit: ①Android で回転の瞬間に古い画面の高さで帯を描くことがある（直後の rerender で直る）②文字のカリングは「baseline の上 2×size・下 1×size」を仮定する（極端に背の高いグリフで帯の境目だけ差が出得る）
- 実機の確認の手順（次に実験機を繋いだとき）:
  1. `bash android/build_apk.sh` → `adb install -r android/legacy_brother.apk`
  2. `python3 tools/device_verify_server.py` を起動し、`adb reverse tcp:8099 tcp:8099` → `adb shell am start -a android.intent.action.VIEW -d http://127.0.0.1:8099/long jp.legacybrother.shell`（`/long` は倍率 2 で 8,192px を超える長いページ・末尾に緑の「END」）
  3. 観測: ①指で末尾までスクロールでき、緑の「END」が出る（切れない）②1 画面以上の速いスクロールで、帯の描き直しの白い帯や引っかかりが目に見えて悪化しない ③先頭の「末尾へ」をタップすると末尾へ飛ぶ ④`adb shell dumpsys meminfo jp.legacybrother.shell` の `TOTAL` と `Graphics`/`Native Heap` を、同じページで旧 APK（Android を帯にする直前の commit `9ec7590` を別の worktree に取り出して `build_apk.sh` で作る）と比べる ⑤回転して戻しても表示が崩れない
  4. shell-host: `cargo run -p shell-host -- http://127.0.0.1:8099/long` で同じ①〜③を目視。加えて、遅いサイトへのリンクを押した直後に今のページをスクロールしても白くならない（レビューの major の回収の確認）
  5. 通ったら roadmap/26 を architecture/01 §6・§8 と roadmap/02 の JNI 契約へ昇格し（⚠️要修正 を外す）、T-12 を done にする
- 実測 2026-12-12（KYV43・ネットワーク ADB・新 APK＝`620e71d` のコード・旧 APK＝`9ec7590`。詳細は implement/38 §4.2）: 手順 3 の ①〜⑤ すべて ✅。①段落 400 の下の「END」まで描ける（旧は「一部のみ表示」で切れる）②フリング直後と 1 秒後で白い帯なし（screencap に 0.3 秒かかるので一瞬の乱れは捉えられない）③「末尾へ」で `anchorY=61858` へ飛ぶ ④同じページで TOTAL PSS 旧 484,874 KB → 新 416,038 KB（Java Heap 71,676 → 37,276 KB）⑤回転して戻しても崩れない。手順 2 の `adb reverse` はネットワーク ADB では通らないので、端末から Mac の LAN の IP へ直接繋いだ。手順 4（shell-host の目視）は画面を見られないので T-30 へ
- 結果 2026-12-12: roadmap/26 を architecture/01 §6（描画モデル）・§8（`layout_page`・`Page`・`paint_band`）へ昇格して撤去した。JNI の受け渡しは roadmap/02 に書いてあった。課題・段取り・as-built・検証は implement/38。コードのコメントの参照を張り替えた
- 見つけたこと: Native Heap の約 339MB は帯と無関係で、フォントの解析の常駐分（小さなページでも同じ）→ T-29

#### T-29 フォントの解析が Native Heap を約 339MB 使う

- status: `done`（2026-12-12）
- archived: 2026-12-12
- blockedBy: `—`
- order: 19
- 本文: Android（KYV43）で、どのページでも Native Heap が約 339MB ある（小さなページ `/second` で 338,848 KB）。`fontdue::Font::from_bytes` が NotoSansCJK（`/system/fonts/NotoSansCJK-Regular.ttc`・65,535 グリフ・18.7MB）の全グリフの輪郭を前もって展開するため。host（64bit）で同じフォントを `from_bytes` するだけで最大 RSS 462MB。Android 4 世代の端末（RAM 512MB〜1GB）では起動できないか、すぐ殺されるおそれがある。帯の描画（T-12）で画素は減ったが、こちらが支配的。
- 受入: ①Android の Native Heap が小さなページで 100MB 未満（目安・今の 339MB から）②描画が変わらない（reftest の一致数が下がらない・既存テスト）③`tools/check.sh` 通過・APK のビルドと実機で日本語が描ける
- SoT: architecture/01 §5（テキストとフォント）
- 経過 2026-12-12: 原因の切り分けまで（host の計測は scratchpad の使い捨て）。対策の選び方はこれから
- 判断 2026-12-12（自分でした。描画結果を変えないので裁定を待たない）: 別のフォントライブラリ（ab_glyph など）へ替えると画素が変わり、reftest や既存の見た目を測り直すことになる。fontdue の改修版を vendor し、`from_bytes` で全グリフを作らず要るたびに 1 つ作るだけにした（ラスタライズのコードは上流のまま）。上流の写しと改修を別の commit にして、差分を `git log -p -- vendor/fontdue` で見られるようにした
- 結果 2026-12-12: `vendor/fontdue`（改修の中身は `vendor/fontdue/LEGACY_BROTHER.md`）＋workspace と `tools/conformance` の `[patch.crates-io]`。上流と並べて比べる道具 `tools/fontdue_compare/`。LICENSE・README に第三者の crate として記載。architecture/01 §5・GLOSSARY `font-lazy-glyphs`
- 実測 2026-12-12: ①KYV43 の `/second` で Native Heap 338,640 → 26,536 KB・TOTAL PSS 396,384 → 84,216 KB（`/long` は 100,733 KB）。フォントを読んでからセッションができるまで 6.1 秒 → 0.2 秒 ②上流と遅延版の `rasterize` の Metrics と画素が 3 本のフォント（NotoSansCJK・Arial Unicode〔glyf〕・Hiragino Sans GB の index 1）× 全 cmap 文字 × 大きさ 6 通りで一致（違い 0）・`tools/conformance.sh` の css_ok 122 は変わらず ③`tools/check.sh` 638 件・警告 0・APK のビルドと実機で日本語の描画とアンカーの移動を確認
- 独立レビュー 2026-12-12: REQUEST_CHANGES（blocker 0・major 1・minor 4・nit 3）→ 全件回収。major＝`tools/conformance` の lock が fontdue 0.9.5 を固定していて patch が効いていなかった（`cargo tree -i fontdue` で確かめ、0.9.3 に揃えた）。minor＝範囲外の cmap の扱いの違いを文書化・比べる道具を repo に・LICENSE に第三者の crate を記載・cache のキーの `bold`（T-31 へ）。nit＝`#![allow(warnings)]` の理由を記録・workspace の `exclude`・バイト列の複製（18.7MB・今は許容）

#### T-31 グリフの cache のキーから `bold` を外す

- status: `done`（2026-12-12）
- archived: 2026-12-12
- blockedBy: `—`
- order: 20
- 本文: paint の `FontCtx` の cache のキーは `(文字, 大きさ×4, bold)` だが、`fontdue::rasterize` は bold を見ない（疑似ボールドは描画側で 1px ずらして 2 回描くだけ）。太字の文字は同じビットマップを 2 回作って 2 回持っている。T-29 のレビューで指摘（cache に無いときの費用が少し増えたので目立つようになった）。
- 受入: ①キーから bold を外しても画素が変わらない（既存のテスト・reftest の一致数）②太字と通常の同じ文字で cache が 1 件になることをテストで固定 ③`tools/check.sh` 通過
- SoT: architecture/01 §5
- 結果 2026-12-12: `FontCtx` の cache のキーを `(文字, 大きさ×4)` にし、`glyph` から bold を外した（`char_advance` の bold は使わない＝疑似ボールドは字幅を変えない）。テスト `measurer_and_cache` に「太字で引いても cache が増えず字幅も同じ」を足した
- 実測 2026-12-12: 見出し・`<b>`・`<strong>`・日本語と英数字を混ぜたページを `render_fixture`（幅 600・倍率 2）で改修前（`e235fc1`）と描き比べ、PNG がバイト単位で一致。`tools/check.sh` 638 件・`tools/conformance.sh` の css_ok 122 は変わらず

#### T-30 shell-host で長いページを目視する（T-12 の残り）

- status: `done`（2026-12-12）
- archived: 2026-12-12
- blockedBy: `—`
- order: 24
- 本文: T-12 の手順 4。Claude はこの端末で画面を見られない（画面収録の権限が無い）。`python3 tools/device_verify_server.py` を起動し、`cargo run -p shell-host -- http://127.0.0.1:8099/long` で ①末尾までスクロールでき緑の「END」が出る ②速いスクロールで白い帯や引っかかりが目立たない ③「末尾へ」で末尾へ飛ぶ ④遅いサイトへのリンクを押した直後に今のページをスクロールしても白くならない（T-12 のレビューの major の回収の確認）。
- 受入: ①〜④の合否を本文に書く
- SoT: implement/38 §4
- 判断 2026-12-12（user 指示「ADB＋screenshot などで自分で確かめて」）: shell-host は Mac の窓なので ADB は使えない。代わりに shell-host に自動操作を足した（`LB_AUTOSHOT=<命令の file>`・`LB_AUTOSHOT_OUT=<dir>`。命令の例は `tools/autoshot/t30_long.txt`。命令は `nav`・`wait_loaded`・`scroll`・`scroll_to`・`click_anchor`・`click_href`・`shot`・`exit`）。`shot` は窓へ出すのと**同じ関数**（`compose_window`）で組んだ画素を書くので、画面収録の権限なしに UI の本当の経路（帯の描き直し・クリック・worker の待ち）を撮れる。④用に検証サーバへ `/slow`（既定 5 秒待って返す）を足した
- 結果 2026-12-12（1800×1400・倍率 2）: ①〜④すべて ✅。①`scroll_to end` で scroll=max=40030・緑の「END」が写る ③`click_anchor`（「末尾へ」）で scroll=40030 へ飛び、「END」が写る ②3000・3000・9000・−7000 px の一気のスクロールの直後に撮って、ページ部の白一色の行の最長は 73 行（段落の間）④`/slow?s=6` を押して読込中（ツールバーに「[読込中]」）の間に 5000・−12000 px スクロールしても描ける（同じく最長 73 行）。**負の対照**: 帯の描き直しを止めた版では、②④の 6 枚がページ部全面白（1340/1340 行）になり、物差しが欠陥を拾うことを確かめた（①③の 2 枚は、初回の移動の結果が遅れて届いて帯が作り直され、負の対照でも白くならなかった＝①③は scroll 値と「END」の写りで判定した）

#### T-32 ブロックの縦マージンの相殺（CSS 2.1 §8.3.1）

- status: `done`（2026-12-12）
- archived: 2026-12-12
- blockedBy: `—`
- order: 12
- 本文: T-20-1 の判断（T-20 の本文）。engine はブロックの縦マージンを足し算で積むので、`p` の段落が続くと間がブラウザの約 2 倍になる。§8.3.1 のうち float・clearance に関わらない部分を入れる: 隣り合う兄弟・親（border・padding・高さの指定が無いとき）と最初/最後の子・空のブロックの上下。負のマージンは「正の最大＋負の最小（絶対値の最大）」。ルート要素（`html`）と、新しい block formatting context を作る箱（table のセル・`overflow` が visible でない箱）は子と相殺しない
- 受入: ①layout の単体テスト（兄弟・親子・空・負・border で止まる）②WPT css/CSS2 reftest の一致数が 122 から増え、`conformance.sh` の下限を上げる③画像の取得前後でレイアウトが跳ねない約束（architecture/01 §9）のテストが通る ④`tools/check.sh` 通過 ⑤architecture/01 §4 に書く
- SoT: architecture/01 §4
- 結果 2026-12-12: `layout` に `Collapse`（相殺中のマージン＝正の最大と負の最小）と `Flow`（置いた中身の下端・まだ相殺できるマージン・入口のマージンを確定した値）を入れ、`layout_children`・`layout_block` が相殺中のマージンを持ち回す形にした。上端の開いた箱は上マージンを子へ持ち込み、最初に中身（行・閉じた箱・表）を置いたところで確定する（border-box の上端＝そこ）。表は兄弟とだけ相殺し、セルの中は BFC。architecture/01 §4・GLOSSARY `margin-collapse`・roadmap/25
- 実測 2026-12-12: layout の単体テスト 6 件を足した（兄弟・負・親子と border で止まる・空の箱の素通り・body と最初の子／html で止まる・表）。`block_stacking_with_margins` の期待値を 27・44 → 22・39 に直した（積み上げ → 相殺）。reftest の一致 122 → **182 / 213**（見込みの最大 61 件のうち 60 件）・panic 0。`conformance.sh` の下限を 182 に上げた。`tools/check.sh`・workspace のテスト（画像の取得前後で跳ねない約束を含む）通過。見本のページ（見出し・段落・リスト・背景つき div・枠つき div）を `render_fixture` で撮り、ページの高さ 513 → 409px・背景つき div はマージンが外へ出て、枠つき div は中に残ることを目で確かめた

#### T-28 フォーム・POST と Referer

- status: `done`
- archived: 2026-12-12
- blockedBy: `—`
- order: 23
- 判断 2026-12-12（Claude・T-28-1 を閉じた）: **A＝GET で送るフォームを先に入れ、POST は SameSite の判定とまとめて次の段で。** GET の送信は HTML Standard の form submission で「action の URL の query を書き換えて navigate する」だけで、`hal::Net` の trait も CSRF の面も変えない。POST は architecture/02 §5.5 の再訪（SameSite・third-party）と「戻る・再読み込みで再送しない」をまとめて入れる必要があり、段を分けた方が検証しやすい
- 判断 2026-12-12（Claude・T-28-2 を閉じた）: **起票時の選択肢のどれでもなく「一般のブラウザの既定（`strict-origin-when-cross-origin`）より常に少なく送る」規則にする**: 同じ origin には URL（fragment と userinfo を除く）・同じサイトの別 origin には origin だけ・別サイトには送らない・https から http へは送らない。redirect の各 hop で、その hop の URL に対して判定し直す。根拠: Referrer Policy の既定は `strict-origin-when-cross-origin`（W3C Referrer Policy §3・Fetch main fetch）。推奨だった A は「同じサイトの別 origin に URL 全体」を送り、既定のブラウザより**多く**渡す場合がある（例: `www.example.jp/news/1?q=…` の path と query が `img.example.jp` へ）。直リンク防止はふつう Referer のホストを見るので origin で足り、自サイトの CSRF 検査も同じ origin の送信なら URL 全体が届く。別サイトに何も渡さないのは「最小送出」（DEVELOPMENT §1.2）どおりで、既定のブラウザより少ない。ページの `Referrer-Policy`・`<meta name=referrer>` は当面読まない（読むなら「より絞る」向きだけを効かせる）
- 承認 2026-12-12（user・T-28-3 を閉じた）: **A＝`hal::Net::fetch_from` の追加を事後承認し、forms-get・referer を architecture へ昇格する**（「推奨で進んでください」）
- 裁定 2026-12-12（user・T-28-4 を閉じた）: **A＝forms-post に推奨の形で進む**。あわせて user 指示「ブラウザーの標準を守ってください。セキュリティ面は、ネットの既存 Project（Chromium・Ladybird）を参考して良い。軽量且つセキュリティー機能を備えているブラウザーにしましょう」。形: `hal::Net` に既定の実装つきの `fetch_request`（未対応の実装は POST を送らない）・`application/x-www-form-urlencoded` だけ（UTF-8）・POST の結果は戻る・再読み込みで再送しない・Cookie の SameSite を RFC 6265bis §5.8.3 どおりに効かせる（属性無しは Lax 相当・None は Secure 必須・Chromium の Lax+POST は §8.8.6 が一時措置とするので入れない）・Origin を Fetch §3.2 どおり GET/HEAD 以外に付ける・redirect の method は Fetch §4.5（301/302 の POST と 303 は GET へ・307/308 は保つ）・body は通信ログ・logcat・キャッシュ・再送に残さない。根拠の調査（Fetch・RFC 6265bis・HTML・Ladybird・Chromium の該当節）は architecture/02 §6.6
- 本文: T-12 から分けた。フォーム部品・GET の送信・POST（`hal::Net` の trait の変更と SameSite の判定）・Referer の送出。設計の枠だった roadmap/27 は 2026-12-12 に architecture/01 §10・02 §6.6 へ昇格して撤去（全文は commit `2ef7767`）。
- 受入: 裁定に沿って closure（`forms-get`・`forms-post`・`referer`）ごとに書く
- SoT: architecture/01 §10・architecture/02 §5.5・§6.6
- 結果 2026-12-12（`forms-get`）: engine・両 shell に GET のフォームを入れた。中身は architecture/01 §10。コード `0ebf5a4`（engine）・`f35f6aa`（host）・`b9c9862`（Android）。あわせて urlmin の `javascript:` などを相対パスとして解決する既存の不具合を直した（`73dea19`）
- 結果 2026-12-12（`referer`）: architecture/02 §6.6 の規則で Referer を送る（hop ごと・ページの中のリンク・フォーム・文書の CSS・画像だけ）。中身は architecture/02 §6.6。コード `6d57c2d`（httpmin・fetchmin）・`303a5d4`（hal・engine・両 shell）
- 実機 2026-12-12（KYV43・Sonnet）: フォーム＝文字入力のダイアログから送信（`GET /search?q=abc&lang=ja&src=form`）・チェックと選択を変えてボタンで送信（`…&exact=on&lang=en&src=form&btn=2`）。Referer＝同じ origin のリンク・画像・フォームは URL 全体、VIEW インテントで開いたページは無し。T-11 の「全取得」がブロックした画像を取らず、単発のタップでは取ることもあわせて確認（ブロックは後で外した）。日本語 IME の初期がかな入力で `input text abc` が「あbc」になったのは端末側の都合
- レビュー 2026-12-12（独立・3 回）: 1 回目 REQUEST_CHANGES（M-1 Enter の送信が既定ボタンを無視＝POST のログインで Enter するとパスワードが URL に乗る・M-2 部品の node が読込中・戻った後に別の文書へ届く・minor 9）→ 回収（`1d6f4cf`〜`33735bc`）。2 回目 REQUEST_CHANGES（R-1 送れなかったときに host の「読込中」が戻らない回帰）→ 回収（`6d5aa98`・修正を戻すと `tools/autoshot/t28_postform.txt` が止まることを確認）。3 回目 APPROVE（nit 1 は 04_backlog「フォームの残り」⑨）。修正後の APK も KYV43 でフォーム・Referer の 5 項目を再確認（PASS）
- 結果 2026-12-12（`forms-post`）: T-28-4 の A の形で POST を入れた（urlencoded・Origin・SameSite・redirect の method・POST のキャッシュ・戻る・再読み込みで再送しない）。中身と規則・根拠は architecture/02 §6.6（engine 側は 01 §10）。コード `5d7e2d6`（httpmin・fetchmin）・`4d6da04`（hal〜両 shell）・`9e434aa`（tools）
- レビュー 2026-12-12（`forms-post`・独立・2 回）: 1 回目 REQUEST_CHANGES（M-1 redirect-tainted origin の Origin が null にならない・M-2 Android が POST の結果を URL で覚えるので同じ URL の GET のページへ戻れない・M-3 httpmin の配線の改悪で落ちるテストが無い・minor 6・nit 2）→ 回収（`b721971`・`46c3b01`。改悪 8 種がそれぞれテストを 1 本落とすことを確認）。2 回目 APPROVE（残りの nit は 04_backlog「フォームの残り」⑭⑮・Nit-3 は §3.1 に記載）
- 実機 2026-12-12（`forms-post`・KYV43・Sonnet・2 回）: ログインの POST（body・Origin・Content-Type）→ 303 → GET（`lax=1; strict=1`・Secure の無い `SameSite=None` は捨てた）、307 で method と body を保つ、⟳ で再送せず知らせ、戻るで再送しない、自分自身へ POST するフォームから戻ると GET のフォーム、履歴の二重積みなし。すべて PASS。別サイトの SameSite（`/xsite`）は host の autoshot でだけ確認（ネットワーク ADB で `adb reverse` が使えず、端末から 2 つのサイトを作れない＝04_backlog ⑪）
- 昇格 2026-12-12（T-28-3 の A）: forms-get・forms-post・referer を architecture/01 §10（§8 の API）・02 §2・§5.5・§6.1・§6.6 へ書き、roadmap/27 を撤去。GLOSSARY・roadmap/README・04_backlog（「SameSite 判定・third-party 制限」行を消し、「サイトごとの制御の残り」④を済に）とコードのコメントの参照を付け替えた
- 残り: フォームの残り（04_backlog）

### 〔元の節〕判断待ち

作業は済んだ（`done`）が、user の裁定が `pending-decision/` に残っているタスク。裁定が出たら本文に書き、file と `pending:` 欄を消してから Task-Archive へ移す。

#### T-13 ライセンスの扱いを決める

- status: `done`
- archived: 2026-12-12
- blockedBy: `—`
- order: 13
- 本文: README は「MIT」だが LICENSE ファイルが無い。`docs/reference/uBlock-master`（1049 ファイル・GPLv3）が commit されている。公開・配布するなら LICENSE を置き、uBlock の扱い（取り除いて参照リンクにする／残して扱いを明記する）を決める。DEVELOPMENT §2.1 では `design/reference/` が外部素材の置き場で、`docs/reference/` は routing に無い。
- 受入: user の裁定が本文にあり、それに沿って LICENSE と配置が直っている
- SoT: README・DEVELOPMENT §2.1
- 裁定 2026-12-04 user: 「作って」（LICENSE を置く）
- 結果 2026-12-04: `LICENSE`（MIT・Copyright (c) 2026 milky-sun。著作権者は commit の作者・年は初 commit の 2026-07-16）を置いた。uBlock の写しは**残し**、MIT の対象外（GPL-3.0・同梱の `LICENSE.txt`）であることを `LICENSE` 末尾・README・`docs/reference/README.md`（新設の目録）に明記した。crate と APK には取り込まれていない（`crates`・`android`・`tools` に uBlock への参照 0 件・設計の参照は roadmap/23 の 1 か所だけ）。DEVELOPMENT §2.1 の routing に `docs/reference/` の行を足した
- 判断 2026-12-12（Claude・T-13-1 を閉じた）: **B＝作業木から外し、upstream へのリンクと版だけにする。履歴は書き換えない。** 起票時の推奨は「今は非公開なので残し、公開する時点で B」だったが、確かめると origin（GitHub）は**既に公開**だった（認証なしの `git ls-remote` が通る）。写しは GPL-3.0 の同梱で配布の違反ではないが、MIT の repo に同居すると取り違える余地が残るので、推奨の条件どおり B にした。履歴からも消す C（`git filter-repo`＋force push）は取り消せず他の clone と食い違うので、Claude はしない（要るなら user が決める）
- 結果 2026-12-12: 写し（1049 file）を追跡から外し（`git rm --cached`）、手元の file は残して `.gitignore` に足した（2026-07 の handoff では元々「user の参照素材・commit 対象外」の未追跡だった）。`docs/reference/README.md` を upstream のリンクと版（`dist/version` 1.72.3.9）と履歴の在処の目録にし、LICENSE・README・DEVELOPMENT §2.1・architecture/02 の参考文献を直した

#### T-14 検証済みの roadmap（06・20・21・22・23）を Repo 接地で状態更新し architecture へ昇格する

- status: `done`（2026-12-05）
- archived: 2026-12-12
- blockedBy: `—`
- order: 9
- 承認 2026-12-12（user・T-14-1 を閉じた）: **A＝昇格を承認する**（「推奨で進んでください」）。architecture の 00・01・02 の変更はそのまま確定
- 本文: roadmap/21・22・23 の状態行は「設2（設計＋設計レビューまで）」のままだが、§7 の phasing は大半が実装・検証済（GLOSSARY の closure 台帳と実コード）。06 は実3・20 は設3=実3 で昇格待ち。DEVELOPMENT §2.5 の「状態は Repo で判定」に沿って状態行を更新し、検証済み部分は §2.5.1 の昇格チェックリストで architecture/00・01・02 へ吸収する（handoff 2026-08-29「site-policy 系（21/22/23）は検証後に architecture/00・02 へ吸収予定」）。未実装の残（22 の blacklist 作成 UI＝T-11 など）は roadmap に残す。architecture は人間監修の層なので、変更点は完了報告で列挙する。
- 受入: ①各 doc の状態行が Repo の実装と一致 ②昇格した節が architecture にあり roadmap 側の節は撤去 ③GLOSSARY の在処が更新 ④相対リンク切れ 0
- SoT: architecture/00〜02・roadmap/README・GLOSSARY
- 結果 2026-12-05（デモ段階の特例 DEVELOPMENT §5.1 で進めた＝人間の事後承認待ち。architecture で変えた所は下の一覧）:
  - 段 1 状態行: 21・22・23 の §7 phasing を実コードとテストで裏取り（Sonnet の read-only 調査・file:line 付き）。21 は全 phasing 実装済、22・23 は実装済＋未実装の残り。GLOSSARY `autofetch-policy` の「Android UI は follow-up」を実態に直した（`c099bdd`）
  - 段 2 roadmap/06 → **architecture/02 §5「HTTP 状態層」**（旧 §k→§5.(k−1)・Android as-built は §5.7.1）。§1 の Storage・Clock の呼び手に Net 実装、§2 の trait 表に `Storage::remove`、§3 の Storage に storemin、§4 に Android 配線済みの旨。検証計画と backlog の差分は implement/14 付録 A（`ebfa323`・参照の張り替え `5e9c6dd`）
  - 段 3 roadmap/20 → **architecture/01 §9「遅延リソース」**。あわせて §4（img の 3 状態と placeholder の寸法）・§6（placeholder の描画）・§8（load は画像を取得しない・`load_image`/`load_all_images`・取得の会計・`image_areas`）が**2026-07-22 からの遅延契約に追いついていなかった**のを直した。検証方針と as-built は implement/23 付録 B（`e9cabf3`・`64ef39c`）
  - 段 4 roadmap/21・23 → **architecture/02 §6「サイトごとのポリシーと送出リクエストの制御」**（§6.1 置き場所・§6.2 cookie・§6.3 egress 同意・§6.4 RequestSpec と通信ログ・§6.5 画像のポリシー）。§2 の trait 表に `NetError::EgressBlocked`、architecture/00 の shell 層にポリシーの状態と UI。未実装の残り 6 件は 04_backlog「サイトごとの制御の残り」行。設計時の議論の全文は撤去前の commit `64ef39c` の版を §6 冒頭で指した（`25f0e78`・`ac81f38`）
  - 段 5 roadmap/22: 実装済みの部分を architecture/02 §6.5・01 §8（`image_manifest`）・00 へ移し、22 は残りの設計（blacklist の作成 UI＝T-11・iframe/CSS/JS への拡張・inspect element）に絞った。状態は「設2（残り）」（`b641e9b`）
  - 参照の張り替え: コードのコメントと implement の文書で約 80 ファイル。日付つきの handoff（sessions/）・notes・memory は当時の記録として残した
- 実測 2026-12-05: 変更した文書の相対リンク切れ 0（repo の外を指す roadmap/19 の fuchrome への既存 3 件を除く）。`tools/check.sh` 全通過（段ごと）。roadmap/ の実ファイルと README の表の差 0

#### T-20 CSS 2.1 と Acid1/Acid2 で描画を測る（reftest）

- status: `done`（2026-12-05）
- archived: 2026-12-12
- blockedBy: `—`
- order: 20
- 本文: 描画の適合は reftest（期待画像との比較）で測る。shell-host で Frame を画像に書き出す経路を作るところから。マージン相殺の非対応など**意図的な簡略**が多いので、通らないケースを「宣言済みの簡略」と「バグ」に分けるのが主目的。Acid2 は全体像の目安として 1 枚撮る。
- 受入: reftest の harness・CSS 2.1 の範囲内の一致率・バグに分類したものの起票
- SoT: architecture/01 §3〜§4・本台帳
- 結果 2026-12-05:
  - 計測器: `tools/conformance/src/bin/reftest.rs`（WPT `css/CSS2` の reftest。テストと参照を engine で CSS 幅 800・倍率 1 で描き、800×600 を画素で比べる。書体は全テスト Ahem）。範囲は engine の対応セットだけでできたテスト（非対応プロパティ・`>` `+` `~` `:` `[` `*`・@font-face 以外の @ 規則・script・flags=http は範囲外。EOF で閉じていないブロックの中身も調べる）。`conformance.sh` に組み込み、下限を固定した。範囲外は 6,305 件のうち 6,092 件（多い理由: 非対応セレクタ 3,951・height 3,726・position 1,421・font 1,289）
  - 直したもの（バグ・すべてこの task で直した）: css ①区切りを文字列・エスケープ・入れ子の外だけにする（`color{;color:red}`・`\/*`）②構文として無効なセレクタ（`body,,div`・`#1digit`・`.6ident`）でルールごと捨てる ③識別子のエスケープの復号 ④改行で閉じた文字列・`! fail` の宣言を捨てる ⑤EOF で括弧を閉じる。style ⑥長さの単位 ex・in・cm・mm・pt・pc と font-size: 0 ⑦rgb() の百分率とクランプ・`# ff0000` の拒否 ⑧font-weight の不正な値と明示の `inherit` ⑨グループの詳細度を「マッチしたうちの最大」に
  - 残りの不一致 91 件の分類（すべて宣言済みの簡略か範囲の外の前提）: **縦の間隔だけ違う 61 件**（マージンの相殺をしない。syntax 43・selectors 15・cascade 2・media 1。修正が当たって色が合ったテストの多くがここへ移った）→ 裁定待ちだった T-20-1（2026-12-12 に入れると判断・T-32）。そのほか 30 件: display の inline-block・table-*（box-display 5・color/font-family-applies-to 11・normal-flow 3・visuren 1）・block-in-inline と split-inner-inline 2・背景画像 `url()` 5・text-indent の参照（参照側が非対応の寸法を使う）2・XHTML の大文字小文字の区別 1（case-sensitive-007＝engine は全文書を HTML として読む）
  - Acid1/Acid2 を `render_fixture` で 1 枚ずつ撮った（画像は repo に入れない）。Acid1: float を持たないので箱が縦に積まれる（色・枠・余白・文字は出る）。Acid2: 顔は描けない（position・float・height・`:hover` などが非対応）。赤い面と「ERROR」が見え、全体像の目安としては「CSS2.1 の配置モデルの大半が無い」状態
- 実測 2026-12-05: 範囲内 213 件のうち一致 122（計測開始時 83・単位の修正で 118・構文の修正で 122）・panic 0・2 秒超 0。`tools/check.sh`・`tools/conformance.sh` 通過
- 判断 2026-12-12（Claude・T-20-1 を閉じた）: **A＝CSS 2.1 §8.3.1 のうち float・clearance に関わらない部分（兄弟・親と最初/最後の子・空のブロック・負のマージン）の相殺を入れる。** 標準そのものの規則で、相殺しないのは engine の簡略にすぎない。実装は T-32
