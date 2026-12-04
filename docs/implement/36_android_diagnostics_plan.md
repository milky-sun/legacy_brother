# implement/36 — Android の診断/操作ページ（about:network・about:cookies）

> 状態: 実3 検証済（実機 KYV43・2026-08-29） · 最終更新: 2026-08-29 · SoT: [`architecture/00 §3.1`](../design/architecture/00_overview.md)（共有 crate）＋[`GLOSSARY`](../design/GLOSSARY.md) `internal-pages-shared`（`pagemin` の「第 2 弾」）＋[`architecture/02 §6.2`](../design/architecture/02_hal_contract.md)（cookie policy）＋[`roadmap/22 §2・§7.3`](../design/roadmap/22_resource_filter.md)（パネルの役割・Network/Cookies の phasing＝**本 closure で意図的に逸脱する相手**）＋[`architecture/02 §6.4`](../design/architecture/02_hal_contract.md)（net-inspector／forward）。本 doc は実装記録。
> **これは何か**: closure **`android-diagnostics`** の実装計画。host（shell-host）にしか無かった 2 つの内部ページ——`about:network`（通信ログ＋再送）と `about:cookies`（per-host cookie 可否）——を **Android でも出す**。ページ生成は前段 closure **`internal-pages-shared`**（commit `19bee26`）で `pagemin` へ移設済みなので、本 closure は **Android 側に「読む口」と「傍受」と「入口」を足す**。
> **進め方**: 設計は独立レビュー APPROVE を条件に人間 ratify を待たず進める（[`DEVELOPMENT §5.1`](../design/DEVELOPMENT.md) のデモ段階特例）。ただし §1.6 は **roadmap（人間監修層）からの意図的逸脱**を含むので、逸脱の内容と理由を roadmap 側へ明記して残す。
> 実機＝KYV43 / Android 7.1.2 / API25（serial `179609313184`）。

## 0. 何が足りないか（Repo 接地）

| 要素 | host（`hal-host`/`shell-host`） | Android（`hal-android`・着手前） |
|---|---|---|
| fetch ログの保持 | `HostNet.log`＋`request_log()`（`crates/hal-host/src/net.rs:114`） | **無い**——`fetch_with_state` が logcat へ 1 行出して**捨てる** |
| cookie の読み口 | `cookie_views()`／`cookie_policy_list()`／`set_cookie_policy()` | **無い**（`Jar` は `AndroidNet` の中にあるが getter が無い） |
| spec 再送 | `HostNet::fetch_spec()` | **無い** |
| 内部ページの生成 | `internal_page_html()` が `pagemin` を呼ぶ | **無い**——`navigate` は必ず `engine.load`（＝net 経由） |
| 決定リンクの傍受 | `about:cookie/`／`about:request/` | **無い**（`about:egress/` のみ） |
| 入口 | `Cmd+K`／`about:home` のリンク | **無い** |

∴ 本 closure の実体は「**Net 実装内の状態を読む口を対称に開け、Session に内部ページ経路を足し、Java に入口を 1 つ作る**」。
ページの HTML と決定リンクの綴りは `pagemin` が既に持つので**新規に書くページは無い**（ただし表示される**母集合**は両 shell で違う＝§1.4・§4）。

## 1. 設計判断

### 1.1 fetch ログを Net 実装内に保持する（host と同じ在処）

`AndroidNet` に `log: RefCell<Vec<RequestRecord>>` を持たせ、`fetch_with_state` が `log_records`（logcat）に
**加えて** push する。読みは inherent `request_log()`（`hal::Net` trait は無改変＝engine が見る面を変えない）。
`HostNet` と同型で、**cookie/キャッシュ/egress policy と同じ「状態は Net 実装の内側」契約**（architecture/02 §5.1）に乗る。

**logcat 出力は残す**（消さない）。ログ保持は「アプリ内で読む」ための機構で、**アプリが落ちた後に読む**手段は
logcat しか無い。両者は観測窓が違う。

**保持上限は host と別値**: host `MAX_REQUEST_LOG = 256`／Android **64**。

- 根拠＝これは **OS 依存の資源予算**（レガシー端末 RAM 512MB 級・[`DEVELOPMENT §1.2`](../design/DEVELOPMENT.md)
  「取得も保持も最小限」）であって「壊れ方」ではない。[`DEVELOPMENT §4.1`](../design/DEVELOPMENT.md) の
  「壊れ方が OS に依らないなら共有 crate へ」は**正しさの述語**（キー字種・temp 名書式・GC 述語）が対象。
  ∴ 共有 crate に 1 つの定数を置いて両者を縛らない。両側の `pub const` に**互いへの逆参照コメント**を入れて
  「統一しよう」を防ぐ。
- 64 で足りる根拠＝Android は **tap-to-load**（architecture/01 §9）で画像を自動取得しない。1 ナビが生む record は数件。
- 再送 index への影響は無い: `pagemin::network_page` は記録順 index をリンクに焼くが、①内部ページ表示中は
  fetch が起きない ②再送のたびにページを再描画する、ので index は毎回引き直される。
- ⚠️ これは同時に「`about:network` で遡れる深さ」の上限＝両 shell で違う（§4）。

### 1.2 内部ページは net を経由せず組む（自分自身をログ汚染しない）

`Session::navigate_inner` の**先頭**で `internal_page_html(url)` を引き、`Some` なら `engine.parse_html` して
render し、`engine.load` を**呼ばない**。

- **gate を arm しない**——arm は「この URL の top-level fetch を対話 gate にする」印で、fetch しないページに
  arm すると解除漏れの窓ができる。副作用として `EgressGuard::clear_pending()` も呼ばれず、直前 gate の
  `RequestSpec` がガード内に残る。実害は無い（`take_pending_request` は `EgressBlocked` 枝でしか呼ばれず、
  その前に必ず arm→clear が走る）が、「取得も保持も最小限」の観点では残余として記す。
- `about:network` 自身が `request_log` に載らない（host の `load_or_internal` と同じ契約）。これが崩れると
  「ログを見るたびにログが増える」＝**観測が観測対象を変える**。
- **`refresh_manifest()` を必ず呼ぶ**——`Session` は doc を差し替える全経路で manifest を再計算する契約
  （`crates/hal-android/src/session.rs` の `manifest` フィールド doc）。落とすと `about:network` を開いた後も
  `≡` パネルが**前ページの画像候補**を出し、その `node` が別 Document の arena index として使われる。
- `egress_shown = false`（内部ページは同意ページではない）。

### 1.3 決定リンクの傍受は「pending をクリアしてから」

`Session::navigate`（外部起点）の順序:

1. `about:egress/` → 同意決定（**pending を take** する側・既存）
2. **`pending_top`/`pending_host` をクリア**（既存の位置）
3. `about:cookie/` → cookie 決定 → `navigate_inner("about:cookies")`
4. `about:request/` → 再送 → `navigate_inner("about:network")`
5. それ以外 → `navigate_inner(url)`

**理由**（設計レビューで訂正）: 「同意ページから決定リンクが飛んでくる」からではない——同意ページ上のリンクは
`about:egress/*` だけで、Java の BACK も**実 URL の再取得**しか発行しない（`BrowserActivity.onBackPressed`）。
正しい理由は「**pending を必要とするのは同意決定の枝ただ 1 つ**であり、それ以外の全入口で落とすのが
不変条件として単純だから」。この形なら将来 `about:` 傍受が増えても stale gate 状態を持ち越さない。

決定後の再表示に `navigate`（外部起点）でなく **`navigate_inner`** を使うのは、prefix 判定を再入させないため
（`about:cookies` は `about:cookie/` の prefix を持たないので実害は無いが、**綴りが似ている以上、依存しない形にする**）。

### 1.4 cookie マネージャの操作対象 host は「訪問した top-level host ∪ 設定済み policy host」

host は履歴（永続）から取る。Android は `Session` が**成功した top-level ナビの host** を in-memory で憶える
（`visited_hosts`・重複排除・上限 32・キー抽出は `pagemin::policy_host`）。`pagemin::merge_policy_hosts` で
policy host と合流する。

- **キー抽出を `pagemin` に置く理由**: 操作キーは **request host**（enforce キー）でなければならず、
  ずれると UI で「拒否」しても効かない（architecture/02 §6.2 の設計 Major-1）。∴ 抽出も両 shell で 1 実装にする。
- **なぜ永続しないか**（訂正: 「Android に永続層が無い」は誤り。`AndroidStorage` は cookie/キャッシュ/policy を
  永続している）: ①`Session` は store を持たない（`AndroidNet` が `state` を抱える）ので永続するなら
  `SessionNet` 面をもう 1 つ増やすことになる ②**訪問 host を焼き付けるのはプライバシー上も別判断**。
  ∴ 本 closure では持たない。
- **受け入れ可能性**: プロセス再起動で訪問 host は消えるが、**設定済み policy host は `Jar` 側で永続**する。
  ∴「設定したのに一覧から消えて解除できない」は起きない。
- **棄却案＝`request_log()` から host を導出する**（新フィールド不要）: `RequestRecord` に top-level 標識が
  無く、サブリソース host が混ざる。architecture/02 §6.2 は third-party を範囲外にしているので母集合が変わる。

### 1.5 再送は host の `fetch_spec` を逐語移植する（非対話・cache 迂回）

`AndroidNet::fetch_spec(&self, spec) -> Result<Response, NetError>`。`HostNet::fetch_spec` と**同じ意味論**
——`egress.interactive = false` を毎回設定（再送は arm された top-level ナビではない）・`once` は触らない・
`fetchmin::fetch_spec` へ log を渡す・`cap_log`。編集の適用は `pagemin::apply_resend`＝**両 shell が同じ意味で再送する**。

### 1.6 Java の入口は「既存パネルへボタン 2 つ」（ページは Java で作らない）

`LoadingPanel`（`≡` の overlay ボトムシート）に **「通信ログ」「Cookie 設定」の 2 ボタン**を足し、
`Host.onOpenPage(String url)` で Activity の `loadUrl(url, true)` を呼ぶ。`loadUrl` は既にパネルを閉じる。

- **roadmap/22 からの意図的逸脱**: 同 **§2**（UI 構成＝Loading/Cookies/Network の**タブ**）と **§7.3**
  （Network タブ＝net-inspector）は Java パネルのタブとして計画していた。本 closure は**内部ページ**として出す。
  理由＝タブにすると同じ表を Java でもう一度書くことになり host と drift する（`pagemin` を作った理由そのもの）。
  roadmap/22 §2 の「app_icon → この site の制御＋**診断**パネル」という入口設計は保たれる。**§2 と §7.3 の両方**を
  更新する（§7.3 だけだと §2 の記述が残って矛盾する）。
- ⚠️ **アドレスバー直打ちに依存しない**ことが要件（tap しか入力手段が無い＝implement/35 付録 A.1 の欠陥と同じ理由）。
- 内部ページ間の相互リンクは**張らない**（`pagemin` のページを片方の shell の都合で変えない）。入口はパネルに一本化。
- ロード中（`navInFlight`）は `loadUrl` が false を返し**パネルも閉じない**＝「何も起きていない」ことが見えるので、
  `onOpenPage` はそのまま何もしない。
- ⚠️ Java 側の URL 綴り（`about:network`／`about:cookies`）は native の `pagemin` 定数と対の**手書き**になる。
  ずれた場合は `engine.load` に落ちて**エラーページで大きく失敗する**（黙って空にはならない）。

### 1.7 【設計レビュー MA-1 回収】gate 中断ナビの push 性は「決定リンクが引き継ぐ」

**問題**（設計レビューが実コードで確認した遷移）: 従来の `onNavigated` は
`doPush = wasGate ? gatePush : push` で、**同意ページ表示中の着地はすべて** `gatePush` を使っていた。
§1.6 でパネル入口を足すと「同意ページ表示中に決定リンク**以外**で着地する」経路が新設され、
BACK 由来の gate（`gatePush=false`）中にパネルから `about:cookies` へ抜けると **現ページが履歴に積まれず、
BACK でアプリが終了する**（1 ページ消える）。

**採用**: `gatePush` を**着地側でなく発火側で消費する**。

- `onLink` で、`app.isEgressShown()` なら `loadUrl(href, app.isGatePush())`
  ——同意ページ上のリンク＝決定リンクは「**中断中のナビの再開**」なので、その push 性を `pendingPush` へ引き継ぐ。
- `onNavigated` は `wasGate` 分岐を撤去し、**常にこのナビ自身の push 性**（`push`）で積む。

**この形が良い理由**: ①パネル・アドレスバー・将来の入口すべてに自動で正しく効く（新設経路ごとの手当てが不要）
②再 gate（決定→再ナビが再び停止）でも BLOCKED 枝が同じ値を `gatePush` へ書き戻すので連鎖しても保たれる
（従来は `pendingPush=true` で上書きされ、BACK 由来の「積まない」が失われていた＝**先行 closure の潜在バグも同時に解消**）
③Java 側の分岐が 1 つ減る。

**⚠️ 追補（コードレビュー MA-1）**: 上の②が成り立つのは **BLOCKED がナビゲーション由来のとき**だけ。
同意ページ表示中の**回転・HOME 復帰**は `rerender` → `CODE_EGRESS_BLOCKED` で `onNavigated` に再入し、
そこでは `pendingPush` が既に消費済みで `push=false`。∴ 無条件に `setGatePush(push)` すると退避値が
**false に潰れ**、その後「許可」を踏んでも履歴が積まれず **1 ページ消える**（＝§1.7 が塞いだのと同じ故障族）。
`onNavigated` の冒頭で `boolean fromNavigation = navInFlight;` を取り、**`fromNavigation` のときだけ
`setGatePush(push)`** する。`rerender` は `loadUrl` を通らないので `navInFlight` を立てず、この 1 つの
述語で「ナビ由来 / 再レイアウト由来」が正確に分かれる（`egressShown` の遷移ガードで代用すると、
同意ページ中に始まった**新しいナビが gate された**ときに古い push 性を使ってしまう）。

**却下案**: (A) `onOpenPage` だけで `setGatePush(push)` する＝入口ごとの手当てが要り、次の入口で同じ穴に落ちる。
(B) native が「決定 re-nav の着地」を示すコードを返す＝コードが増え、再 gate の push 性は別途手当てが要る。
(C) 同意ページ中はパネルのボタンを無効化＝「gate 中に通信ログを見る」ができなくなる（診断が要る場面はまさにそこ）。

## 2. 実装（コードアンカー）

| # | 変更 | 場所 |
|---|---|---|
| 1 | `log`／`MAX_REQUEST_LOG`(=64)／`request_log()`／`cap_log_vec()` | `crates/hal-android/src/net.rs:AndroidNet` |
| 2 | `fetch_with_state` が records を log へ push（logcat は据置） | `crates/hal-android/src/net.rs:fetch_with_state` |
| 3 | `cookie_views()`／`cookie_policy_list()`／`set_cookie_policy()`（**永続まで**） | 同上 |
| 4 | `fetch_spec()` | 同上 |
| 5 | `SessionNet` に 5 メソッド追加＋`AndroidNet` の転送 | `crates/hal-android/src/net.rs:SessionNet` |
| 6 | `internal_page_html()`／`visited_hosts`／`cookie_policy_hosts()`／`remember_visited()` | `crates/hal-android/src/session.rs:Session` |
| 7 | `navigate` の傍受 2 本＋`handle_cookie_decision`／`handle_resend` | 同上 |
| 8 | `navigate_inner` の先頭で内部ページ分岐（**`refresh_manifest` 込み**） | 同上 |
| 9 | `policy_host()`（URL→操作キー・両 shell 共有） | `crates/pagemin/src/cookies.rs` |
| 10 | パネルへボタン 2 つ＋`Host.onOpenPage` | `android/src/jp/legacybrother/shell/LoadingPanel.java` |
| 11 | `onOpenPage` 実装／`onLink` の push 性引き継ぎ／`onNavigated` の `wasGate` 撤去（§1.7） | `android/src/jp/legacybrother/shell/BrowserActivity.java` |
| 12 | `gatePush` の doc を新しい意味へ | `android/src/jp/legacybrother/shell/BrowserApp.java` |
| 13 | host 側 `MAX_REQUEST_LOG` に Android への逆参照コメント | `crates/hal-host/src/net.rs` |

## 3. 検証計画

**ホスト（`cargo test`）**——`AndroidNet` は実 loopback TCP＋実 store、`Session` は mock `SessionNet`:

1. `internal_page_does_not_touch_net`: `about:network`／`about:cookies` へ navigate しても **fetch 回数が増えない**（§1.2）。
2. `network_page_resend_links_are_tappable`: 再送リンクが `Frame.links` に載る（「描ける」でなく**押せる**）。
3. `cookies_page_links_are_tappable_for_visited_host`: 訪問 host に 3 択リンクが載る。
4. `cookie_decision_sets_policy_and_returns_to_list`: `about:cookie/deny/<host>` が policy を **request host** で設定し一覧へ戻る。未知トークンは設定しない。
5. `resend_link_edits_spec_and_returns_to_list`: `about:request/nocookie/0` が **`fetch_spec` を発火**し Cookie を外す。範囲外・不正形は再送しない。
6. `diagnostic_decision_clears_stale_gate_pending`: 同意ページから診断ページへ抜けると pending が消える（§1.3）。
7. `visited_hosts_dedup_and_skip_non_http`: 重複排除・`about:`／`file://` は対象外。
8. `fetch_lands_in_request_log`（loopback）: 実 fetch の記録が `request_log()` に載り spec を持つ。
9. `cap_log_drops_oldest`: リングバッファは古い順に捨てる（純関数を小さい上限で）。
10. `fetch_spec_resends_edited_and_appends_log`（loopback）: 再送が **wire を変え**（Cookie が消える）ログが増える。
11. `cookie_policy_is_readable_and_persisted`（loopback・**store を消さずに開き直す**）: policy が **force-stop 跨ぎで残る**。
12. `cookie_views_expose_metadata_without_values`: 値を持たない型で返る。
13. **`session_net_forwarding_is_wired`**: `&dyn SessionNet` 越しに `request_log`／`cookie_views`／
    `cookie_policy_list`／`set_cookie_policy`／`fetch_spec` を呼び**戻り値まで**見る（設計レビュー MA-2）。
    trait 既定は「空／`Err(Io)`」＝**silently ineffective に倒れる**ので、inherent を呼ぶテストだけでは
    `impl SessionNet for AndroidNet` の 1 行削除が全緑で通る（本番＝`jni.rs` だけがこの seam を通る）。
14. **`session_net_egress_forwarding_has_effect`**: egress 4 転送（`arm_egress_gate`／
    `take_pending_request`／`set_egress_once`／`set_egress_policy`）を `&dyn SessionNet` 越しに
    **効果まで**締める（コードレビュー MA-2）。これらは既定が **no-op／`None`** なので「呼べた」
    だけでは転送を締められず、4 転送を削除しても 79 本すべて緑だった（実測）。壊れると Android の
    対話 egress gate が**常時 silent strip へ無音で回帰**する。
    ⚠️ サーバのハンドラ列は**接続順**に消費されるので、gate で停止する回（hop1 を出さない）が
    混ざると以降の対応がずれる。∴ ここは**パスで応答を決める**ハンドラを並べる。
15. `fetch_spec_respects_log_cap`: 再送でもログ上限が効く（`Net::fetch` 経路だけ cap すると
    再送でログが無制限に伸びる＝§1.1 の資源予算が効かなくなる・コードレビュー MI-3）。
16. `pagemin`: **27 本**（egress 5／lib 2／cookies 10／network 10）。うち 26 本が前段 closure、
    `policy_host_extracts_request_host` が本 closure。

**ミューテーション自己点検**（配線が死んでも全緑にならないことの確認）:

| # | ミューテーション | 落ちること |
|---|---|---|
| ① | `fetch_with_state` の `log.extend(records)` を消す | ✅ 3 本 |
| ② | `set_cookie_policy` の `persist_cookie_policy` を消す | ✅ 1 本 |
| ③ | `impl SessionNet for AndroidNet` の `request_log` 転送を削る | ✅ 1 本 |
| ④ | `internal_page_html` を常に `None` にする | ✅ 5 本 |
| ⑤ | `about:cookie/` の傍受を削る | ✅ 1 本 |
| ⑥ | `about:request/` の傍受を削る | ✅ 1 本 |
| ⑦ | `impl SessionNet for AndroidNet` の **egress 4 転送**を削る | ✅ 1 本（**当初は 0 本＝コードレビュー MA-2 で発覚**） |
| ⑧ | 内部ページ分岐の `egress_shown = false` を削る | ✅ 1 本（同 MI-2） |
| ⑨ | `fetch_spec` の `cap_log()` を削る | ✅ 1 本（同 MI-3） |
| ⑩ | `network_page` の param ループを `.take(1)` にする | ✅ 1 本（同 MI-4） |

⚠️ **③（`request_log` 転送）が落ちても ⑦ は落ちなかった**——`request_log` は戻り値があるので
「呼べた」テストで締まるが、`arm_egress_gate` のように**戻り値の無い転送は効果を assert しないと
締まらない**。転送テストを書くときは「呼べる」で満足しないこと。

**実機（KYV43）**:

1. `≡` → 「通信ログ」でページが出る（直前に開いたページの record が並ぶ）。
2. 同ページの **「そのまま再送」をタップ**して行が 1 本増える。
3. 「cookie 無しで再送」で Cookie 行の無い record が増える。
4. `≡` → 「Cookie 設定」→ 訪問 host の **「拒否」をタップ** → 一覧の「サイト別ポリシー」に反映。
5. 拒否した host を再訪して **Cookie が送られない**（自作サーバの echo で確認）。
6. force-stop → 再起動 → **policy が残る**（訪問 host 一覧は消えてよい＝§1.4）。
7. 回転してもページが保たれる（`rerender` 経路）。
8. `about:network` を開いてもログが増えない（§1.2）。
9. BACK で元ページへ戻る。
10. **§1.7 の回帰**: BACK 由来のナビが gate された状態で `≡` →「Cookie 設定」→ さらに BACK で
    **gate 前ページへ戻れる**（アプリが終了しない）。

## 4. honest scope（本 closure でやらないこと・受け入れる劣化）

- **Android の履歴・ブックマークの永続**（次項目②）。訪問 host はプロセス内のみ・上限 32 の
  **FIFO（初回訪問順）で LRU ではない**。溢れても policy 設定済みの host は `Jar` 側に残るので
  設定の解除ができなくなることは無い。
- `about:bookmarks`／`about:history` は Android に出さない（**データが無い**）。`about:home` も出さない
  （**入口をパネルに一本化したから**——理由が違う。`about:home` 自体は host では静的 HTML で永続を要さない）。
- **両 shell で一覧の母集合が違う**: `about:cookies` の操作 host は host＝永続履歴 ∪ policy、Android＝
  プロセス内訪問 ∪ policy。`about:network` の遡れる深さも 256 対 64。**ページのコードは同じでも内容の意味は違う**。
- ⚠️ **`about:network` は送出 cookie の値と curl 行を平文で表示する**（`about:cookies` の「値は出さない」方針と
  非対称・logcat は `redact_query` でクエリを落とすがページはしない）。host から継承した挙動で本 closure では変えない。
- 再送結果ページの描画（host と同じく「ログの新しい行で見る」だけ）。
- cookie 個別削除・`EgressPolicy` を `Prompt` に戻す UI（host にも無い）。
- 内部ページの `#` アンカー（[`roadmap/04_backlog`](../design/roadmap/04_backlog.md)）。
- §1.2 の残余: 内部ページは arm しないので `clear_pending` も走らず、直前 gate の spec がガード内に残る（実害なし）。

## 5. 想定リスク

1. **内部ページが `currentUrl`・戻るスタックに載る**（Java は `about:` を除外しない）。cookie 決定を N 回
   タップすると `about:cookies` が N 個積まれ、BACK を N 回押さないと元ページに戻れない。
   **host も同型**（内部ページを `history` に push する）なのでパリティであり blocker ではないが、
   Android は BACK が主要導線なので体感が悪い。→ 実機 §3-9 で確認し、耐えられなければ次 closure で
   「内部ページは置き換え（push しない）」を検討する。
2. **`about:cookies` から Deny を打つと現在サイトの cookie が落ちる**（ログアウト）。回復導線は同ページの
   「許可」＝あるので、危険と回復手段が同じ画面に揃っている。
3. **再送は本物のリクエストを飛ばす**（副作用のある URL を再送すると二重実行になる）。host と同じ挙動で、
   ページ上も「再送」と明示されている。緩和は行わない。
4. **§1.7 の変更は先行 closure の履歴挙動に触れる**。実機 §3-10 に加え、既存の gate 実機項目
   （BACK＝cancel・回転・再 gate）を再確認する。

## 6. 実機検証の結果（KYV43 / Android 7.1.2 / API25・2026-08-29）

検証サーバ（port 8347・`adb reverse tcp:8347 tcp:8347`）のエンドポイント＝`/set`（Set-Cookie）・
`/echo`（**受けたヘッダを body へ echo**＝Cookie を送ったかが画面で分かる）・`/page`・
`/track`→`/land`・**`/flaky`（1 回目は 200・2 回目以降は cross-site 追跡 redirect）**・`/log`。
`/flaky` は「**BACK で戻った先が gate する**」状況を作るための endpoint（§1.7 の回帰に必須——
gate した URL は `currentUrl` にならないので、戻るスタックに載るのは「一度は着地した URL」だけ）。
操作は VIEW インテント＋`input tap`（IME に頼らない）、判定は**サーバ側のリクエストログ**と
`screencap`。

| # | 項目 | 結果 |
|---|---|---|
| 1 | `≡` →「通信ログ」で `about:network` が出る（`/echo`・`/set` の 2 件が新しい順） | ✅ |
| 2 | 「そのまま再送」タップ → 行が 1 本増える | ✅ |
| 3 | 「cookie 無しで再送」→ **サーバ側の受信が `Cookie=None`**（wire が実際に変わる） | ✅ |
| 4 | `≡` →「Cookie 設定」→ 訪問 host `127.0.0.1` の「拒否」タップ → 「サイト別ポリシー」に反映 | ✅ |
| 5 | 拒否後に `/echo` 再訪 → **`NO-COOKIE`**（enforce） | ✅ |
| 6 | `am force-stop` → 再起動 → `/echo` が **`NO-COOKIE` のまま**（policy 永続） | ✅ |
| 7 | `about:network` 表示中に回転 → 横向きで再レイアウト・アドレスバーは `about:network` のまま | ✅ |
| 8 | 内部ページを開いても**サーバのリクエスト数が増えない**（§1.2＝観測が観測対象を変えない） | ✅ |
| 9 | `about:network` で BACK → 元ページへ（Android の「戻る＝再フェッチ」契約どおり再取得） | ✅ |
| 10 | **§1.7 の回帰**: `/page`→`/flaky`→`/echo` と進み BACK で `/flaky` が gate（`disp=egress-blocked`）→ 同意ページ中に `≡`→「Cookie 設定」→ BACK で **`/echo` へ戻る** | ✅ |

| 11 | **コードレビュー MA-1 の回帰**: `/page` の `/track` リンク tap で gate → **回転**（rerender→BLOCKED 再入）→「このまま行く」→ `/land?utm_source=ad&keep=1` に到達 → BACK で **`/page` へ戻る** | ✅ |

**10 の判別力を実測で確認した**（修正が no-op でないことの立証）: §1.7 の Java 変更だけを一時的に
revert して APK を作り直し同じ手順を踏むと、BACK が `/echo` を飛ばして **`/page`** を表示した
（＝設計レビュー MA-1 が指摘した「履歴から 1 ページ消える」を実機で再現）。確認後に修正を戻して再ビルド。

**11 は「回転を挟む」ことが本質**。10 と同じ手順でも回転を挟まなければ通ってしまう（＝10 だけでは
コードレビュー MA-1 を捕まえられなかった）。`rerender` 由来の `CODE_EGRESS_BLOCKED` 再入が
`gatePush` を潰す経路は、**同意ページ表示中に画面構成が変わる操作**を混ぜて初めて踏める。
