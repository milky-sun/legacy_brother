# implement/30 — egress-consent（redirect の egress 同意・host 先行）

> 状態: 実2b 実装済・検証要（host 完結・独立設計/コードレビュー APPROVE→回収済・`cargo test --workspace` 406 緑・実機 Android enforce 配線は architecture/02 §5.7 後の別 closure） · 最終更新: 2026-07-22 · SoT: 設計正典＝[`architecture/02 §6.3`](../design/architecture/02_hal_contract.md)（egress ポリシー・分類・PSL デグレード）＋[`architecture/02 §6.3`](../design/architecture/02_hal_contract.md)（RequestSpec 一本化・`take_pending_request`）。本 doc は実装配線（コードアンカー付き）。
> closure: `egress-consent`（`site-policy` phasing ③・`request-spec` phasing ③）。前提 closure＝`request-spec-core`（完遂）・`net-inspector`（完遂＝本 closure の土台）。
> **本 closure は host 先行**。Android の enforce 配線は [`architecture/02 §5.7`](../design/architecture/02_hal_contract.md)（hal-android fetchmin 配線）後の別 closure。本 closure で hal-android に触れるのは**共有 enum 消費側の網羅 match への腕追加のみ**（workspace green 維持のため機械的に必須・enforce ではない）。

## 0. 目的と honest scope

**目的**: redirect が cross-site へ追跡データ（cookie／tracking param）を運ぶとき、top-level ナビでは**停止してユーザーに提示**（go／データを外して行く／やめる）、サブリソースでは**黙って strip** する。ユーザー決定は per-destination で永続（AlwaysAllow／AlwaysStrip）できる。net-inspector の `RequestSpec` 基盤（httpmin observer・fetchmin 記録・Net 実装内状態）をそのまま egress gate の回収経路へ一般化する。

**honest scope（v1・本 closure で解く範囲）**:
- ✅ egress 分類（Auto／Strip／Gate）＝`fetchmin::policy` 純ロジック（PSL 誤分類は必ず Gate 側）。
- ✅ top-level 停止（interactive gate）→ shell 同意ページ（go／strip／cancel＋「常に許可／常に strip」の記憶）→ 再ナビ。
- ✅ サブリソースは silent strip（追跡 param 除去・cross-site cookie 抑止）。
- ✅ per-destination 永続ポリシー `AlwaysAllow`／`AlwaysStrip`（既定 `Prompt`）。
- ✅ `NetError::EgressBlocked`＋hal-android の網羅 match 腕追加（enforce 配線は別）。
- ⛔ **範囲外（backlog・honest）**: 永続 `Block`（毎回黙って拒否）＝v1 は per-nav の cancel でカバー・恒久ブロックは後続。SameSite/third-party 精緻判定（architecture/02 §5.5 と同じく POST 対応時）。PSL 縮約版同梱（尋ねる回数の UX 改善であって安全性の前提でない・§5）。tracking denylist の外部リスト化。編集付き再送（RequestSpec の per-item edit UI）＝`request-spec` forward。Android の対話 UI（overlay パネルの egress モーダル）。

## 1. 設計上の判断（レビュー観点・要 ratify）

architecture/02 §6.3 は httpmin の戻り契約を「**2 値化（`Outcome::{Response, EgressGate}`）または `&mut Option<EgressGate>` out-param**」へ変えると書く。理由は「`FetchError`／`NetError` が Copy・payload 無しゆえ rich data（EgressGate）をエラー enum に載せられない」こと。

**本 plan は同じ目的（payload をエラー enum に載せない）を、戻り契約を変えずに達成する**——`net-inspector` の `SpecObserver` と**同型の side-channel hook** で。すなわち:

- httpmin に `EgressHook` trait（`FetchOptions.egress`）を additive 追加。gate 該当 hop で httpmin は **hook に blocked spec を渡し**（`on_gate(spec)`）、`Err(FetchError::EgressBlocked)`（Copy・シグナルのみ・payload 無し）を返す。
- rich data（`RequestSpec`）は hook 実装（fetchmin `EgressGuard`）の内部状態へ捕捉される（`FirstSpecCapture` が spec を控えるのと同型）。
- ∴ **`httpmin::fetch`／`fetch_with` の戻り型は `Result<FetchResponse, FetchError>` のまま**＝hal-android の `httpmin::fetch` 直呼び（`crates/hal-android/src/net.rs:82`）は**透過**（out-param も 2 値 enum も強いない）。

**なぜ逸脱が正当か（レビューで裏取り対象）**:
1. architecture/02 §6.4 が「2 値化 or out-param」を挙げた**唯一の理由**は「Copy enum に payload を載せられない」。side-channel hook はこの制約を**別解**で満たす（enum は純シグナルのまま・payload は hook 状態へ）。目的は同一。
2. side-channel は本 codebase が既に採る型（`SpecObserver`＝net-inspector・`set_force_revalidate`＝Net 実装内状態を inherent で駆動・`take_pending_request`＝architecture/02 §6.3 が名指す inherent getter）と**注入機構（`FetchOptions`・None 既定）が同形**。二重モデルを作らない。**ただし `EgressHook` は受動的 observe（`SpecObserver`）と違い chain 停止・query/cookie 改変の control 権限を持つ**（質的差・Nit-5）——observe と control の別を trait doc コメントに明記する。
3. **リップル最小**: 戻り契約を変えると `fetch`/`fetch_with` の全呼び手（hal-android 含む）＋既存全テストが破綻する。side-channel なら enum に 1 variant 足すだけ（`FetchError`／`NetError` の網羅 match 消費側に腕追加＝architecture/02 §6 closure-3 が既に予告した hal-android `load_error_code` の 1 腕と同カテゴリの機械的追加）。

> **レビュー結果（2026-07-22・独立設計レビュー）**: この逸脱は **APPROVE**（doc-debt note 追記が条件）。デモ特例 §5.1（独立 APPROVE＋ログ機構）で ratify 相当。→ architecture/02 §6.3・§9 に side-channel hook 採用の doc-debt note を追記済（本 closure）。ゲートは Major-1（strip の cookie 抑止未達）のみで、**元 top_url 再ナビ＋once オーバーライドの統一方式**（§2.3・§2.7）で in-loop Strip と対称化して解決。Minor-1（検知は NetError variant で駆動・arm で pending clear）・Minor-2（cross-site E2E は 127.0.0.1 vs localhost・§4.4）・Minor-3（same_site はドット境界ガード・§2.2）・Nit-2/3/4/5 も本改訂で回収。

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
  - host 完全一致（大小無視・urlmin が小文字保証）→ true。
  - dotted-suffix 一致（短い側が長い側の suffix で、かつ**境界がドット**）→ true。**素の `ends_with` は危険**（`notevil.com`.ends_with(`evil.com`) が真）ゆえ、`crates/fetchmin/src/cookie.rs:451-461` の `domain_match`（`host.len() > domain.len() && host.ends_with(domain) && host.as_bytes()[host.len()-domain.len()-1] == b'.'`）と**同じドット境界ガード**を双方向に適用する。IP は等価のみ（`cookie.rs:482` `is_ip`）。
  - **誤分類は必ず安全側（Minor-3）**: 公開サフィックスを共有する別登録ドメイン（`a.example.com` vs `b.example.com`・`a.co.jp` vs `b.co.jp`）は「互いに suffix でない」→ false（＝cross-site＝Gate 側）に安全に倒れる（over-ask のみ）。cross-site を same-site と誤って黙って通すことは**しない**（architecture/02 §6.3）。**adversarial truth-table 必須**: `notevil.com` vs `evil.com`＝cross-site／`sub.example.com` vs `example.com`＝same_site／`a.example.com` vs `b.example.com`＝cross-site（over-ask）。
- **tracking denylist**（`const TRACKING_PARAMS: &[&str]`）: `utm_source/utm_medium/utm_campaign/utm_term/utm_content/gclid/fbclid/msclkid/mc_eid/igshid/_hsenc/_hsmi`（architecture/02 §6.3 の代表集合）。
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
  - フィールド: `policies: BTreeMap<String, EgressPolicy>`（destination host → policy・StateStore blob から復元）／`interactive: bool`（fetch ごとに Net 実装が設定）／`pending: Option<RequestSpec>`（gate 捕捉・take で回収）／`once: Option<OnceDecision>`（**Major-1 回収**＝consent 決定の 1-fetch 限定オーバーライド。`enum OnceDecision { Allow, Strip }`）／`dirty: bool`（policy 変更の永続フラグ）。
  - `impl EgressHook`: `classify` は base verdict を `policy::classify(to.host の policy〔無ければ Prompt〕, ...)` で得る。**base が `Stop` の時だけ** `once` を消費して `Allow→Auto` / `Strip→Strip{strip_tracking, drop_cookie:!same_site}` に振り替える（base≠Stop の hop では once を消費しない＝実 gate hop まで温存）。`on_gate(spec)` は `self.pending = Some(spec)`。
  - `EGRESS_POLICY_KEY: &str = "egress_policy"`／`serialize`/`deserialize`（cookie blob 同型の行指向・`host\tpolicy` タブ区切り・**破損行・未知トークンは skip＝空に倒す**＝将来の `Block` トークン等を forward-compat に吸収・Nit-3）。
  - `set_policy(&mut self, host, policy)`（dirty 立て）・`take_pending() -> Option<RequestSpec>`・`set_once(&mut self, OnceDecision)`／`clear_pending(&mut self)`（arm 時に stale 窓を閉じる・Minor-1）・`load`/`persist`（StateStore・cookie の `load_jar`/`persist_jar` と同型）。
  - **once の寿命**: HostNet.fetch は呼び出し末尾で必ず `once=None`（消費有無に関わらず 1-fetch 限定にリセット）。単一イベントループゆえ set→fetch→clear は同スレッド逐次で race なし。
- **`Disposition::EgressBlocked`** を追加（net-inspector ログに blocked 遷移を honest に残す・about:network で「egress 停止」表示）。
- **`fetch` に `egress: Option<&mut EgressGuard>` を末尾追加**（`log` の次・呼び手は hal-host のみ）。`FetchOptions.egress` へ `egress.map(|g| g as &mut dyn EgressHook)` で渡す。
  - `httpmin::fetch_with` が `Err(FetchError::EgressBlocked)` を返したら: log へ `Disposition::EgressBlocked`・status=0・`capture.spec`（元 hop の spec）を push し（既存 Err 経路 `:207-219` を EgressBlocked 分岐で拡張）、`Err(FetchError::EgressBlocked)` をそのまま返す（pending は guard 内に既に載っている）。persist_jar は現行 Err 同様通さない。
- **署名リップル**: `fetch` の呼び手は hal-host 1 箇所のみ（`crates/hal-host/src/net.rs:105`）。net-inspector と同じく内部 crate の署名拡張ゆえ hal::Net trait 無改変。

### 2.4 hal（`crates/hal/src/lib.rs`）— NetError variant

- **`NetError::EgressBlocked`** を追加（Copy・payload 無し）。engine は `NetError` を opaque wrap（`engine/src/lib.rs:173` の `map_err(LoadError::Net)`）ゆえ engine ロジック無改変（recompile のみ）。

### 2.5 hal-host（`crates/hal-host/src/net.rs`・`lib.rs`）— arm／take／map_err

- HostNet に追加: `egress: RefCell<fetchmin::EgressGuard>`（`new` で `EgressGuard::load(&state)`）／`armed: RefCell<Option<String>>`（arm 済み top-level URL）。
- inherent（`set_force_revalidate` 前例と同型・trait 無改変）:
  - `arm_egress_gate(&self, top_url: &str)` → `*self.armed.borrow_mut() = Some(top_url.into())` ＋ `self.egress.borrow_mut().clear_pending()`（**stale pending の窓を閉じる・Minor-1**）。**once は clear しない**（decision handler が set した once を arm で消さないため）。
  - `take_pending_request(&self) -> Option<RequestSpec>` → `self.egress.borrow_mut().take_pending()`。architecture/02 §6.3 の契約名。
  - `set_egress_policy(&self, host: &str, policy)` → guard.set_policy＋`persist`（`state`）。
  - `set_egress_once(&self, OnceDecision)` → guard.set_once（decision handler が再ナビ前に呼ぶ）。
- `fetch(url)`（`:77-124`）:
  - HTTP 経路の前に `let interactive = self.armed.borrow().as_deref() == Some(url); self.egress.borrow_mut().interactive = interactive;`（**byte 同一 URL 一致＝architecture/02 §6.3 の配線不変条件**。engine.load は同じ url を net.fetch へ素通し＝`engine/src/lib.rs:172-173`）。
  - `fetchmin::fetch(..., Some(&mut self.log.borrow_mut()), Some(&mut self.egress.borrow_mut()))`。**RefCell 二重借用に注意**: log と egress を同時に borrow_mut するため、両者は別 RefCell（OK）。guard は自身の内部状態のみ操作し jar/state を触らない（policy 永続は fetch 外の `set_egress_policy` のみ）ゆえ競合なし。
  - **末尾で `self.egress.borrow_mut().once = None`**（once は 1-fetch 限定・消費有無に関わらずリセット）。
  - `map_err` に `FetchError::EgressBlocked => NetError::EgressBlocked` を追加（`:158-167`・網羅 match）。
  - file:// 経路（`:79-98`）は egress 無関係（redirect 無し）＝無改変。
- **`lib.rs` 再エクスポート**: `pub use fetchmin::EgressPolicy;`（shell が policy を driving・net-inspector の `RequestRecord`/`to_curl` 再エクスポートと同箇所）。`Disposition::EgressBlocked` は既存再エクスポートに含まれる。

### 2.6 hal-android（`crates/hal-android/src/net.rs`・`session.rs`）— 網羅 match の腕追加（enforce ではない）

workspace green 維持のため共有 enum の消費側に機械的追加（**enforce 配線は本 closure 範囲外**＝architecture/02 §6 closure-3 の予告どおり）:
- `net.rs:104-112` `map_err`（FetchError 網羅）: `FetchError::EgressBlocked => NetError::EgressBlocked` を追加。hal-android は `httpmin::fetch` 直呼び（fetchmin 非依存・egress hook 未注入）ゆえ **EgressBlocked は実際には発生しない**（防御的腕・test で map のみ確認）。
- `session.rs:247-256` `load_error_code`（NetError 網羅）: `LoadError::Net(NetError::EgressBlocked) => CODE_EGRESS_BLOCKED` を追加。`CODE_EGRESS_BLOCKED: i32 = -10`（`:19-28` の連番）。`load_error_code_covers_table` テスト（`:327`）へ 1 行追加。
- net.rs の map_err テスト（`:598`）へ 1 行追加。

### 2.7 shell-host（`crates/shell-host/src/main.rs`）— arm／同意ページ／再ナビ

- **arm**: `load_or_internal`（`:394`）で internal でない URL の `engine.load` 直前に `self.net.arm_egress_gate(url)`（byte 同一 URL）。
- **worker 状態追加**: `EngineWorker.pending_egress: Option<httpmin::spec::RequestSpec>`（gate hop の spec・`hal_host` 再エクスポート型）／`pending_egress_top: Option<String>`（gate が起きた**元ナビ URL**＝再ナビの起点。arm した top_url と同じ）。
- **EgressBlocked 検知（Minor-1＝variant で駆動）**: `navigate`（`:370`）の `load_or_internal` 呼び出しが `Err` を返す前に、egress を **error variant で**識別する。`load_or_internal` を `Result<Document, LoadOutcome>` 相当へ小拡張し、`engine.load` の `Err(LoadError::Net(NetError::EgressBlocked))` を明示 match したときだけ `self.net.take_pending_request()` を呼ぶ（`take_pending` の Some を検知トリガにしない＝stale 誤起動を防ぐ）。EgressBlocked のとき:
  - `self.pending_egress = take_pending_request()`・`self.pending_egress_top = Some(url.into())`。
  - 同意 overlay＝`egress_consent_page(&spec)` を組み overlay に載せる（履歴に積まない・error_page と同型 `:385-390`）。**変更しない他の LoadError（Net の他 variant・UnsupportedContent・InvalidUrl）は現行どおりエラー文字列 overlay**。
- **同意 overlay**（`egress_consent_page(&spec)`・`network_page` と同流儀の自作エンジン描画）: 遷移先 URL・運ばれる Cookie／tracking param（由来タグ強調）・`to_curl`（読み取り）を表示。決定リンク:
  - `about:egress/allow`（今回だけ go）／`about:egress/strip`（**tracking param＋cross-site cookie を外して** go）／`about:egress/allow-always`（この destination を常に許可）／`about:egress/strip-always`（常に strip）／`about:egress/cancel`（やめる）。
  - **文言（Major-1）**: strip は「トラッキング param と cross-site cookie を外して行く」と明記（下記の再ナビ機構で実際に cookie を落とす）。
- **決定リンクの傍受（Major-1 統一方式＝全決定を元 top_url へ再ナビ）**: リンククリックは `ClickAction::Navigate(href)`→`nav_url`→`Request::Navigate`→`navigate` を流れる。`navigate` 冒頭で `url.starts_with("about:egress/")` を傍受し `handle_egress_decision`（`self.pending_egress`/`pending_egress_top` を消費）:
  - 決定は **gate hop を直接 hop 0 化せず、元 top_url を再ナビして chain を再実行**する。gate hop の verdict は guard の once／永続 policy が制御する（＝in-loop Strip と対称・cookie を正しく抑止）。宛先 host＝`pending_egress` spec の `url.host`。
  - `allow` → `self.net.set_egress_once(Allow)`；`nav_url(top)`（gate hop で once=Allow→Auto＝全データ運搬）。
  - `strip` → `set_egress_once(Strip)`；`nav_url(top)`（gate hop で once=Strip→`Strip{strip_tracking, drop_cookie}`＝param 除去＋cross-site cookie 抑止）。
  - `allow-always` → `set_egress_policy(to_host, AlwaysAllow)`；`nav_url(top)`（gate hop で policy→Auto）。
  - `strip-always` → `set_egress_policy(to_host, AlwaysStrip)`；`nav_url(top)`（gate hop で policy→Strip）。
  - `cancel` → `pending_egress=None`；overlay をクリアし現ページへ（履歴に前ページ無し＝初回ナビ gate の cancel は `about:home` へフォールバック・Nit-4）。
  - いずれも決定消費後 `self.pending_egress=None`・`pending_egress_top=None`。
- **Nit-2（spec の別種を混同しない）**: net-inspector ログの `capture.spec`（first-hop）と consent の `pending`（gate hop＝`on_gate`）は**別 spec**。consent は必ず `take_pending_request()` の gate spec を使う。実装にインラインコメントを付す。
- **about:network 拡張**: `network_page`（`:653`）の `Disposition` match（`:664-668`）に `hal_host::Disposition::EgressBlocked => "egress 停止"` を追加（既存 3 分岐＋1）。
- **about:home ヘルプ**: egress 同意の 1 行を追記（任意）。

> **shell 再構成の最小化**: egress 分岐は `navigate`（と decision 傍受）へ局所化し、`reload` は当面 arm のみ（reload での gate は次段——reload 経路の gate も同 overlay で拾えるが v1 は navigate 主眼）。net-inspector まで積んだ既存経路（error overlay・history）へのリップルを最小化する。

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
4. **hal-host E2E（ローカル HTTP サーバ・`spawn_server` 流用）**: **cross-site は `127.0.0.1` と `localhost` の別 host 文字列で作る（Minor-2）**——共に loopback だが `same_site("127.0.0.1","localhost")==false`。`spawn_server` の bind は 127.0.0.1 のまま、redirect の `Location` を `http://localhost:<port>/…`（or 逆）にして cross-site 遷移を励起する（別ポートは同一 host＝same_site→Auto ゆえ gate 不可・同一 host＋tracking も same_site 短絡で Auto に落ちるため使わない）。arm 時に cross-site redirect（cookie or tracking 付き）で `EgressBlocked`＋`take_pending_request` が gate spec を返す／arm しない（サブリソース相当 URL）で silent strip（追従して 200・tracking 除去と cross-site cookie 抑止を echo で確認）／arm しても same-site redirect は素通し（`e2e_cookie_roundtrip_via_redirect:292` が**期待値無改変で緑**＝同一 host の 302 は Auto）。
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
