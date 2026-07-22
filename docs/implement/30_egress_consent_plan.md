# implement/30 — egress-consent（redirect の egress 同意・host 先行）

> 状態: 実1 Plan済 · 最終更新: 2026-07-22 · SoT: 設計正典＝[`roadmap/21 §5`](../design/roadmap/21_site_policy.md)（egress ポリシー・分類・PSL デグレード）＋[`roadmap/23 §4.2/§7.3`](../design/roadmap/23_request_spec.md)（RequestSpec 一本化・`take_pending_request`）。本 doc は実装配線（コードアンカー付き）。
> closure: `egress-consent`（`site-policy` phasing ③・`request-spec` phasing ③）。前提 closure＝`request-spec-core`（完遂）・`net-inspector`（完遂＝本 closure の土台）。
> **本 closure は host 先行**。Android の enforce 配線は [`roadmap/06 §8`](../design/roadmap/06_http_state.md)（hal-android fetchmin 配線）後の別 closure。本 closure で hal-android に触れるのは**共有 enum 消費側の網羅 match への腕追加のみ**（workspace green 維持のため機械的に必須・enforce ではない）。

## 0. 目的と honest scope

**目的**: redirect が cross-site へ追跡データ（cookie／tracking param）を運ぶとき、top-level ナビでは**停止してユーザーに提示**（go／データを外して行く／やめる）、サブリソースでは**黙って strip** する。ユーザー決定は per-destination で永続（AlwaysAllow／AlwaysStrip）できる。net-inspector の `RequestSpec` 基盤（httpmin observer・fetchmin 記録・Net 実装内状態）をそのまま egress gate の回収経路へ一般化する。

**honest scope（v1・本 closure で解く範囲）**:
- ✅ egress 分類（Auto／Strip／Gate）＝`fetchmin::policy` 純ロジック（PSL 誤分類は必ず Gate 側）。
- ✅ top-level 停止（interactive gate）→ shell 同意ページ（go／strip／cancel＋「常に許可／常に strip」の記憶）→ 再ナビ。
- ✅ サブリソースは silent strip（追跡 param 除去・cross-site cookie 抑止）。
- ✅ per-destination 永続ポリシー `AlwaysAllow`／`AlwaysStrip`（既定 `Prompt`）。
- ✅ `NetError::EgressBlocked`＋hal-android の網羅 match 腕追加（enforce 配線は別）。
- ⛔ **範囲外（backlog・honest）**: 永続 `Block`（毎回黙って拒否）＝v1 は per-nav の cancel でカバー・恒久ブロックは後続。SameSite/third-party 精緻判定（roadmap/06 §6 と同じく POST 対応時）。PSL 縮約版同梱（尋ねる回数の UX 改善であって安全性の前提でない・§5）。tracking denylist の外部リスト化。編集付き再送（RequestSpec の per-item edit UI）＝`request-spec` forward。Android の対話 UI（overlay パネルの egress モーダル）。

## 1. 設計上の判断（レビュー観点・要 ratify）

roadmap/23 §7.3 は httpmin の戻り契約を「**2 値化（`Outcome::{Response, EgressGate}`）または `&mut Option<EgressGate>` out-param**」へ変えると書く。理由は「`FetchError`／`NetError` が Copy・payload 無しゆえ rich data（EgressGate）をエラー enum に載せられない」こと。

**本 plan は同じ目的（payload をエラー enum に載せない）を、戻り契約を変えずに達成する**——`net-inspector` の `SpecObserver` と**同型の side-channel hook** で。すなわち:

- httpmin に `EgressHook` trait（`FetchOptions.egress`）を additive 追加。gate 該当 hop で httpmin は **hook に blocked spec を渡し**（`on_gate(spec)`）、`Err(FetchError::EgressBlocked)`（Copy・シグナルのみ・payload 無し）を返す。
- rich data（`RequestSpec`）は hook 実装（fetchmin `EgressGuard`）の内部状態へ捕捉される（`FirstSpecCapture` が spec を控えるのと同型）。
- ∴ **`httpmin::fetch`／`fetch_with` の戻り型は `Result<FetchResponse, FetchError>` のまま**＝hal-android の `httpmin::fetch` 直呼び（`crates/hal-android/src/net.rs:82`）は**透過**（out-param も 2 値 enum も強いない）。

**なぜ逸脱が正当か（レビューで裏取り対象）**:
1. roadmap/23 が「2 値化 or out-param」を挙げた**唯一の理由**は「Copy enum に payload を載せられない」。side-channel hook はこの制約を**別解**で満たす（enum は純シグナルのまま・payload は hook 状態へ）。目的は同一。
2. side-channel は本 codebase が既に採る型（`SpecObserver`＝net-inspector・`set_force_revalidate`＝Net 実装内状態を inherent で駆動・`take_pending_request`＝roadmap/23 §4.2 が名指す inherent getter）と**完全に同流儀**。二重モデルを作らない。
3. **リップル最小**: 戻り契約を変えると `fetch`/`fetch_with` の全呼び手（hal-android 含む）＋既存全テストが破綻する。side-channel なら enum に 1 variant 足すだけ（`FetchError`／`NetError` の網羅 match 消費側に腕追加＝roadmap/21 §7 closure-3 が既に予告した hal-android `load_error_code` の 1 腕と同カテゴリの機械的追加）。

> **⚠️レビュー必須確認**: この逸脱を APPROVE するか、roadmap の明記どおり 2 値化を求めるか。デモ特例 §5.1（独立 APPROVE＋ログ機構）で ratify 相当とする。逸脱を採るなら roadmap/23 §7.3 と §9 の「2 値化/out-param」記述へ doc-debt note（side-channel hook 採用）を追記する。

## 2. レイヤ別配線

### 2.1 httpmin（`crates/httpmin/src/lib.rs`・`src/spec.rs`）— hook＋gate 停止

- **`FetchError::EgressBlocked`** を追加（Copy・payload 無し・純シグナル）。`From<StreamError>` は無関係（StreamError 由来でない）。
- **`EgressVerdict`**（新 enum・httpmin 定義＝policy 詳細を持ち込まない機械的結果）:
  - `Auto`（そのまま追従）
  - `Strip { rewritten_query: Option<String>, drop_cookie: bool }`（tracking 除去後 query と cookie 抑止フラグ。httpmin は機械適用のみ）
  - `Stop`（停止＝gate。httpmin は blocked spec を hook へ渡し EgressBlocked を返す）
- **`EgressHook` trait**（`CookieJar`／`SpecObserver` と同位置の注入面）:
  - `fn classify(&mut self, from: &Url, to: &Url, cookie: Option<&str>, chain_depth: usize) -> EgressVerdict`
    — redirect 遷移 `from→to` を判定。`cookie`＝to へ載る Cookie ヘッダ値（既に jar が算出したもの）。判定に必要な追跡 param 抽出は hook 実装（fetchmin policy）が `to.query` から行う。**interactive／per-site policy を織り込んだ最終アクションを返す**（httpmin は interactive を知らない＝hook が Stop か Strip かを決める）。
  - `fn on_gate(&mut self, spec: RequestSpec)` — httpmin が停止した hop の blocked spec を渡す（hook が捕捉）。
- **`FetchOptions.egress: Option<&mut dyn EgressHook>`** を additive（`#[derive(Default)]` の None 既定で挙動不変）。
- **redirect ループ統合**（`fetch_with:146-212`・トップ方式）: 現状 hop の cookie を top で算出（`:168-171`）した直後、`hop > 0` かつ `opts.egress` が Some なら:
  - `prev`（前 hop の Url・ループ変数追加）を from、`current` を to として `egress.classify(prev, current, cookie.as_deref(), hop)` を呼ぶ。
  - `Auto` → 何もしない（現行どおり build_spec→送出）。
  - `Strip { rewritten_query, drop_cookie }` → `current.query = rewritten_query`（tracking 除去・**wire_safe を再検査**＝`:156` の既存ガードと同基準）＋`drop_cookie` なら `cookie = None`（cross-site cookie 抑止）。その後 build_spec→送出。
  - `Stop` → `let spec = spec::build_spec(&current, port, default_port, cookie.as_deref(), &[])` を組み `egress.on_gate(spec)` を呼び `return Err(FetchError::EgressBlocked)`。
  - `prev` は redirect 追従時（`:198-201`）に `prev = Some(current.clone())` で更新。
- **byte 一致・非回帰**: `opts.egress` が None なら classify は一切呼ばれず、既存の hop ループは無改変＝`send_request`→`build_spec/to_wire` の byte 一致（net-inspector 時に確立）を保つ。`prev` 追加は egress=None 経路の送出 wire に無影響。

> **spec モジュール**: `to_wire`/`build_spec`/`Source` は net-inspector で完成済（`spec.rs`）。egress の spec は既存 `build_spec` を再利用（gate hop の to へ向く送出記述子）。追加操作は不要（strip は httpmin の query 差し替えで済む・`spec::strip` は request-spec forward の per-item 編集用ゆえ本 closure では未配線のまま）。

### 2.2 fetchmin::policy（新規 `crates/fetchmin/src/policy.rs`）— 純ロジック

no_std・httpmin/urlmin のみ依存・**hal 非依存**。全て純関数＋データで host std テスト可。

- **`same_site(a: &Url, b: &Url) -> bool`**（登録ドメイン近似・PSL 不採用デグレード）:
  - host 完全一致（大小無視）→ true。
  - dotted-suffix 一致（`a.example.com` ⊃ `example.com`・逆も）→ true。ただし **TLD 直指定ガード**（末尾ラベルのみ一致＝`foo.com` vs `bar.com` の `com` 一致で true にしない・cookie.rs の Domain 拒否と同じ最小ガード＝`crates/fetchmin/src/cookie.rs:483` の label 分割を参考）。
  - **誤分類は必ず安全側**: 判定不能・曖昧（マルチラベル suffix `co.jp` 等）は false（＝cross-site 扱い＝Gate 側）に倒す。cross-site を same-site と誤って黙って通すことは**しない**（roadmap/21 §5）。
- **tracking denylist**（`const TRACKING_PARAMS: &[&str]`）: `utm_source/utm_medium/utm_campaign/utm_term/utm_content/gclid/fbclid/msclkid/mc_eid/igshid/_hsenc/_hsmi`（roadmap/21 §5 の代表集合）。
  - `has_tracking_params(query: Option<&str>) -> bool`
  - `strip_tracking(query: Option<&str>) -> Option<String>`（denylist の param を除去して再直列化・全除去なら None・key 大小無視）。spec.rs の `parse_params`/`serialize_params` と同基準の分解・再合成（fetchmin 内に最小複製 or spec 純関数を pub 化して借用——**実装時に spec 側 pub 化で重複回避を優先**）。
- **`EgressPolicy` enum**（per-destination・serde）: `Prompt`（既定）／`AlwaysAllow`／`AlwaysStrip`。（`Block` は v1 範囲外＝§0。）
- **`classify(from, to, cookie, policy, interactive, chain_depth) -> EgressVerdict`**（本体・httpmin::EgressVerdict を返す）:
  - `policy == AlwaysAllow` → `Auto`。
  - `policy == AlwaysStrip` → `Strip { strip_tracking(to.query), drop_cookie: !same_site(from,to) }`。
  - `policy == Prompt`（既定）:
    - `same_site(from, to)` → `Auto`（同一登録ドメイン内・HTTP→HTTPS 昇格・www 正規化・末尾スラッシュ・同一サイト 302 は同 host or dotted-suffix ゆえ Auto）。
    - cross-site かつ（cookie が非空 ∨ tracking param あり ∨ `chain_depth > EGRESS_CHAIN_MAX`）:
      - `interactive` → `Stop`。
      - `!interactive`（サブリソース）→ `Strip { strip_tracking(to.query), drop_cookie: true }`（黙って除去追従）。
    - cross-site だが cookie 空・tracking 無し・連鎖内 → `Auto`（無害な cross-site 遷移は尋ねない）。
  - `const EGRESS_CHAIN_MAX: usize`（連鎖上限・`MAX_REDIRECTS=10` 未満の値＝例 5）。
- **truth-table テスト**（host std・§4）: same-site 近似（完全一致／dotted-suffix／TLD 直指定 false／co.jp 安全側 false）・tracking 検出・strip 後 URL・cookie 有無での Gate/Auto・interactive での Stop/Strip 分岐・連鎖上限・**誤分類が必ず Gate 側**。

### 2.3 fetchmin（`crates/fetchmin/src/lib.rs`）— EgressGuard＋fetch 配線

- **`pub mod policy;`** を追加。`pub use policy::EgressPolicy;` 再エクスポート。
- **`EgressGuard`**（`httpmin::EgressHook` を実装・HostNet が所有＝jar と同じ流儀）:
  - フィールド: `policies: BTreeMap<String, EgressPolicy>`（destination host → policy・StateStore blob から復元）／`interactive: bool`（fetch ごとに Net 実装が設定）／`pending: Option<RequestSpec>`（gate 捕捉・take で回収）／`dirty: bool`（policy 変更の永続フラグ）。
  - `impl EgressHook`: `classify` は `to.host` の policy を引き（無ければ Prompt）`policy::classify(...)` へ委譲。`on_gate(spec)` は `self.pending = Some(spec)`。
  - `EGRESS_POLICY_KEY: &str = "egress_policy"`／`serialize`/`deserialize`（cookie blob 同型の行指向・`host\tpolicy` タブ区切り・破損は空）。
  - `set_policy(&mut self, host, policy)`（dirty 立て）・`take_pending() -> Option<RequestSpec>`・`load`/`persist`（StateStore・cookie の `load_jar`/`persist_jar` と同型）。
- **`Disposition::EgressBlocked`** を追加（net-inspector ログに blocked 遷移を honest に残す・about:network で「egress 停止」表示）。
- **`fetch` に `egress: Option<&mut EgressGuard>` を末尾追加**（`log` の次・呼び手は hal-host のみ）。`FetchOptions.egress` へ `egress.map(|g| g as &mut dyn EgressHook)` で渡す。
  - `httpmin::fetch_with` が `Err(FetchError::EgressBlocked)` を返したら: log へ `Disposition::EgressBlocked`・status=0・`capture.spec`（元 hop の spec）を push し（既存 Err 経路 `:207-219` を EgressBlocked 分岐で拡張）、`Err(FetchError::EgressBlocked)` をそのまま返す（pending は guard 内に既に載っている）。persist_jar は現行 Err 同様通さない。
- **署名リップル**: `fetch` の呼び手は hal-host 1 箇所のみ（`crates/hal-host/src/net.rs:105`）。net-inspector と同じく内部 crate の署名拡張ゆえ hal::Net trait 無改変。

### 2.4 hal（`crates/hal/src/lib.rs`）— NetError variant

- **`NetError::EgressBlocked`** を追加（Copy・payload 無し）。engine は `NetError` を opaque wrap（`engine/src/lib.rs:173` の `map_err(LoadError::Net)`）ゆえ engine ロジック無改変（recompile のみ）。

### 2.5 hal-host（`crates/hal-host/src/net.rs`・`lib.rs`）— arm／take／map_err

- HostNet に追加: `egress: RefCell<fetchmin::EgressGuard>`（`new` で `EgressGuard::load(&state)`）／`armed: RefCell<Option<String>>`（arm 済み top-level URL）。
- inherent（`set_force_revalidate` 前例と同型・trait 無改変）:
  - `arm_egress_gate(&self, top_url: &str)` → `*self.armed.borrow_mut() = Some(top_url.into())`。
  - `take_pending_request(&self) -> Option<RequestSpec>` → `self.egress.borrow_mut().take_pending()`。roadmap/23 §4.2 の契約名。
  - `set_egress_policy(&self, host: &str, policy)` → guard.set_policy＋`persist`（`state`）。
- `fetch(url)`（`:77-124`）:
  - HTTP 経路の前に `let interactive = self.armed.borrow().as_deref() == Some(url); self.egress.borrow_mut().interactive = interactive;`（**byte 同一 URL 一致＝roadmap/21 §5 の配線不変条件**。engine.load は同じ url を net.fetch へ素通し＝`engine/src/lib.rs:173`）。
  - `fetchmin::fetch(..., Some(&mut self.log.borrow_mut()), Some(&mut self.egress.borrow_mut()))`。**RefCell 二重借用に注意**: log と egress を同時に borrow_mut するため、両者は別 RefCell（OK）。ただし guard が jar/state を触らないこと（触る場合は借用競合）——guard は自身の内部状態のみ操作ゆえ安全。
  - `map_err` に `FetchError::EgressBlocked => NetError::EgressBlocked` を追加（`:158-167`・網羅 match）。
  - file:// 経路（`:79-98`）は egress 無関係（redirect 無し）＝無改変。
- **`lib.rs` 再エクスポート**: `pub use fetchmin::EgressPolicy;`（shell が policy を driving・net-inspector の `RequestRecord`/`to_curl` 再エクスポートと同箇所）。`Disposition::EgressBlocked` は既存再エクスポートに含まれる。

### 2.6 hal-android（`crates/hal-android/src/net.rs`・`session.rs`）— 網羅 match の腕追加（enforce ではない）

workspace green 維持のため共有 enum の消費側に機械的追加（**enforce 配線は本 closure 範囲外**＝roadmap/21 §7 closure-3 の予告どおり）:
- `net.rs:104-112` `map_err`（FetchError 網羅）: `FetchError::EgressBlocked => NetError::EgressBlocked` を追加。hal-android は `httpmin::fetch` 直呼び（fetchmin 非依存・egress hook 未注入）ゆえ **EgressBlocked は実際には発生しない**（防御的腕・test で map のみ確認）。
- `session.rs:247-256` `load_error_code`（NetError 網羅）: `LoadError::Net(NetError::EgressBlocked) => CODE_EGRESS_BLOCKED` を追加。`CODE_EGRESS_BLOCKED: i32 = -10`（`:19-28` の連番）。`load_error_code_covers_table` テスト（`:327`）へ 1 行追加。
- net.rs の map_err テスト（`:598`）へ 1 行追加。

### 2.7 shell-host（`crates/shell-host/src/main.rs`）— arm／同意ページ／再ナビ

- **arm**: `load_or_internal`（`:394`）で internal でない URL の `engine.load` 直前に `self.net.arm_egress_gate(url)`（byte 同一 URL）。
- **EgressBlocked 検知**: `load_or_internal` の `LoadError::Net(n)` 分岐（`:398-404`）で `NetError::EgressBlocked` を特別扱い。ただし現状 `load_or_internal` は `Result<Document, String>` を返し navigate/reload が overlay 化する。egress は「エラー文字列」でなく**同意ページ**を出すため、`load_or_internal` の戻りを拡張:
  - 案: `navigate`（`:370`）で `self.engine.load` を直接呼ぶ経路に egress 分岐を挿す。`load_or_internal` が `Err` を返す前に、`self.net.take_pending_request()` が `Some(spec)` なら pending_egress を worker に格納し**同意 overlay** を組む。
  - **worker 状態追加**: `EngineWorker.pending_egress: Option<httpmin::spec::RequestSpec>`（`hal_host` 再エクスポート型）。
  - 同意 overlay＝`egress_consent_page(&spec)`（`network_page` と同流儀の自作エンジン描画）: 遷移先 URL・運ばれる Cookie／tracking param（由来タグ強調）・`to_curl`（読み取り）を表示し、決定リンク:
    - `about:egress/allow`（今回だけ go）／`about:egress/strip`（外して go）／`about:egress/allow-always`（この destination を常に許可）／`about:egress/strip-always`（常に strip）／`about:egress/cancel`（やめる）。
  - overlay ゆえ履歴に積まない（error_page と同型・`navigate:385-390` の overlay 経路を流用）。
- **決定リンクの傍受**: リンククリックは `ClickAction::Navigate(href)`→`nav_url`→`Request::Navigate`→`navigate`→`load_or_internal` を流れる。`navigate`（or `load_or_internal` 冒頭）で `url.starts_with("about:egress/")` を傍受し `handle_egress_decision(url, width, scale)` へ:
  - 対象 URL＝`self.pending_egress` の spec から再構成した送出 URL（`hal_host::to_curl` でなく URL 部・spec.url＋query の `wire_string`）。**spec→URL 文字列**の再構成 helper が要る（spec.rs の `url_string` は private ゆえ、`hal_host` 経由で pub な `request_url(spec) -> String` を用意する or spec.rs の `url_string` を pub 化）。
  - `allow` → `nav_url(to_url)`（spec.url を直接 navigate＝hop 0 ゆえ元 gate 遷移は発生しない＝token 不要）。
  - `strip` → `nav_url(strip_tracking 適用後の to_url)`（fetchmin::policy::strip_tracking を hal_host 経由 pub で呼ぶ or shell が同 denylist を持たず hal_host に `strip_tracking_url(spec)` を用意）。
  - `allow-always` → `self.net.set_egress_policy(to_host, AlwaysAllow)` 後 `nav_url(to_url)`。
  - `strip-always` → `set_egress_policy(to_host, AlwaysStrip)` 後 `nav_url(strip 後 to_url)`。
  - `cancel` → `self.pending_egress = None`・overlay をクリアし現ページへ戻る（`make_rendered`）。
  - いずれも決定後 `self.pending_egress = None`。
- **about:network 拡張**: `network_page`（`:653`）の `Disposition` match（`:664-668`）に `hal_host::Disposition::EgressBlocked => "egress 停止"` を追加（既存 3 分岐＋1）。
- **about:home ヘルプ**: egress 同意の 1 行を追記（任意）。

> **shell 再構成の最小化**: `load_or_internal` の戻り型は変えず（`Result<Document, String>` 維持）、egress 分岐は `navigate`/`reload`/`handle_egress_decision` 側で `take_pending_request()` を見て overlay を差し込む。これにより net-inspector まで積んだ既存経路（error overlay・history）へのリップルを局所化する。

## 3. 鉄律の実証（本 closure の diff 期待）

- **engine 無改変**（`git diff crates/engine` 空）＝`NetError` opaque wrap で recompile のみ。
- **hal::Net trait 面無改変**＝arm/take/set_policy は HostNet inherent（`set_force_revalidate`/`request_log` 前例）。trait 変更は `NetError::EgressBlocked` の 1 variant additive のみ。
- **httpmin trait 面 additive のみ**＝`EgressHook`／`FetchOptions.egress`（既定 None で挙動不変）。`FetchError::EgressBlocked` は Copy 純シグナル。byte 一致は既存 httpmin テストが期待値無改変で緑。
- **fetchmin 内部署名拡張**（`fetch` に egress param）＝呼び手 hal-host 1 箇所。
- **hal-android は網羅 match の腕追加のみ**（enforce 未配線・EgressBlocked は hal-android では発生しない防御腕）。

## 4. 検証方針

1. **`fetchmin::policy` 単体（host std）**: §2.2 truth-table 全網羅。特に **PSL 誤分類が必ず Gate 側**・same-site 近似の TLD 直指定 false・co.jp 安全側・interactive での Stop/Strip 分岐・strip 後 query の byte。
2. **httpmin 拡張の単体**: egress=None で既存 redirect/cookie/条件付き GET テストが**期待値無改変で緑**（非回帰の芯）。egress hook を注入した mock で verdict=Stop で hop が止まり `on_gate` が呼ばれ `EgressBlocked` が返ること・verdict=Strip で query が書き換わり cookie 抑止されて追従すること・verdict=Auto で現行どおり。
3. **fetchmin::fetch**: egress=None で既存全テスト緑。egress=Some で Stop 時に `Err(EgressBlocked)`＋guard.pending が載る＋log に `EgressBlocked` 記録。AlwaysAllow/AlwaysStrip の per-site 分岐。policy blob の serialize/deserialize round-trip・破損空。
4. **hal-host E2E（ローカル HTTP サーバ・`spawn_server` 流用）**: cross-site 相当（別ポートを別 host に見立てる工夫 or 同 host で tracking param を付けた redirect）で arm 時に `EgressBlocked`＋`take_pending_request` が spec を返す／arm しない（サブリソース相当 URL）で silent strip（追従して 200・tracking 除去を echo で確認）／arm しても same-site redirect は素通し（`e2e_cookie_roundtrip_via_redirect:292` が**期待値無改変で緑**＝同一 host の 302 は Auto）。
5. **shell ラウンドトリップ（shell-host tests）**: `egress_consent_page` が spec の cookie/param を出す・decision URL 傍受（allow/strip/allow-always/strip-always/cancel）が正しい nav_url／set_egress_policy を駆動する純ロジックを worker レベルでテスト（`navigate_without_policy_does_not_autofetch:1588` と同型に doc/net を直接組む）。
6. **非回帰（最重要）**: `cargo test --workspace` 全緑（現 379＋新規）。egress ポリシー未設定（全既定 Prompt）で**良性 redirect が尋ねずに通る**＝same-site・cookie 空・tracking 無しは Auto。`render_fixture` で実サイト（example.com→iana.org 等）が gate されず通ること（same-site or 無害 cross-site）。
7. **clippy**: 本 closure 由来ゼロ（既存 doc-debt に上乗せしない）。

## 5. 実装順（各ステップ後に `cargo test -p <crate>` で緑を確認）

1. `fetchmin::policy`（純ロジック＋truth-table テスト）＝依存無し・最初に固める。
2. httpmin（`EgressVerdict`/`EgressHook`/`FetchOptions.egress`/`FetchError::EgressBlocked`/ループ統合）＋mock テスト。hal-host の map_err・hal-android の 2 match をこの時点で腕追加（FetchError variant 追加でコンパイル破綻するため同時）。
3. hal（`NetError::EgressBlocked`）＋hal-android `load_error_code` 腕（NetError variant 追加でコンパイル破綻するため同時）。
4. fetchmin（`EgressGuard`/`Disposition::EgressBlocked`/`fetch` egress param）＋テスト。hal-host の fetch 呼び出しを同時修正。
5. hal-host（arm/take/set_policy/interactive 配線/再エクスポート）＋E2E。
6. shell-host（arm/同意ページ/decision 傍受/再ナビ/about:network 拡張）＋テスト。
7. `cargo test --workspace`＋clippy＋`git diff crates/engine crates/hal/src`（trait 面確認）＋`render_fixture` 回帰。

## 6. 独立レビューの掛け方

- **設計レビュー**（本 plan）: §1 の逸脱（side-channel hook vs roadmap の 2 値化）の是非・分類 truth-table の安全側網羅・shell ラウンドトリップの fail-open 有無（arm の byte 一致不変条件・decision 傍受の取りこぼし）を観点に APPROVE まで回す。
- **コードレビュー**（実装）: 鉄律 diff（engine/hal trait）・byte 一致（httpmin egress=None）・PSL 安全側・RefCell 二重借用・pending の取りこぼし/二重消費を観点に。
