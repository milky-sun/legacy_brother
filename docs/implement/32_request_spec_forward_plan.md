# implement/32 — request-spec forward（編集付き再送・host 完結増分）

> 状態: **完遂**（計画→独立設計レビュー APPROVE with minor〔Major-1 回収＝redirect 開示警告・Minor 4 回収〕→実装→独立コードレビュー **APPROVE**〔Blocker/Major 0・Minor 2 回収・Nit 2 据え置き〕）· closure=`request-spec-forward`（`request-spec` phasing 4・`net-inspector`／`egress-consent` の続き）· 対象=host（`about:network` で dogfood 検証。Android の overlay パネル・共有インテントは別 closure）· 設計正典＝[`architecture/02 §6.4`](../design/architecture/02_hal_contract.md)
>
> **検証**: `cargo test --workspace` **434 緑**（+12＝httpmin 3・fetchmin 4・hal-host 2・shell 3）。**engine/hal trait/hal-android 差分ゼロ**（鉄律実証＝fetchmin/hal-host/shell の 3 crate＋httpmin additive で完結）。本 closure 由来 clippy ゼロ。コードレビュー回収＝Minor-1（sensitive 判定重複→record ループ先頭で `has_cookie`/`has_param` を 1 回計算し共用）・Minor-2（非 sensitive redirect の弱注記テスト追加）。据え置き Nit＝DropParam の重複キー同名全削除（follow-up `Edit::DropParamAt`）・開示は redirect 済み record 限定 best-effort（follow-up＝fetch_spec への egress guard 導通で enforce 格上げ）。
>
> 前提: `request-spec-core`（[`implement/27`](27_request_spec_core_plan.md)）で `RequestSpec`・`build_spec`/`to_wire`/`to_curl`/`strip`/`apply_edit`（`crates/httpmin/src/spec.rs`）が揃い、`net-inspector`（[`implement/29`](29_net_inspector_plan.md)）で `SpecObserver`／`RequestRecord`／`HostNet::request_log()`／`about:network`（読み取り専用）が入った。本 closure は**その読み取り面を actionable にする**——ログ済みリクエストを（strip/drop 編集して）**再送**する。

## 0. スコープ判断——「forward の host 完結できる芯」だけを取る

`architecture/02 §6.4` の forward は「再送 UI・エクスポート共有インテント（Android）・POST/Referer/JS 発リクエスト」を束ねる広いフェーズ。このうち **host で完結し・trait 面/engine を触らずに価値が出る芯**は **編集付き再送（`fetch_spec`）** のみ。他は依存が実機/大物ゆえ honest に繰り延べる（§7）。

### 含む（host 完結）

1. **`fetch_spec` 再送機構**: ログ済み（または strip/drop 編集した）`RequestSpec` を **その spec の wire そのまま**で再送する経路を、httpmin（additive オプション）→ fetchmin（新関数・cache 迂回）→ HostNet（inherent メソッド・trait 不変）で通す。
2. **`about:network` の actionable 化**: 各ログ項目（spec を持つもの）に **[そのまま再送]／[cookie 無しで再送]／[param 無しで再送]／[この param を外して再送]** のリンクを出す。`navigate` 冒頭で `about:request/<action>/<idx>[/<paramidx>]` を傍受→spec を strip/`apply_edit` して `fetch_spec`→`about:network` へ戻り、新しいログ行で結果（status・size・送った spec）を見せる。

### 繰り延べ（明記・後続 closure）

- **任意値の Set 編集**（`Edit::SetHeader`/`SetParam` の自由入力）: engine の `about:` 機構は**リンク遷移のみ**でテキスト入力欄が無い。値は「どこかから」来る必要があり、host の link-only UI では表現不能。→ text 入力を持つ **Android overlay パネル**（forward の Android 増分）へ。host は **drop/strip 編集**（除去はリンクで表現可能・かつ privacy の主目的）に限定する。
- **エクスポート実行（共有インテント/クリップボード）**: `to_curl(spec)` は既に `about:network` に**表示**済み。共有インテント（`ACTION_SEND`）は Android・クリップボードは engine から叩けない。→ Android forward 増分。表示は据え置き。
- **POST/body**: `Method` は `Get` のみ・`RequestSpec` に body フィールド無し・`to_wire` は空行終端（`spec.rs:225`）・`hal::Net::fetch(&self, url:&str)` は GET 固定。POST は `Method::Post{body}`＋`to_wire` body 直列化（Content-Length）＋fetch 経路の method/body 引数＋**hal::Net trait 変更（＝engine 波及）** が必須。フォーム未実装ゆえ production 呼び手も無い。→ architecture/02 §5.5（フォーム）と一体で別 closure。
- **Referer 実送**: `Source::Referer`（`spec.rs:50-51`）は enum に前向き枠として在るが未使用。host 再送で親 URL を Referer に載せる導線は niche ゆえ本 closure では出さない（データモデル上は `Edit::SetHeader{"Referer",..}` で載る＝拡張余地は確保済み）。
- **再送結果のレンダリング**: 再送の**帰結は `about:network` のログ行**（disposition・status・body_len・送出 spec）で観測する。応答 body を通常ナビゲーションのように描画するのは範囲外（それは `engine.load` 経由の通常ナビと同じ話）。privacy 検証（cookie/param が実際に外れたか）はログの spec で足りる。

## 1. 鉄律の遵守

- **crates/engine 無改変**: 再送は shell→HostNet の inherent メソッド直呼び（`request_log`/`take_pending_request` 前例と同型）。engine は従来どおり `net.fetch(url)` のみ。`git diff crates/engine` 空を確認する。
- **hal::Net trait 面無改変**: `fetch(&self, url:&str)` は不変。`fetch_spec` は **HostNet の inherent メソッド**（trait に露出しない・`set_force_revalidate`/`take_pending_request` 前例と同型）。∴ hal-android の網羅 impl は無影響・fetchmin 非依存の hal-android は本 closure に一切触れない。
- **httpmin の trait 面は additive のみ**: `FetchOptions` に `initial_spec: Option<&'a RequestSpec>` を **1 フィールド追加**（`#[derive(Default)]` は `Option` の None 既定で維持）。None なら hop 0 も従来どおり `build_spec`＝**既定挙動完全不変**（byte 一致維持）。`httpmin::fetch`（default options）を使う hal-android には透過（initial_spec=None）。
- **byte 一致の維持**: `to_wire` は無改変。initial_spec 経路は hop 0 で `build_spec` の代わりに**呼び手の spec を clone して同じ `to_wire`** に通すだけ。未編集 spec の byte 一致（request-spec-core が立証）は保たれる。
- **fetchmin の署名追加は許容**（内部 crate・hal::Net でない）: 新規 `fetch_spec(...)` を足す（既存 `fetch` は無改変）。呼び手は hal-host のみ。

## 2. httpmin（`crates/httpmin/src/lib.rs`・`spec.rs`）

### 2.1 `FetchOptions` に hop-0 spec override を追加

```rust
pub struct FetchOptions<'a> {
    pub jar: Option<&'a mut dyn CookieJar>,
    pub first_hop_headers: &'a [(&'a str, &'a str)],
    pub observer: Option<&'a mut dyn SpecObserver>,
    pub egress: Option<&'a mut dyn EgressHook>,
    /// hop 0 の送出 spec を呼び手が指定する（re-send・編集済み spec の再送）。
    /// None なら hop 0 も build_spec＝既定挙動不変。redirect 後続 hop は常に build_spec。
    pub initial_spec: Option<&'a RequestSpec>,   // 追加（default None）
}
```

`fetch_with` の hop ループ（`lib.rs:250`）の spec 生成を分岐。**hop 0 で initial_spec を使うときは jar からの cookie 算出（`:211`）自体を skip する**（Nit-1 回収＝`cookie_header(&mut self)` の LRU `last_access` bump を起こさず無駄計算も避ける）:

```rust
// hop 0 で initial_spec 指定時は jar cookie を算出しない（wire に載らず・LRU も触らない）
let use_init = hop == 0 && opts.initial_spec.is_some();
let mut cookie = if use_init {
    None
} else {
    match opts.jar.as_mut() { Some(jar) => jar.cookie_header(&current), None => None }
};
// …（egress classify は prev=None の hop 0 で skip・従来どおり）…
let spec = if let (true, Some(init)) = (hop == 0, opts.initial_spec) {
    init.clone()                             // 呼び手指定の spec を verbatim に送る
} else {
    spec::build_spec(&current, port, default_port, cookie.as_deref(), extra)
};
if let Some(obs) = opts.observer.as_mut() { obs.on_request(&spec); }
let wire = spec::to_wire(&spec)?;
```

- hop 0 で initial_spec を使うとき、cookie 算出を skip するため jar の cookie は wire に載らない＝**呼び手が strip 済みなら cookie は復活しない**（再送 privacy の核）。
- egress classify（`:218`）は hop 0（prev=None）で skip されるので initial_spec と干渉しない。
- **⚠️ redirect 後続 hop の開示（設計レビュー Major-1 回収）**: redirect 後続 hop（hop≥1）は `build_spec` に戻り `jar.cookie_header` が redirect 先の cookie を**再付与**する。`fetch_spec` は egress=None ゆえ gate も走らない。かつログの `RequestRecord.spec` は first-hop（strip 済み）のみ（`FirstSpecCapture`）。∴「cookie を外して再送」しても redirect すると後続 hop で cookie/param が wire に載り得るが、その事実は spec ログからは読めない。**これは silently ineffective になり得る privacy 開示ギャップ**（memory「劣化は観測可能に」）。本 closure では **開示で塞ぐ**（§5.2 で redirect 行に明示警告）＝「再送で制御するのは first hop のみ・後続 hop は通常 cookie 挙動」を honest に明示する。より強い保証（fetch_spec に egress guard を通し cross-site redirect を strip/gate）は設計簡潔性とのトレードオフゆえ follow-up 候補に置く（§7）。
- `wire_safe(&current)`（`:200`）と `to_wire` 内の header/query ガード（`spec.rs:207,217`）が initial_spec 経路にも両方かかる＝**編集 spec の CR/LF 注入は二重に弾かれる**（M2 の防御は既存 `to_wire` にあり無改変で効く）。

### 2.2 `request_url` を公開（spec→URL 文字列）

`spec.rs:355` の private `url_string` を `pub fn request_url(spec: &RequestSpec) -> String` として公開（実体は既存 `url_string` をそのまま・rename か薄い pub ラッパ）。fetchmin が `fetch_with` に渡す url 文字列と、ログの `RequestRecord.url` に使う。

### 2.3 exhaustive な `FetchOptions` リテラルの追随

`FetchOptions { .. }` を `..FetchOptions::default()` 無しで**網羅列挙**している箇所（fetchmin `lib.rs:358`／httpmin `tests.rs` の複数）は `initial_spec: None,` を機械追記（`observer`/`egress` 追加時と同じリップル・ランタイム期待値は不変）。**実装時に `rg 'FetchOptions \{'` で全数を洗う**。

### 2.4 テスト（`crates/httpmin/src/spec.rs` tests か lib のモック経路）

- **非回帰**: initial_spec=None で従来テスト全緑（byte 一致維持・期待値無改変）。
- initial_spec=Some(&spec) で mock connector が受けたバイト列が `to_wire(&spec)` と一致（hop 0 が override spec を送る）。
- override spec が Cookie ヘッダを**持たない**とき、jar に cookie があっても wire に Cookie が載らない（strip 済み再送の芯）。
- redirect（302→200）で hop 1 は build_spec に戻る（initial_spec は hop 0 のみ）。

## 3. fetchmin（`crates/fetchmin/src/lib.rs`）

### 3.1 `fetch_spec`——cache 迂回の再送

```rust
/// ログ済み/編集済み RequestSpec を **その spec のまま**再送する（architecture/02 §6.4）。
/// キャッシュは読まない・書かない（再送は常にネットへ出る・診断/ユーザー主導の side-channel）。
/// jar は通す（Set-Cookie は保存し persist・送出 cookie は spec に載っているぶんだけ）。
#[allow(clippy::too_many_arguments)]
pub fn fetch_spec(
    store: &mut dyn StateStore,
    jar: &mut Jar,
    connector: &mut dyn Connector,
    now_unix: u64,
    spec: &RequestSpec,
    mut log: Option<&mut Vec<RequestRecord>>,
) -> Result<FetchResponse, FetchError>
```

- `jar.set_now(now_unix)`。
- **cache 検証子（Conditional）を落とす（Minor-1 回収）**: cache を迂回する再送で `If-None-Match`/`If-Modified-Since`（`Source::Conditional`）を送ると、サーバは 304（空 body）を返し得るのに保存 body を持たない＝「再送したのに中身が空」になる。∴ spec を clone して `Source::Conditional` ヘッダを除去した `cleaned` を送る（`cleaned.headers.retain(|h| h.source != Source::Conditional)`）。ログに残る capture もこの cleaned＝実送出と一致（honest）。
- `let url = httpmin::spec::request_url(&cleaned);`（ログ／fetch_with の url 引数）。
- `let mut capture = FirstSpecCapture { spec: None };`
- `httpmin::fetch_with(connector, &url, FetchOptions { jar: Some(jar), first_hop_headers: &[], observer: Some(&mut capture), egress: None, initial_spec: Some(&cleaned) })`
  - **Ok(res)**: `persist_jar(store, jar)`（既存 `fetch` の成功時と同じ・Set-Cookie を保存）→ `log_push(Network, redirected = res.final_url != url, res.status, res.body.len(), capture.spec.take())` → `Ok(res)`。
  - **Err(e)**: `log_push(Network, false, 0, 0, capture.spec.take())` → `return Err(e)`（**persist しない**＝既存 `fetch` のエラー時挙動と対称）。EgressBlocked は egress=None ゆえ発生しない（起こらないが match は網羅）。
- **cache lookup/fresh-hit/条件付き GET/304 マージ/cache 書き込みは一切行わない**（`fetch` の delicate ロジックを複製しない＝再送の意味論を単純・honest に保つ）。
- **Set-Cookie 保存の honest note（Minor-3）**: 再送応答の Set-Cookie は通常 `fetch` と対称に jar が保存する（トラッキング確認目的の再送でも cookie が再確立し得る）。ただし `Jar::store` は cookie-policy gate（Deny/SessionOnly）を経る（cookie-policy as-built）ため **Deny host では保存されない**＝ポリシーは効く。この挙動は honest scope に含める。

### 3.2 テスト（`crates/fetchmin/src/tests.rs`）

- mock connector で `build_spec` 相当の spec を作り `fetch_spec` → 通常 200・log に Network 1 行・spec.is_some()・接続が起きる（cache 迂回＝2 回呼べば 2 接続）。
- Cookie ヘッダを `strip` で外した spec を渡すと wire に Cookie が載らない（server stub が受領行を確認）。
- **Conditional 除去（Minor-1）**: `Source::Conditional` ヘッダ（`If-None-Match`）を持つ spec を `fetch_spec` すると wire に `If-None-Match` が載らない（server stub が受領行の非在を確認）＝空 304 を避ける。
- 接続エラーで Network・status 0・Err 伝播。

## 4. hal-host（`crates/hal-host/src/net.rs`・`lib.rs`）

### 4.1 `HostNet::fetch_spec` inherent

```rust
/// request-spec forward: ログ済み/編集済み spec を再送する（architecture/02 §6.4）。
/// trait 面でなく inherent（`take_pending_request` 前例と同型）＝hal::Net 無改変。
/// connector は実装内で調達（引数へ露出しない・§4.4 Nit）。cache は読まない/書かない。
pub fn fetch_spec(&self, spec: &RequestSpec) -> Result<Response, NetError> {
    let mut connector = HostConnector::new(self.tls_config.clone());
    let res = fetchmin::fetch_spec(
        &mut *self.state.borrow_mut(),
        &mut self.jar.borrow_mut(),
        &mut connector,
        now_unix(),
        spec,
        Some(&mut self.log.borrow_mut()),
    ).map_err(map_err);
    self.cap_log();
    let res = res?;
    let content_type = res.header("content-type").map(String::from);
    Ok(Response { body: res.body, final_url: res.final_url, content_type })
}
```

- state/jar/log は別 RefCell ゆえ同時 borrow_mut で panic しない（`fetch` と同じ）。egress は使わない（gate しない＝ユーザーが明示的に選んだ再送）。
- file:// スキームは spec 経由では来ない（spec は HTTP fetch でのみ生成される・CacheHit/file の record は spec=None）ので分岐不要。

### 4.2 再エクスポート（`crates/hal-host/src/lib.rs`）

**必須**（Minor-4 回収）: shell は Cargo 依存に httpmin/fetchmin を**持たず** hal-host のみ依存する。∴ shell が spec を strip/編集するには `httpmin::spec::{strip, apply_edit, Edit}` の追加 re-export が**必須**（漏れると `handle_resend` がコンパイル不能）。既存 re-export（`build_spec, to_curl, RequestSpec` と `RequestRecord, Source, Header, Param`）の行へ `pub use httpmin::spec::{strip, apply_edit, Edit};` を追記する。`strip`/`apply_edit`/`Edit` は `httpmin::spec` に pub 実在（`spec.rs:127,250,265`）。`Method` は shell で使わない（露出しない）。

### 4.3 テスト（`crates/hal-host/src/net.rs` tests・`spawn_server` 流用）

- `spawn_server` で 1 回 fetch→`request_log()[0].spec` を取得→その spec を `fetch_spec` で再送→**2 接続**（cache 迂回の機械的証拠）・log 2 行目が Network。
- cookie を仕込んだ後、`strip(spec, true, false)` した spec を `fetch_spec`→server の echo に Cookie 行が**載らない**（送出抑止の E2E＝cookie-policy `cookie_deny_suppresses_send` と同構図）。前回実行の永続 state dir 残骸を先頭で `remove_dir_all`（弁別力・Nit-1 と同旨）。

## 5. shell-host（`crates/shell-host/src/main.rs`）

### 5.1 `about:request/` 傍受

`navigate`（`:400`）の about: 分岐に、`about:cookie/`・`about:egress/` と同型で先頭傍受を追加:

```rust
if let Some(rest) = url.strip_prefix("about:request/") {
    return self.handle_resend(rest);   // 実行後 about:network を表示
}
```

`fn handle_resend(&mut self, rest: &str)`:
- `rest` を `<action>/<idx>[/<paramidx>]` に分解（`split('/')`）。パース不能・action 未知・idx 範囲外・spec が None は**安全 no-op で about:network へ**（cookie decision の split_once None 安全 no-op と同流儀）。
- `let log = self.net.request_log();` から `idx`（記録順の位置）で record を引く。`record.spec` が None なら no-op。
- action:
  - `resend` → spec そのまま。
  - `nocookie` → `strip(spec, true, false)`。
  - `noparams` → `strip(spec, false, true)`。
  - `dropparam` → `paramidx` 番目の param の `key` を取り `apply_edit(spec, &Edit::DropParam(key))`（param 範囲外は no-op）。**honest note（Minor-2）**: `apply_edit` の `DropParam` は**キー一致で全削除**（`spec.rs:286`）ゆえ `?a=1&a=2` の重複キーで paramidx=0 を踏むと同名 `a` が両方消える（UI は「この param 1 個」を提示するが enforce は同名全部）。重複 query キーは稀・privacy 目的なら全削除も許容ゆえ本 closure では note で足りる。将来 `Edit::DropParamAt(index)` を足す余地を残す。
- `let _ = self.net.fetch_spec(&edited);`（帰結はログに残る・戻り値は破棄）。
- 最後に `about:network` を内部ページとして表示（`self.navigate("about:network")` 相当・再帰でなく internal 描画に落とす）。

**idx の安定性（honest note）**: `about:` ページはネットに出ない（内部描画）ため、about:network をレンダーしてからリンクを踏むまでの間に log は変化しない＝リンクに焼いた記録順 idx は click 時も有効。再送後は log が 1 行伸び、再レンダーで idx が振り直される。範囲外は no-op ゆえ安全。ring buffer drain はリンク解決後に起きるため干渉しない。

### 5.2 `network_page` に action リンク

`network_page`（`:803`）で各 record を**記録順 index 付き**で列挙（表示は新しい順・enumerate は reverse 前に取る）。`record.spec.is_some()` の行にリンク行を追加:

- `[そのまま再送]` = `about:request/resend/<idx>`
- Cookie ヘッダ（`Source::Cookie`）を含むなら `[cookie 無しで再送]` = `about:request/nocookie/<idx>`
- QueryParam を含むなら `[param 無しで再送]` = `about:request/noparams/<idx>`
- 各 QueryParam に `[この param を外して再送]` = `about:request/dropparam/<idx>/<paramidx>`（param の key をラベルに・`escape_html`）

全 URL/ラベルは `engine::escape_html` を通す。既存の `to_curl` 表示・由来タグ表示は据え置き。

**⚠️ redirect 開示警告（Major-1 回収）**: `record.redirected == true` かつ spec が Cookie/QueryParam を含む行には、既存の「リダイレクト・表示 spec は元リクエスト」注記（`main.rs:828`）を**強化**し「**後続 hop の送出は表示 spec と異なる（cookie/param が redirect 先で再付与され得る）**」を明示する。これは net-inspector v1 の既知制約（後続 hop spec は残さない）を honest に開示するもので、再送（strip したのに redirect で cookie 復活）の silently ineffective を防ぐ。normal ナビにも同じ制約があるため警告は resend 専用でなく **redirect 済み record 一般**に出す（新規状態を持たない）。

### 5.3 導線・キーバインド

- `about:home` の説明は既に `about:network` を案内済（net-inspector §5.2）。**キーバインドは増やさない**（据え置き）。再送はすべて about:network 内リンクから。

### 5.4 テスト

- `network_page` に spec 付き（Cookie＋QueryParam）record を 1 行渡すと `about:request/resend/0`・`about:request/nocookie/0`・`about:request/noparams/0`・`about:request/dropparam/0/0` の各リンクを含む。spec=None（CacheHit）record にはリンクが出ない。
- `handle_resend` のパース: 未知 action・非数値 idx・範囲外 idx・spec None が about:network へ安全に落ちる（fetch_spec を呼ばない）。純粋パース部（`<action>/<idx>/<paramidx>` 分解＋範囲判定）を **純関数に抽出**して env/net 非依存でテスト（cookie-policy `merge_policy_hosts` 抽出の教訓＝テスト堅牢性）。
- worker/統合の煙は net 依存ゆえ E2E は hal-host 側に置き、shell は純関数＋`network_page` 描画に寄せる。

## 6. 検証方針

1. **非回帰（最重要）**: `cargo test --workspace` 全緑。httpmin 既存テスト（redirect・cookie・条件付き GET・注入ガード）が initial_spec=None ゆえ**期待値無改変**（byte 一致維持）。fetchmin 既存テストは `fetch_spec` 追加のみで `fetch` 無改変。**`git diff crates/engine` 空**。
2. **httpmin 単体**: initial_spec override が hop 0 で spec を verbatim 送出・strip 済み cookie が復活しない・redirect 後続は build_spec。
3. **fetchmin 単体**: `fetch_spec` の cache 迂回（2 接続）・Network 記録・cookie strip 送出抑止・エラー伝播。
4. **hal-host E2E**（`spawn_server`）: `fetch_spec` 再送で 2 接続・log 2 行・strip 済み cookie が wire に載らない。
5. **shell 単体**: `network_page` の action リンク生成・`handle_resend` パースの安全 no-op。
6. **clippy ゼロ**（本 closure 由来）・**host 視認は任意**（GUI 環境なら `about:network`→再送リンク）。

## 7. リスクと不変条件

- **byte 一致**: `to_wire` 無改変・initial_spec は hop 0 の spec を差し替えるだけ・None で完全不変。既存 httpmin テスト緑が機械的証拠。
- **借用**: HostNet の 3 RefCell（state/jar/log）は別セル＝同時 borrow_mut 安全（`fetch` 前例）。
- **再送の cache 迂回**: `fetch_spec` は cache を読まない/書かない＝通常ナビの cache と分離（honest scope・§0）。再送後の通常ナビは従来どおり cache を見る。
- **honest scope**: 任意値 Set 編集・共有インテント・POST・Referer 実送・再送結果の描画は範囲外（§0・理由明記）。host は drop/strip 編集＋再送に限定。Android overlay パネルは architecture/02 §5.7 配線後。
- **follow-up 候補（設計レビュー由来）**: (1) `fetch_spec` に egress guard を通し cross-site redirect の cookie/param を strip/gate する強い保証（Major-1 の開示でなく enforce・設計簡潔性とのトレードオフ）。(2) `Edit::DropParamAt(index)`（重複キーの位置指定削除・Minor-2）。(3) redirect 後続 hop の spec もログに残す（net-inspector v1 制約の解消）。
- **Android 透過**: hal-android は `httpmin::fetch`（initial_spec=None）・fetchmin 非依存ゆえ本 closure に一切触れない（コンパイルのみ確認）。

## 8. 昇格先予約

検証後、[`architecture/02`](../design/architecture/02_hal_contract.md)（httpmin `initial_spec` 契約・fetchmin `fetch_spec`・HostNet inherent 再送）と [`architecture/00`](../design/architecture/00_overview.md)（`about:request` の shell 再送面）へ吸収。closure `request-spec-forward` を [`GLOSSARY`](../design/GLOSSARY.md) へ追記。
