# handoff — cookie-policy（per-site cookie 可否・host 完結）2026-07-22 夜

> **現在の入口**。実装フェーズ・夜間=無人/自律実行想定。前 handoff＝`2026-07-22_handoff_egress_consent.md`（egress-consent 完遂）。
> user 方針（本セッション）＝**「実機なし、設計実装可能の限り進む」**。∴ 実機必須の `policy-store-android` を保留し、host 完結の `cookie-policy`（前 handoff §4 ②・egress-consent と同流儀で基盤が揃っている）を実施。

## 0. このセッションの成果（1 closure・full-cycle・host 検証済）

closure **`cookie-policy`**（`site-policy` phasing ②＝roadmap/21 §4）を、計画→独立設計レビュー（APPROVE with minor→Major-1 回収→Round 2 APPROVE）→実装→独立コードレビュー（APPROVE・Nit 2）→回収→commit までフルサイクルで完遂。

| commit | 内容 |
|---|---|
| `a644379` | feat(cookie-policy): 3 crate host 実装（fetchmin/hal-host/shell-host）|
| `ca2bdf5` | doc/implement: 実装計画（implement/31）＋設計/コードレビュー回収 |
| `<この後>` | doc/memory: 完遂反映（GLOSSARY・roadmap/21 §7・handoff・MEMORY）|

`cargo test --workspace` **422 緑**（+16＝policy 1・cookie 単体 6・lib 1・hal-host 2・shell 6〔うち 1 は純関数テストへ置換〕）。**engine 差分ゼロ**（`git diff crates/engine` 空＝鉄律実証）。**hal::Net trait 面無改変**（`NetError` に variant を足さない＝cookie は Copy シグナル不要＝egress と対照的に trait 面ゼロ変更）。本 closure 由来 clippy ゼロ。

## 1. 何を作ったか（as-built）

各サイト（host）ごとに cookie の可否を **Allow（既定・現挙動）／Deny／SessionOnly** から選べる。enforce は既存チョークポイント `fetchmin::Jar` の `cookie_header`/`store`（httpmin の `CookieJar` hook）に per-host gate を挟む。net-inspector/egress-consent と同じ「Net 実装内・trait 面不変」の流儀。

- **fetchmin::policy**（`crates/fetchmin/src/policy.rs`）: `CookiePolicy{Allow/Deny/SessionOnly}`（`token`/`from_token`・未知は None＝Allow へ安全に落ちる）を `EgressPolicy` と対称に追加。
- **fetchmin::cookie**（`crates/fetchmin/src/cookie.rs`）: `Jar` に `policies:BTreeMap<host,CookiePolicy>`（Allow は載せない）＋`policy_dirty`（cookie 本体 dirty と独立）。gate＝`header_for` 先頭で `policy_for(&url.host)==Deny` なら None（送出しない）／`store_from` 先頭で Deny なら return（受理しない）・SessionOnly は parse 後 **将来失効ぶんだけ**（`Some(e) if e>now`）`expiry_unix=None` に降格〔削除指示＝過去 expiry は温存し既存の `expired_now` ロジックで削除〕。`set_policy`（Allow=削除）・`serialize_policies`/`load_policies`（`host\ttoken`・破損/未知 skip・host は tab/改行を含まず escape 不要）・`policy_list`（UI 用・非既定のみ・BTree 安定順）・`CookieView`＋`views`（UI 用サマリ・**値を含めない**＝診断ページに秘密を晒さない）。
- **fetchmin::lib**（`crates/fetchmin/src/lib.rs`）: `COOKIE_POLICY_KEY="cookie_policy"`（cookie 本体 blob と別キー）・`load_jar` が cookie blob 復元後に policy blob も復元・`persist_cookie_policy`（`persist_jar` 同型）・`CookiePolicy`/`CookieView` 再エクスポート。
- **hal-host**（`crates/hal-host/src/net.rs`・`lib.rs`）: `HostNet` inherent（trait 不変＝`set_egress_policy` 前例）＝`set_cookie_policy(host,policy)`〔jar.set_policy→persist・state/jar は別 RefCell ゆえ二重 borrow なし〕/`cookie_policy_list()`/`cookie_views()`。E2E 2＝Deny 送出抑止（temp dir 先頭除去で決定的）・policy 永続往復。`CookiePolicy`/`CookieView` 再エクスポート。
- **shell-host**（`crates/shell-host/src/main.rs`）: `about:cookies` dogfood 描画＝「ポリシーは訪問先サイト（host）ごと」説明＋設定済みポリシー＋**ポリシー変更**（各 host に `about:cookie/{allow,deny,session}/{host}` リンク）＋保管 cookie **情報表示**（domain/name/path/flags・値なし・全 escape_html）。`navigate` 冒頭で `about:cookie/`（`about:cookies` ページと prefix 非衝突）を傍受→`handle_cookie_decision`（`split_once('/')` で `<policy>/<host>` 分解・None/未知/空 host は安全 no-op で about:cookies へ）。Cmd+K で about:cookies。**操作対象 host は request host**＝`cookie_policy_hosts`（訪問履歴 host ∪ 設定済み policy host・純関数 `merge_policy_hosts` へ dedup+sort を抽出）。

## 2. 設計上の判断（要 ratify＝独立設計レビュー APPROVE 済）

1. **ポリシーテーブルを Jar に内包**（roadmap §4 は「jar は policy テーブルへの参照を受け取る」だが内包）。cookie policy を消費するのは jar hook 唯一で共有参照より単純。egress は EgressHook が別 trait ゆえ EgressGuard を別構造にしたが、cookie は同じ trait・同じ hook で jar 同居が自然。
2. **host 完全一致キー（suffix マッチ無し）を「host ベース近似」とする**（`EgressGuard::policy_for` と対称）。
3. **⚠️ UI 操作キーを request host に統一（設計レビュー Major-1 回収）**: enforce は `policy_for(&url.host)`＝request host だが、cookie マネージャが `CookieView.domain`（Set-Cookie の Domain 属性）を actionable キーにすると `Domain=example.com` を `www.example.com` で受けたケースでユーザーが「example.com 拒否」を押しても実 request（www.example.com）へ素通り＝**silently ineffective な under-enforcement**。∴ 操作対象 host を **request host（訪問履歴∪policy host）** から生成し cookie domain は情報表示のみに。cross-subdomain・third-party（サブリソース host）は honest degradation として範囲外（roadmap §4 の third-party 保留と整合）。
4. **SessionOnly 降格は将来失効のみ**（削除指示＝過去 expiry は温存し正しく削除）。
5. **cookie 値を about:cookies に出さない**（秘密の非表示）。
6. **Deny は既存保管 cookie を purge しない**（header=None ゆえ送出されず実害無し・削除指示も Deny 中は無視ゆえ既存分は消去 UI まで滞留＝Minor-3 honest 明記）。

## 3. 独立レビュー（2 段）

- **設計レビュー**（計画 implement/31）＝**APPROVE with minor→Major-1 回収→Round 2 CONFIRMED APPROVE**。Major-1（マネージャ表示キー〔cookie domain〕と enforce キー〔request host〕の不一致による under-enforcement）→ request host 統一で回収（Round 2 で「キー空間統一・新規 fail-open 無し・cross-subdomain/third-party は文書化済み scope 境界」を確認）。Minor-2（domain/host 混同文言）・Minor-3（Deny は削除指示も無視）・Nit-4（split_once None の安全 no-op）回収。Round 2 新規 Minor（shell-host テストの低頻度並列フレーク＝**既存の** env ベース `TestProfile` 競合の露呈・cookie 機能欠陥でない）→ dedup+sort を純関数 `merge_policy_hosts` に抽出し env 変異テスト 1 本を純テスト化して回収。
- **コードレビュー**（実装）＝**APPROVE**（Blocker/Major/Minor **0**・Nit 2）。全観点を実コード＋テスト＋clippy で CONFIRMED（engine diff 空／既存テスト無改変緑＝非回帰／Deny 送受抑止／SessionOnly 降格＋削除温存／別キー永続・破損 skip・atomic put・非 spurious dirty／二重 borrow なし／about:cookie 傍受衝突なし／Major-1 の request-host キー反映）。**Nit-1**（hal-host E2E の永続 temp dir 再利用で「送出抑止」の弁別力低下）→テスト先頭で state dir 除去して回収。**Nit-2**（SessionOnly 降格の冗長 persist＝既存パターン・実害なし）→据え置き。

## 4. 次のおすすめ順

1. **`policy-store-android`（実機・前 handoff §4 ①）** — **実機接続後の最有力**。Android に SharedPreferences ベースの Java shell 永続層を建て、per-site「常に全取得」再訪保持＋blacklist（Exact/HostSuffix/PathPrefix＋wildcard 昇格）を loading-panel に載せる。blacklist 作成の production 呼び手はここ。⚠️host `resource_policy`（Rust）と並行 Java 実装。
2. **Android の cookie/egress/Network enforce 配線**（roadmap/06 §8 後） — hal-android を fetchmin 経由にする（現状 `httpmin::fetch` 直呼び＝cookie/cache/egress/policy を通らない）。これが済むと cookie-policy/egress-consent/net-inspector が Android でも効く。⚠️大物（AndroidNet の状態層配線）。**cookie-policy の Android UI（about:cookies 相当の overlay パネル）はこの後**。
3. `request-spec` forward（編集付き再送 UI・エクスポート共有インテント・POST/Referer）／C ビューポート単位描画（大物・設計から）／doc-debt（architecture/02 の旧 ureq 記述回収・httpmin/hal-android の既存 clippy）。
4. **cookie-policy の follow-up（host）**: third-party cookie 制限（first-party 文脈＝roadmap/06 §6 保留と一体）・cookie/policy 消去 UI（roadmap/06 §11）・Deny 時の既存 cookie purge・SameSite 判定。

## 5. ⚠️doc-debt / 既知

- **本 closure 由来の clippy ゼロ**を確認。**既存 doc-debt（未変更・本 closure 外）**: `fetchmin/src/cookie.rs:536` nonminimal_bool（TLD 直指定ガード）／`shell-host/src/main.rs:1570` collapsible_match（キー入力ハンドラ・本 closure 未変更）／`httpmin/src/tests.rs` `manual_repeat_n`／`hal-android` `net.rs:139`・`session.rs` video_rect_px／`hal-host` spawn_server complex-type（test）／`layout`/`style`/`engine` の既存複数。いずれも触っていない。
- **既知フレーク（本 closure 由来でない・設計レビュー Round 2 発見）**: `cargo test`（並列複数 crate）で稀に shell-host の既存永続テスト（`bookmark_persists_across_restart`／`migrate_autofetch_sites_to_resource_policy`）が env ベース `TestProfile` の `set_var`/`temp_dir` 競合で失敗しうる（`--test-threads=1` は常に緑・約 8 回中 1 回）。cookie 機能の欠陥でなく既存テスト基盤の脆さ。本 closure は env 変異テストの増加を `merge_policy_hosts` 純関数抽出で最小化して緩和済。**follow-up 候補＝TestProfile の env 依存を排す（プロセス env でなく引数注入化）**。
- **honest scope（本 closure）**: third-party cookie 制限・SameSite/登録ドメイン厳密化（PSL）・Deny 時の既存 cookie 自動 purge・cookie 消去 UI・cross-subdomain 自動適用は範囲外。**Android の about:cookies 相当 UI と enforce 配線は後続**（roadmap/06 §8 前提＝hal-android は現状 bare httpmin で jar 非経由）。
- **architecture 昇格予約**: `CookiePolicy`/Jar policy gate/`COOKIE_POLICY_KEY` → `architecture/02`（Net/HTTP 状態層）／cookie マネージャ UI → `architecture/00`（shell 診断/ポリシー面）へ検証後に吸収。closure `cookie-policy` は GLOSSARY へ追記済。

## 6. 作業教訓（本セッション）

- **UI の表示キーと enforce キーは同一キー空間でなければ silently ineffective**（設計レビュー Major-1）: cookie マネージャが cookie の Domain 属性（`CookieView.domain`）を actionable にすると、enforce の request host キーと一致せず「拒否したのに素通り」＝プライバシー制御の under-enforcement。**操作キーは必ず enforce キー（request host）に揃える**。net-inspector の「判定の権威を持つ層で確定」・egress の「正規化の非対称は罠」と同族の教訓＝**キーの権威を 1 つに**。
- **trait 面ゼロ変更が可能なら egress のような全 crate 1 commit を避けられる**: cookie は gate に Copy シグナル（NetError variant）を要さず（Deny は fetch を止めず jar hook 内で完結）、`NetError` 無改変＝hal-android の網羅 match 無影響＝fetchmin/hal-host/shell の 3 crate 完結。egress（redirect を止めて差し戻す）と cookie（送受を hook 内で抑止）の enforce 機構の違いが commit 粒度に効く。
- **設計レビューの回収がテスト基盤の既存の脆さを露呈させることがある**: env 変異テストを増やすと既存の env ベース TestProfile の並列競合確率が上がる。純ロジックは純関数へ抽出して env 非依存テストにする＝副次的にテストの堅牢性も上がる。
