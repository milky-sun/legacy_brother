# handoff — egress-consent（redirect の egress 同意・host 完結）2026-07-22 夜

> **現在の入口**。実装フェーズ・夜間=無人/自律実行想定。前 handoff＝`2026-07-22_handoff_net_inspector.md`（net-inspector 完遂）。
> user 方針（本セッション）＝**「実機なし、設計実装可能の限り進む」**。∴ 実機必須の `policy-store-android` は保留し、host 完結の `egress-consent`（前 handoff §4 ②・最難）を実施。net-inspector の RequestSpec/SpecObserver 基盤を egress gate の回収経路へ一般化した。

## 0. このセッションの成果（1 closure・full-cycle・host 検証済）

closure **`egress-consent`**（`site-policy` phasing ③＝roadmap/21 §5・`request-spec` phasing ③＝roadmap/23 §7.3）を、計画→独立設計レビュー（REQUEST_CHANGES→回収→APPROVE）→実装→独立コードレビュー（APPROVE・Nit 2 のみ）→回収→commit までフルサイクルで完遂。

| commit | 内容 |
|---|---|
| `fc848c1` | doc/implement: 実装計画（implement/30）|
| `02cc3b3` | doc: 設計レビュー回収（Major-1 統一再ナビ・Minor 1-3・Nit・roadmap/23 doc-debt note）|
| `6b5ec59` | feat(egress-consent): 7 レイヤ host 実装 |
| `<この後>` | doc+nit: コードレビュー APPROVE 反映（Nit-1 コメント・GLOSSARY・状態 bump）|

`cargo test --workspace` **406 緑**（+27＝policy 16・httpmin egress 3・hal-host egress 4・shell egress 4）。**engine 差分ゼロ**（`git diff crates/engine` 空＝鉄律実証）。**hal::Net trait 面無改変**（`NetError` に 1 variant additive のみ）。本 closure 由来 clippy ゼロ（既存 doc-debt のみ）。

## 1. 何を作ったか（as-built）

redirect が cross-site へ追跡データ（cookie／tracking param）を運ぶとき、**top-level ナビでは停止してユーザーに提示**（go／データを外して行く／やめる＋「常に許可／常に strip」の記憶）、**サブリソースでは黙って strip** する。net-inspector と同じ「Net 実装内・trait 面不変」の流儀。

- **httpmin**（`crates/httpmin/src/lib.rs`）: `EgressHook` trait（`classify(from,to,cookie,chain_depth)->EgressVerdict`＋`on_gate(spec)`）・`EgressVerdict{Auto/Strip{rewritten_query,drop_cookie}/Stop}`・`FetchOptions.egress:Option<&mut dyn EgressHook>`（既定 None で挙動不変）・`FetchError::EgressBlocked`（Copy 純シグナル）を **additive**。`fetch_with` の redirect ループを **top 方式**にし（`prev:Option<Url>` を追加）、hop>0 の遷移 `prev→current` を **build_spec/connect の前**に判定: Auto=そのまま／Strip=`current.query` 載せ替え＋`cookie=None`（cross-site 抑止）＋wire_safe 再検査／Stop=gate hop の spec を `on_gate` へ渡し `Err(EgressBlocked)`。**egress=None なら classify 不発＝byte 一致保存**（既存 httpmin テスト削除ゼロ・純追加で緑）。**hal-android の `httpmin::fetch` 直呼びに透過**（戻り型不変・§2 の設計判断）。
- **fetchmin::policy**（新規 `crates/fetchmin/src/policy.rs`・純ロジック no_std）: `same_site`（PSL 不採用デグレード＝**ドット境界ガード**〔`cookie.rs::domain_match` 同基準・`notevil.com`⊅`evil.com`〕・IP 等価のみ・bare TLD 弾き・**誤分類は必ず Gate 側**）／`TRACKING_PARAMS` denylist＋`has_tracking_params`/`strip_tracking`（空 param・=無しキー・重複 & を壊さない）／`EgressPolicy{Prompt/AlwaysAllow/AlwaysStrip}`（token 永続）／`classify(...)`（same-site→Auto・cross-site benign→Auto・cross-site＋cookie or tracking or 連鎖超で interactive→Stop/非対話→silent Strip）。truth-table 16 テスト。
- **fetchmin**（`crates/fetchmin/src/lib.rs`）: `EgressGuard`（`httpmin::EgressHook` 実装・HostNet 所有＝jar 同型。`policies:BTreeMap<host,EgressPolicy>`＋`interactive`＋`once:Option<OnceDecision{Allow/Strip}>`＋`pending:Option<RequestSpec>`＋`dirty`。classify は base verdict を policy へ委譲し **base==Stop の hop でだけ once を消費**して振り替え〔良性 hop では温存〕・on_gate で pending 捕捉。`load`/`serialize`〔host\tpolicy 行・Prompt は書かない・**未知トークン skip でforward-compat**〕/`set_policy`/`set_once`/`take_pending`/`clear_pending`/`persist`）。`Disposition::EgressBlocked`（ログ）。`fetch` に `egress:Option<&mut EgressGuard>` 末尾追加（`#[allow(too_many_arguments)]`・呼び手 hal-host のみ）。EgressBlocked 返却時に log へ blocked 記録＋Err 透過。
- **hal**（`crates/hal/src/lib.rs`）: `NetError::EgressBlocked`（Copy・payload 無し）。engine は opaque wrap（`engine/src/lib.rs:172-173`）で**ロジック無改変**（recompile のみ）。
- **hal-host**（`crates/hal-host/src/net.rs`・`lib.rs`）: HostNet に `egress:RefCell<EgressGuard>`（`new` で `EgressGuard::load`）＋`armed:RefCell<Option<String>>`。inherent（trait 不変＝`set_force_revalidate` 前例）＝`arm_egress_gate(top_url)`〔clear_pending 併走・Minor-1〕/`take_pending_request()`〔roadmap/23 §4.2 契約名〕/`set_egress_policy(host,policy)`〔永続〕/`set_egress_once(once)`。`fetch` で `interactive = armed==url`（**byte 同一 URL 一致**＝roadmap/21 §5 の配線不変条件・engine.load 素通し前提）を設定・末尾で once=None リセット・`map_err` に EgressBlocked 腕。E2E 4 本（arm→Stop・same-site 素通し・**cross-site cookie 抑止=Major-1 実証**・once=Allow 追従）。`lib.rs` 再エクスポート＝`EgressPolicy`/`OnceDecision`/`strip_tracking`。
- **hal-android**（`crates/hal-android/src/net.rs`・`session.rs`）: 共有 enum の網羅 match に防御腕（`FetchError::EgressBlocked→NetError::EgressBlocked`／`NetError::EgressBlocked→CODE_EGRESS_BLOCKED=-10`）。**hal-android は fetchmin 非経由（egress hook 未注入）ゆえ EgressBlocked は発生しない**＝enforce 配線は本 closure 範囲外（roadmap/06 §8 後）。テスト各 1 行追加。
- **shell-host**（`crates/shell-host/src/main.rs`）: `load_or_internal` 冒頭で `arm_egress_gate(url)`・戻りを `Result<Document, LoadFail{Egress/Message}>` へ小拡張し **`Err(LoadError::Net(NetError::EgressBlocked))` を variant で検知**〔take_pending の Some でなく＝Minor-1〕→pending/top を worker に格納。`egress_consent_page(spec)`＝dogfood 描画（遷移先・Cookie/param 由来タグ強調・to_curl・全動的値 escape_html）＋決定リンク `about:egress/{allow,strip,allow-always,strip-always,cancel}`。`navigate` 冒頭で `about:egress/*` を傍受→`handle_egress_decision`＝**全決定を元 top_url へ再ナビ**し guard の once/永続 policy で gate hop verdict を制御（in-loop Strip と対称・cookie を正しく抑止）。stale/二重クリックは home フォールバック。about:network に `EgressBlocked→"egress 停止"` 追加。shell テスト 4 本。

## 2. 設計上の判断（要 ratify＝独立設計レビュー APPROVE 済）

roadmap/23 §7.3 は httpmin の戻り契約を「**2 値化 or out-param**」へ変えると明記していたが、**同じ目的（rich payload を Copy enum に載せない）を戻り契約を変えずに side-channel hook で達成**した＝`EgressHook::on_gate(spec)` で payload を hook 実装（EgressGuard）内部へ捕捉し `FetchError::EgressBlocked` は純シグナル。**利点**＝`fetch`/`fetch_with` の戻り型不変ゆえ hal-android の `httpmin::fetch` 直呼びが透過（out-param も 2 値 enum も強いない）・`SpecObserver`（net-inspector）と注入機構が同形で二重モデルを作らない。**独立設計レビュー APPROVE**（doc-debt note 追記が条件→roadmap/23 §7.3・§9 に追記済）。⚠️`EgressHook` は受動的 observe と違い chain 停止・query/cookie 改変の **control 権限**を持つ点は trait doc に明記（Nit-5）。

## 3. 独立レビュー（2 段）

- **設計レビュー**（計画 implement/30）＝**REQUEST_CHANGES→回収→APPROVE**。ゲート＝**Major-1**（consent の strip 再ナビが宛先 cookie を抑止できない非対称＝fresh hop-0 nav で jar が cookie を再付与）→**全決定を元 top_url へ再ナビ＋once オーバーライドの統一方式**で in-loop Strip と対称化して解決（cookie も抑止）。Minor-1（検知は NetError variant 駆動・arm で pending clear）・Minor-2（cross-site E2E は 127.0.0.1 vs localhost の別 host 文字列）・Minor-3（same_site はドット境界ガード＋adversarial test）・Nit-2/3/4/5 も回収。side-channel 逸脱は APPROVE。
- **コードレビュー**（実装）＝**APPROVE**（Blocker/Major/Minor **0**・Nit 2 のみ）。全観点を実コード＋406 緑＋clippy で CONFIRMED（engine diff 空／byte 一致＝httpmin テスト削除ゼロ／same_site 安全側 truth-table／fail-open なし／RefCell 二重借用 panic なし／Major-1 を E2E 2 本で行動実証／escape_html 漏れなし）。**Nit-1**（pending 欠落時に top も捨てる＝on_gate 先行の不変条件ゆえ実害なし・コメント追記で回収）・**Nit-2**（armed は使用後リセットされない＝over-gate は安全側・現状維持推奨）。

## 4. 次のおすすめ順

1. **`policy-store-android`（実機・前 handoff §4 ①）** — **実機接続後の最有力**。Android に SharedPreferences ベースの Java shell 永続層を建て、per-site「常に全取得」再訪保持＋blacklist（Exact/HostSuffix/PathPrefix＋wildcard 昇格）を loading-panel に載せる。blacklist 作成の production 呼び手はここ。⚠️host `resource_policy`（Rust）と並行 Java 実装。
2. **`cookie-policy`（roadmap/21 §4・host 先行・中）** — per-origin cookie allow/deny/session の純ロジック（`fetchmin::policy` に追加）＋jar hook gate＋`StateStore` 永続＋shell UI。**egress-consent と同流儀（fetchmin::policy／StateStore 永続／shell UI）で基盤が揃っている**。Android は roadmap/06 §8 の hal-android fetchmin 配線が前提（現状 bare httpmin＝jar 無し）。
3. **Android の egress/Network enforce 配線**（roadmap/06 §8 後） — hal-android を fetchmin 経由にする（現状 `httpmin::fetch` 直呼び＝cookie/cache/egress を通らない）。これが済むと egress-consent/cookie-policy/net-inspector が Android でも効く。⚠️大物（AndroidNet の状態層配線）。
4. `request-spec` forward（編集付き再送 UI・エクスポート共有インテント・POST/Referer）／C ビューポート単位描画（大物・設計から）／doc-debt。

## 5. ⚠️doc-debt / 既知

- **本 closure 由来の clippy ゼロ**を確認。**既存 doc-debt（未変更・本 closure 外）**: `fetchmin/src/cookie.rs:405` bool 簡約／`shell-host/src/main.rs:1412` if-collapse（既存のキー入力ハンドラ・本 closure 未変更）／`httpmin/src/tests.rs` `manual_repeat_n`／`hal-android` `net.rs:139`・`session.rs` video_rect_px／`hal-host` spawn_server complex-type（test）／`layout`/`style`/`engine` の既存複数。いずれも触っていない。
- **honest scope（本 closure）**: 永続 `Block`（毎回黙って拒否）は v1 範囲外（per-nav の cancel でカバー）。SameSite/third-party 精緻判定は roadmap/06 §6 の POST 対応時。PSL 縮約版同梱は backlog（安全性の前提でない）。tracking denylist の外部リスト化は backlog。**編集付き再送（RequestSpec の per-item edit UI）は request-spec forward**。**Android の対話 UI（overlay パネルの egress モーダル）と enforce 配線は後続**。
- **architecture 昇格予約**: httpmin `EgressHook` 契約・fetchmin::policy・`NetError::EgressBlocked`・HostNet arm/take → `architecture/02`（Net/HTTP 状態層）／egress 同意 UI → `architecture/00`（shell 診断/ポリシー面）へ検証後に吸収。closure `egress-consent` は GLOSSARY へ追記済。

## 6. 作業教訓（本セッション）

- **設計正典が「A or B」の選択肢を挙げた理由を突き止めると、C（別解）が正当化できる**: roadmap/23 の「2 値化 or out-param」の**唯一の理由**は「Copy enum に payload 不可」。side-channel hook はこれを別機構（既存の SpecObserver 型）で満たす＝目的同一・リップル最小。逸脱は実装計画を設計増分として独立レビューへ掛けて ratify（loading-panel/net-inspector と同じリズム）。
- **正規化の非対称は egress でも罠（設計レビュー Major-1）**: consent の「strip」を宛先へ fresh 再ナビすると jar が cookie を再付与し「外したはず」が外れない。**gate hop の verdict を制御する（元 top_url 再ナビ＋once）＝in-loop Strip と対称にする**のが正解。net-inspector の「判定の権威を持つ層で確定」教訓と同型。
- **PSL 不採用の安全側性は adversarial truth-table で証明する**: `notevil.com`/`evil.com`・`co.jp`・IP・bare TLD・loopback 名を明示テスト＝「誤分類は必ず Gate 側」を機械的に担保。ドット境界ガード（`cookie.rs::domain_match` 同基準）が肝。
- **enum variant 追加はコンパイル連動で不可分**: 既存 enum（FetchError/NetError/Disposition）に variant を足すと網羅 match 消費側が全 crate で破綻＝building な粒度の最小単位が「全 crate」になるため 1 commit にまとめた（新規型追加の net-inspector が per-crate commit できたのと対照）。
