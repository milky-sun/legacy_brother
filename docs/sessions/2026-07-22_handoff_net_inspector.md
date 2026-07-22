# handoff — net-inspector（RequestSpec の fetch ログ・host 先行）2026-07-22 夜

> **現在の入口**。実装フェーズ・夜間=無人/自律実行想定。前 handoff＝`2026-07-22_handoff_loading_panel.md`（loading-panel 完遂）。
> user 方針（本セッション）＝**「まずデザイン・実装できるものを可能な限り。実機はそのあと接続」**。∴ 実機必須の `policy-store-android`（前 handoff §5 ①）は保留し、host 完結の `net-inspector`（②）を実施。

## 0. このセッションの成果（1 closure・full-cycle・host 検証済）

closure **`net-inspector`**（`request-spec` phasing ②・roadmap/23 §4.3＋roadmap/22 §7.3）を、計画→独立設計レビュー→実装→独立コードレビュー→回収→commit までフルサイクルで完遂。

| commit | 内容 |
|---|---|
| `1afbf78` | doc/implement: 実装計画（implement/29）|
| `0dc2b1e` | feat(httpmin): SpecObserver フック（additive・observer=None で挙動不変）|
| `013ba6d` | feat(fetchmin): RequestRecord＋disposition＋first-hop spec 記録 |
| `67d2031` | feat(hal-host): HostNet fetch ログ保持＋inherent getter |
| `33fe4b5` | feat(shell-host): about:network で dogfood 表示 |

`cargo test --workspace` **379 緑**（+17＝httpmin +2・fetchmin +7・hal-host +5・shell-host +3）。**engine/hal/hal-android 差分ゼロ**（`git diff crates/engine crates/hal/src crates/hal-android` が空＝鉄律実証）。tree クリーン（未追跡は `docs/reference/`＝user 参照素材・commit 対象外）。clippy 本 closure 由来ゼロ（既存 doc-debt のみ）。

## 1. 何を作ったか（as-built）

「送出リクエスト（RequestSpec）が組まれた後に捨てられていた」（`request-spec-core` 完遂時点）現状に、**各 fetch の RequestSpec＋応答サマリを Net 実装内にログ→shell が getter で読む**面を足した（cookie/cache と同じ「Net 実装内・trait 面不変」の流儀＝roadmap/06 同型）。

- **httpmin**（`crates/httpmin/src/lib.rs`）: `SpecObserver` trait＋`FetchOptions.observer:Option<&mut dyn SpecObserver>` を **additive 追加**。`fetch_with` の hop ループを `build_spec → observe → to_wire → write_all` にし、observer は build_spec と to_wire の**間**に挟むだけ（`to_wire` 無改変＝request-spec-core の未編集 byte 一致を保存）。`send_request` はインライン化して削除。`#[derive(Default)]` は `Option` の None 既定で維持＝**observer=None の既定経路（`httpmin::fetch`）は挙動不変**。→ **hal-android（`httpmin::fetch` 直呼び・fetchmin 非依存）に完全透過**。
- **fetchmin**（`crates/fetchmin/src/lib.rs`）: `Disposition{Network/CacheHit/NotModified}`＋`RequestRecord{url・final_url・redirected・status・body_len・spec:Option<RequestSpec>}`。`fetch` に `log:Option<&mut Vec<RequestRecord>>` を末尾追加（**呼び手は hal-host のみ**）。`FirstSpecCapture` で**最初の hop の spec だけ**控え（redirect の元リクエスト）、各 exit に**過不足なく 1 レコード** push:
  - fresh キャッシュヒット → `CacheHit`・spec=None（ネット不発＝wire request 無し）
  - 保存エントリありの 304 マージ → `NotModified`・status=200・保存 body（ユーザーには 200 が返る）
  - エントリ無しの 304（サーバ異常）→ `Network`・status=304・body=0（`NotModified` と偽らない＝設計レビュー Minor-2）
  - 通常応答 → `Network`・status=res.status
  - 接続エラー → `Network`・status=0・persist_jar は通さず現行挙動保存（Nit-1）
  - `redirected` は `normalize_url` で両側を揃えて比較し確定（生比較は `https://e.com` vs 再直列化 `https://e.com/` で偽陽性＝コードレビュー Minor-1 回収）
- **hal-host**（`crates/hal-host/src/net.rs`・`lib.rs`）: `HostNet.log:RefCell<Vec<RequestRecord>>`（上限 `MAX_REQUEST_LOG=256` リング・古い順 drain）。fetch で fetchmin へ log 注入＋`file://` も `Network`/spec=None で記録（全リソース取得を honest に見せる）。inherent `request_log()`/`clear_request_log()`（hal::Net trait 無改変＝`set_force_revalidate` 前例と同型）。記録型・`build_spec`・`to_curl`・`RequestSpec` を **lib.rs から再エクスポート**（net モジュール private ゆえ crate 根で公開＝shell は httpmin/fetchmin 非依存のまま読める）。
- **shell-host**（`crates/shell-host/src/main.rs`）: `about:network` 内部ページ（`network_page`）を history と同型に dogfood レンダリング。帰結ラベル（Network/キャッシュ/再検証(304)）・status・サイズ・URL、送出の「親注入の前提条件」（送った Cookie・query param を由来タグ付きで強調・Intrinsic は畳む）・`to_curl` 文字列（読み取り）。全動的文字列は `escape_html`。`about:home` にリンク。`load_or_internal` が net 非経由ゆえ**自分自身をログ汚染しない**。

## 2. 鉄律の実証

- **engine 無改変・hal::Net trait 面無改変**（`git diff` 空で reviewer 確認）。ログ getter は HostNet の inherent。
- **httpmin trait 面は additive のみ**（observer 既定 None）。**byte 一致**は「既存 httpmin テストが期待値無改変で緑」が機械的証拠。
- fetchmin::fetch の署名変更は**内部 crate**（hal::Net trait でない）で許容・リップルは hal-host 1 箇所＋自身のテストのみ。

## 3. 独立レビュー（2 段）

- **設計レビュー**（計画 implement/29）＝**APPROVE with minor**。Minor-1（httpmin tests.rs の網羅リテラル 2 箇所が observer 追加でコンパイル破綻→`observer:None` 追記を計画に明記）・Minor-2（エントリ無し 304 を 200/NotModified と偽らず Network/304 分離）・Nit-1（Err 経路で persist_jar 不通過）・Nit-2（clear は API のみ・UI 導線出さず）・Nit-3（redirect 行に「表示 spec は元リクエスト」明記）。全て計画に回収してから実装。
- **コードレビュー**（実装）＝**APPROVE with minor**。Major/Minor（重）0。**Minor-1**（実バグ・回収済）＝about:network の redirect 判定が生文字列比較で、裸ドメイン入力（最頻）が末尾スラッシュ差で常に偽リダイレクト表示。→ fetchmin が `normalize_url` で両側を揃えて `redirected:bool` を記録側で確定・shell は `rec.redirected` を読む。境界テスト 2 件追加（`log_no_false_redirect_on_trailing_slash`・`log_marks_real_redirect`）。Nit-1（curl 行に Cookie 平文＝設計判断で現状維持・egress-consent で strip 版の余地）・Nit-2（request_log() の clone＝低頻度で許容）は任意ゆえ据え置き。

## 4. 次のおすすめ順

1. **`policy-store-android`（実機・前 handoff §5 ①）** — **実機接続後の最有力**。Android に SharedPreferences ベースの Java shell 永続層を建て、per-site「常に全取得」再訪保持＋blacklist（Exact/HostSuffix/PathPrefix＋wildcard 昇格）を loading-panel に載せる。blacklist 作成の production 呼び手はここ。⚠️host の `resource_policy`（Rust）と並行 Java 実装。
2. **`egress-consent`（roadmap/21 §5＋23 §7.3・host→Android・最難）** — net-inspector の RequestSpec を gate で回収→編集（strip/keep/drop）→再送（`fetch_spec`）。httpmin の戻り契約 2 値化＋`hal-android/session.rs` の網羅 match に 1 腕。net-inspector の基盤（observer/RequestRecord）が土台になった。⚠️Nit-1（`to_curl` の Cookie 露出）は egress の strip UI で解消。
3. **Android Network タブ**（net-inspector の Android 面・roadmap/06 §8 の Storage/状態層 hal-android 配線後） — loading-panel の overlay パネルに Network タブ追加＝host の about:network と同内容を JNI 越しに。⚠️hal-android は現状 fetchmin 非依存（httpmin 直呼び）ゆえ、Android にログを載せるには AndroidNet 側に同型のログ機構が要る（fetchmin 配線 or AndroidNet 独自）。
4. `cookie-policy`（roadmap/21・host 先行）／C ビューポート単位描画（大物・設計から）／doc-debt。

## 5. ⚠️doc-debt / 既知

- **本 closure 由来の clippy ゼロ**を確認。**既存 doc-debt（未変更・本 closure 外）**: `httpmin/src/tests.rs:445,463` の `manual_repeat_n` 2 件／hal-android lib（host --lib）の `net.rs:139` `iter_cloned_collect`・`session.rs` `video_rect_px` dead_code／`hal-host/src/net.rs` `spawn_server`（テスト infra）の complex-type・fetchmin `cookie.rs:405` bool・`fetchmin/tests.rs:99,194`（既存）等。いずれも触っていない。
- **honest scope（本 closure は読み取り専用）**: about:network は fetch ログの**検査・エクスポート文字列表示**のみ。**編集・再送・エクスポート実行**は request-spec の forward／egress-consent（次段）。`clear_request_log` は inherent API のみで UI 導線なし（呼び手は後続）。first-hop spec のみ記録（redirect の後続 hop spec は非表示・UI にも明記）。
- **architecture 昇格予約**: httpmin observer 契約・fetchmin RequestRecord・HostNet ログ getter → `architecture/02`（Net/HTTP 状態層）／about:network → `architecture/00`（shell 診断面）へ検証後に吸収。closure `net-inspector` は GLOSSARY へ追記済。

## 6. 作業教訓（本セッション）

- **設計は既存 doc（roadmap/23+22）で ratify 済ゆえ、実装計画（implement/29）を設計増分として独立レビューに掛ける**のが本プロジェクトのリズム（loading-panel と同じ）。計画レビューで Minor-2（304 の意味づけ）を実コード裏取りで訂正できた＝早期に安い。
- **正規化の非対称は表示層の罠**: fetchmin は `normalize_url` で redirect を判定するが、記録の生 url/final_url を shell が生比較すると末尾スラッシュで偽陽性。**判定の権威（正規化）を持つ層で bool を確定し、表示層はそれを読む**（コードレビュー Minor-1）。
- **鉄律の型（多 crate additive）**: httpmin=trait additive（observer 既定 None）・fetchmin=内部署名拡張（呼び手限定）・hal-host=inherent getter＋再エクスポート・shell=dogfood（about: 機構に乗る）・engine/hal trait 無改変を `git diff` 空で実証。
- **hal-android への波及を先に確認**: fetchmin 非依存（httpmin 直呼び）を grep で裏取りしてから署名変更＝リップル最小を設計時に確定。
