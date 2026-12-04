# implement/33 — request-spec forward の enforce 化＋位置指定 param drop（host 完結 follow-up）

> 状態: 実2b 実装済・検証要（host 完結・独立設計/コードレビュー APPROVE→回収済・442 緑。実機での再送 UI 検証は Android パネル closure 後） · 最終更新: 2026-07-23 · SoT: [`architecture/02 §6.4`](../design/architecture/02_hal_contract.md)（本 doc は実装配線）
> 前提: closure `request-spec-forward`（[`implement/32`](32_request_spec_forward_plan.md)・commit `4c3ca6c`）完遂済。本 doc はその **follow-up**（[`2026-07-23_handoff_request_spec_forward.md` §4.3](../sessions/2026-07-23_handoff_request_spec_forward.md)）を 2 項目に絞って host 完結で実装する計画。closure 名 `request-spec-forward-enforce`。
> SoT: [`architecture/02 §6.4`](../design/architecture/02_hal_contract.md)（forward）・[`architecture/02 §6.3`](../design/architecture/02_hal_contract.md)（egress gate/strip）。

## 0. スコープ判断——「開示を enforce へ」＋「編集精度」だけを取る

request-spec-forward の follow-up は 3 項目（handoff §4.3）:

1. **`fetch_spec` への egress guard 導通**＝strip 再送が redirect 後続 hop で cookie/param を再付与する問題を、現状の「UI 警告で開示」（設計レビュー Major-1 の暫定回収）から **enforce**（実際に剥がす）へ格上げ。
2. **`Edit::DropParamAt(index)`**＝重複キーの位置指定削除（コードレビュー Minor-2）。現状の `DropParam(key)` はキー全一致＝同名 param を全削除する。
3. redirect 後続 hop の `RequestSpec` もログに残す（net-inspector v1 の first-hop-only 制約解消）。

**本 closure は (1)+(2) に絞る**。理由:

- (1) は Major-1 の **cross-site leak を実際に塞ぐ恒久解**であり privacy 上の芯。(2) は同じ再送 UI の編集精度改善で小さく独立。両者は「再送の正しさ」で一貫し、blast radius が host 3 crate（httpmin は無改変・fetchmin/hal-host/shell）に収まる。
- (3) は `RequestRecord` の型（単一 `spec: Option<RequestSpec>`）を複数 hop 保持へ拡張する **net-inspector のデータモデル変更**で、関心（診断の richness）が (1)(2) と別。かつ (1) 完了後は「cross-site 再付与は enforce・same-site は再付与」を **警告文の更新だけで honest に開示**でき、(3) が無くても誤誘導は生じない。∴ (3) は独立 follow-up として繰り延べ（本 doc §7 に明記）。

### 含む（host 完結）

- fetchmin `fetch_spec` に egress guard を配線し、再送の redirect 後続 hop を egress 分類に通す（**cross-site 追跡 hop の cookie/tracking を実際に strip**）。
- `HostNet::fetch_spec`（inherent・署名不変）内で `interactive=false` を明示設定して `self.egress` を渡す。
- `network_page` の redirect 開示警告を実態（cross-site 抑止／same-site 再付与）へ更新。
- `Edit::DropParamAt(index)` 純関数追加＋`handle_resend` の位置指定化。

### 繰り延べ（明記・後続）

- **(3) redirect 後続 hop の spec ログ化**（`RequestRecord` 多 hop 化・net-inspector v1 制約解消）。
- same-site redirect での cookie 再付与の抑止（egress モデルは same-site を良性とする＝対象外・§2 で honest 明記）。
- 任意値 Set 編集・POST/Referer 実送・共有インテント・再送結果描画（implement/32 §0 と同じ・Android/trait 依存）。

## 1. 鉄律の遵守（移植性最上位）

- **crates/engine 無改変**（`git diff` 空を検証）。engine は従来どおり `net.fetch(url)`・再送は Net 実装/shell 層。
- **hal::Net trait 面 無改変**。`HostNet::fetch_spec` は inherent のまま署名不変（egress 配線は実装内に閉じる）。
- **httpmin 無改変**。`FetchOptions.egress`（egress-consent で導入済）を fetch_spec 経路が使うだけ＝additive の再利用。
- **hal-android 透過**。hal-android は `httpmin::fetch` 直呼びで fetch_spec も egress も通らない（architecture/02 §5.7 配線後に別途）＝差分ゼロ。
- 既定挙動不変: fetch_spec は再送専用（ユーザー主導 side-channel）で通常ナビ経路に無い。egress guard の per-destination policy は既存の保存値をそのまま使う。

## 2. 設計判断（要 ratify＝独立設計レビュー）

1. **再送は `interactive=false`（サブリソース扱い）で egress を通す**。`policy::classify` は redirect 遷移 `from→to` でのみ呼ばれ、`Prompt`＋cross-site＋(cookie∨tracking∨over-chain) のとき `interactive=true`→`Stop`、`interactive=false`→`Strip{drop_cookie:true, rewritten_query:strip_tracking}` を返す（`policy.rs:119-141`）。再送は arm された top-level ナビではないため `interactive=false` が正しく、**cross-site 追跡 hop の cookie/tracking を silent strip** する＝Major-1 の cross-site 再付与を実際に enforce。`Stop`（→`EgressBlocked`→`take_pending_request`）は発生しないため、`handle_resend` が結果を捨てている現状のまま再入 gate フロー不要で安全。
2. **`once` は触れない**。`EgressGuard::classify` の `once` 消費は `base == Stop` の hop でのみ（`lib.rs:221-232`）。`interactive=false` では Stop が不発ゆえ once は消費されず、fetch_spec は once を設定も消費もしない（再送は arm しない）。∴ 通常 fetch の once 規律（`net.rs:203` の `once=None`）に干渉しない。
3. **same-site redirect の cookie 再付与は据え置き（honest 明記）**。egress モデルは same-site 遷移を良性として `Auto`（`policy.rs:122-124`）。strip 再送でも same-site redirect 先へは build_spec が jar cookie を再付与する。これは egress-consent の設計境界（追跡＝cross-site のみ enforce）と一貫し、privacy 上の主脅威（cross-site tracking）は塞がれる。警告文でこの残余を開示する（§4）。
4. **`DropParamAt(index)` は範囲外を安全 no-op**。`index < params.len()` のときだけ `Vec::remove(index)`＋`edited=true`。範囲外は既存の strip/apply_edit と同じく spec 不変で返す（不正リンクでも panic しない）。key 単位の `DropParam` は温存（strip 由来のセマンティクスが別）。
5. **link 由来の pidx は絶対 index**。`network_page` の dropparam リンクは全 params を `.enumerate()` した絶対 index を埋める（`main.rs:973`・QueryParam-source のみ出力）。`handle_resend` は現状 `spec.query.params().get(p)` で同じ絶対 index を引く（`main.rs:546`）ため `DropParamAt(p)` はドロップイン（key 変換を除去）。

## 3. httpmin（無改変・確認のみ）

`FetchOptions.egress`（`lib.rs:120`）・`EgressHook`/`EgressVerdict`（`:102-114`/`:83-96`）・redirect hop での classify/on_gate（`:228-253`）は egress-consent で導入済。fetch_spec 経路がこれを **使うだけ**。httpmin に変更を入れない（`git diff crates/httpmin` 空を検証）。

## 4. fetchmin（`crates/fetchmin/src/lib.rs`）

### 4.1 `fetch_spec` に egress 引数を追加

現 `fetch_spec`（`:550-596`）へ `egress: Option<&mut EgressGuard>` を追加（`fetch` の `:299` と同型）:

```rust
#[allow(clippy::too_many_arguments)]
pub fn fetch_spec(
    store: &mut dyn StateStore,
    jar: &mut Jar,
    connector: &mut dyn Connector,
    now_unix: u64,
    spec: &RequestSpec,
    mut log: Option<&mut Vec<RequestRecord>>,
    egress: Option<&mut EgressGuard>,   // ← 追加
) -> Result<FetchResponse, FetchError> {
    ...
    let res = match httpmin::fetch_with(connector, &url, FetchOptions {
        jar: Some(jar),
        first_hop_headers: &[],
        observer: Some(&mut capture),
        egress: egress.map(|g| g as &mut dyn EgressHook),   // ← None→従来どおり・Some→redirect hop を分類
        initial_spec: Some(&cleaned),
    }) { ... }
}
```

- hop0 は `initial_spec: Some(&cleaned)` ゆえ egress classify 対象外（`prev=None`・`lib.rs:228`）＝strip した hop0 はそのまま送出（従来どおり）。
- redirect 後続 hop（`prev=Some`）だけが classify に掛かり、`interactive=false` で cross-site 追跡は Strip される。
- ドキュメンテーションコメント（`:547-549` の Major-1 ⚠️）を更新: 「egress guard を渡すと cross-site 再付与は strip される（enforce）・same-site 再付与は egress 対象外で残る・呼び手が None を渡せば従来どおり無 gate」。
- `Err(e)` アーム（`:578`）に「`interactive=false` ゆえ `EgressBlocked` は到達不能」の注記を置く（設計レビュー Nit・将来 interactive=true 誤設定時のデバッグ性）。

### 4.2 テスト（`crates/fetchmin/src/tests.rs`）

- **cross-site 追跡 redirect の cookie strip**: hop0=cookie 付き spec を strip 再送→cross-site へ 302→後続 hop に cookie が載らない（connector モックで送出 header を捕捉）。`egress=Some(guard)`。
- **cross-site 追跡 redirect の tracking param strip**（設計レビュー Minor-2＝Major-1 の「param」半分）: 302 の Location に `utm_source=` 等を載せ、後続 hop の wire query から除去される（`Strip.rewritten_query`＝`strip_tracking`・`httpmin/lib.rs:231-236`）ことを固定。
- **same-site redirect は cookie 再付与**（honest 挙動の固定・§2-3）: same-site 302 では後続 hop に cookie が載る。
- **egress=None で従来挙動不変**（回帰ガード）: None 経路は byte 同一。
- **AlwaysAllow policy で cross-site も cookie 温存**（policy 尊重の確認・§6.2 Major の裏）。
- ⚠️ **既存 4 呼出への `None` 追記が必須**（設計レビュー Minor-1）: `tests.rs:912/940/952/963` は現在 6 引数で `fetch_spec(...)` を呼ぶ。第 7 引数 `egress` 追加でコンパイルが通らなくなるため各呼出末尾へ `None` を機械追記する（挙動 byte 同一）。§8 の diff 見積りにも tests.rs 変更を含める。

## 5. hal-host（`crates/hal-host/src/net.rs`）

### 5.1 `HostNet::fetch_spec` に egress を配線（inherent 署名不変）

`:127-146` の `fetch_spec(&self, spec)` は署名を変えず、実装内で egress を渡す:

```rust
pub fn fetch_spec(&self, spec: &RequestSpec) -> Result<Response, NetError> {
    let mut connector = HostConnector::new(self.tls_config.clone());
    // 再送は arm された top-level ナビでない＝非対話（サブリソース扱い）。cross-site 追跡
    // redirect は silent strip（Stop 不発＝再入 gate 不要）・same-site は egress 対象外。
    self.egress.borrow_mut().interactive = false;
    let res = fetchmin::fetch_spec(
        &mut *self.state.borrow_mut(),
        &mut self.jar.borrow_mut(),
        &mut connector,
        now_unix(),
        spec,
        Some(&mut self.log.borrow_mut()),
        Some(&mut self.egress.borrow_mut()),   // ← 追加
    )
    .map_err(map_err);
    self.cap_log();
    ...
}
```

- `once` は触れない（§2-2）。`interactive=false` を明示設定して直前の armed 状態に依らず決定的にする（`fetch` の `:190` と同じく毎回設定）。
- doc コメント（`:126` の「egress gate は掛けない」）を「非対話で通す＝cross-site 追跡 redirect を strip」へ更新。

### 5.2 テスト（`crates/hal-host/src/net.rs` tests・`spawn_server` 流用）

- HostNet 経由の cross-site strip 再送を E2E（`spawn_server` で 302→別 host・cookie が後続に載らないこと）。既知フレーク（TestProfile env 競合）に留意し `--test-threads=1` で確認。

## 6. shell-host（`crates/shell-host/src/main.rs`）

### 6.1 `Edit::DropParamAt` で位置指定削除（`handle_resend`）

`:546-551` の key 変換を除去し index 直渡し。あわせて `ResendKind::DropParam(usize)` を `ResendKind::DropParamAt(usize)` へ改名（`Edit::DropParamAt` と意図を揃える・設計レビュー Nit）:

```rust
ResendKind::DropParamAt(p) => {
    let s = spec.clone();
    if p < s.query.params().len() {
        Some(hal_host::apply_edit(s, &hal_host::Edit::DropParamAt(p)))
    } else {
        None   // 範囲外は再送しない（現状の .get(p) None と同じ導線）
    }
}
```

`hal_host::Edit` は再エクスポート済（新 variant は自動で可視・再エクスポート追加不要）。

⚠️ **caller の範囲ガードは温存必須**（設計レビュー Minor-3）: `Edit::DropParamAt(範囲外)` は spec 不変の安全 no-op ゆえ、もし caller ガード（上の `if p < len`）を外して no-op に委ねると、**範囲外 pidx で未編集 spec がそのまま再送**されてしまう（現状の「範囲外→再送しない」から挙動変化）。`DropParamAt` の no-op（編集が起きないだけ）と caller の範囲ガード（再送そのものを抑止）は役割が異なる。改名する `parse_resend`/`ResendKind` の既存テストは shape 不変（数値の意味も不変）ゆえ緑のまま。

### 6.2 `network_page` の redirect 開示警告を実態へ更新（`:909-924`）

(1) 完了後は cross-site 再付与が enforce されるため、警告文を更新:

```rust
let note = if sensitive {
    "（リダイレクト有り・strip 再送時 cross-site 追跡は原則 egress guard が抑止〔AlwaysAllow 指定先は除く〕／same-site は cookie 再付与）"
} else {
    "（リダイレクト・表示 spec は元リクエスト）"
};
```

silently ineffective の開示（Major-1 暫定回収）を、enforce 済みの正確な記述へ差し替える。**「原則…〔AlwaysAllow 指定先は除く〕」の hedge は必須**（設計レビュー Major）: `network_page` は redirect 先 host の `EgressPolicy` を持たず、ユーザーが宛先を `AlwaysAllow` にしていれば `classify` は `Auto`（`policy.rs:114`）を返し cookie は抑止されない。宛先ポリシー非依存で真になる文言にすることで、AlwaysAllow 先で「抑止」と断定して誤った安心を与える退行を防ぐ（policy を network_page へ渡す条件分岐は重すぎる＝hedge で塞ぐ＝Major-1 と同じ「開示で塞ぐ」原則）。

### 6.3 テスト

- `parse_resend` は不変（既存テスト緑）。`Edit::DropParamAt` の spec.rs 純関数テストで位置削除・重複キーの片方だけ削除・範囲外 no-op を固定。

## 7. `Edit::DropParamAt` 純関数（`crates/httpmin/src/spec.rs`）

### 7.1 enum variant 追加（`:126-136`）

```rust
pub enum Edit {
    DropHeader(String),
    SetHeader { name: String, value: String },
    DropParam(String),
    DropParamAt(usize),                          // ← 追加: 位置指定削除（重複キー対応）
    SetParam { key: String, value: Option<String> },
}
```

### 7.2 apply_edit アーム追加（`:284-327`）

```rust
Edit::DropParamAt(index) => {
    if *index < spec.query.params.len() {
        spec.query.params.remove(*index);
        spec.query.edited = true;   // canonical 再直列化へ切替（to_wire）
    }
    // 範囲外は spec 不変（安全 no-op）
}
```

`spec.query.params`/`edited` は spec.rs 内 private ゆえ同一モジュールの apply_edit から直接操作可（既存 `DropParam` と同じ）。

### 7.3 テスト（`crates/httpmin/src/spec.rs` tests）

- 重複キー `a=1&a=2&b=3` で `DropParamAt(0)`→`a=2&b=3`（片方だけ・key 単位 DropParam との差を対比）。
- `DropParamAt(範囲外)`→spec 不変・`edited` 立たない。
- 削除後 `to_wire` が canonical 再直列化（`edited=true`）。

## 8. 検証方針

- `cargo test --workspace`（`--test-threads=1`）で全緑（baseline **435 実測**＋新規。handoff/MEMORY の「434」との +1 差はカウント揺れ・全緑で問題なし＝設計レビュー Nit を実測で確定）。
- `git diff --stat crates/engine crates/hal crates/hal-android` **空**（鉄律実証）。`git diff crates/httpmin` は spec.rs の `DropParamAt` 追加のみ（fetch 経路は無改変）。
- `cargo clippy` で本 closure 由来の新規警告ゼロ。
- 独立設計レビュー→回収→独立コードレビュー→回収→commit→doc/memory 反映（DEVELOPMENT §5 のフルサイクル）。

## 9. リスクと不変条件

- **egress guard の借用衝突**: `self.egress.borrow_mut()` を interactive 設定と fetch 引数で 2 回借用するが、fetch と同じく設定は式終了で drop されるため衝突しない。
- **once 汚染**: fetch_spec は once を触れない。stale once は次の armed fetch で消費される既存挙動のまま（§2-2）。
- **回帰**: egress=None（fetchmin の他呼び手が居れば）で従来と byte 同一。HostNet は常に Some を渡すが `interactive=false`＝same-site/AlwaysAllow は Auto ゆえ従来の「そのまま再送」体験は cross-site 追跡以外で不変。
- **honest 残余**: same-site cookie 再付与は据え置き（§2-3・警告で開示）。(3) 未実装ゆえログ spec は first-hop のみ（警告で開示）。

## 10. 昇格先予約

- `fetch_spec` の egress 導通契約 → [`architecture/02`](../design/architecture/02_hal_contract.md)（Net/HTTP 状態層）へ検証後吸収。
- `Edit::DropParamAt` → RequestSpec 操作群（同 architecture/02）。
- closure `request-spec-forward-enforce` は [`GLOSSARY`](../design/GLOSSARY.md) へ追記。

## 11. 独立設計レビュー回収（APPROVE with minor）

計画に対する独立設計レビュー（読み取り専用）で enforce の芯（cross-site cookie 抑止）は実コード上で成立と確認され、以下を回収した:

- **Major**（commit 前必須）: redirect 開示 note が `AlwaysAllow` 指定先で虚偽になる → §6.2 の文言を「原則…〔AlwaysAllow 指定先は除く〕」に hedge（policy を network_page へ渡さず開示で塞ぐ）。
- **Minor-1**: 既存 `tests.rs` の 4 呼出は `egress` 追加で非コンパイル → §4.2 に `None` 追記を明記。
- **Minor-2**: tracking param strip の enforce テスト欠落 → §4.2 に cross-site 追跡 param 除去テストを追加。
- **Minor-3**: `DropParamAt` 範囲外 no-op と caller 範囲ガードは役割が別 → §6.1 に「caller ガード温存必須」を注記。
- **Nit**: baseline 435 実測で確定（§8）／`fetch_spec` の `Err` アームに `EgressBlocked` 到達不能注記（§4.1）／`ResendKind::DropParam`→`DropParamAt` 改名（§6.1）。

## 12. 独立コードレビュー回収（APPROVE・実装後）

実装（feat commit `1074793`）に対する独立コードレビュー（未コミット差分・読み取り専用）で **Blocker/Major/Minor 0・Nit 3** ＝ **APPROVE**。全観点を実コードで裏取り済:

- **鉄律 PASS**: engine/hal trait/hal-android 差分空・httpmin は spec.rs＋tests のみで fetch/redirect 経路無改変・`fetch_spec` 署名変更の blast radius は唯一の呼び手 `HostNet::fetch_spec` に閉じる（hal-android 呼び手なし）。
- **enforce 正当**: hop0 は initial_spec verbatim（classify 対象外）・hop1+ の cross-site 追跡が `interactive=false` で `Strip{drop_cookie,rewritten_query}` に落ち wire から cookie/tracking が消える・`Stop` 不発で再入 gate 不要。
- **副作用なし**: `fetch`/`fetch_spec` が毎回 `interactive` を無条件設定＝bleed しない・`once` 温存の正当性・borrow 非衝突・`egress=None` の byte 同一。
- **DropParamAt/警告文/テスト**: caller 範囲ガード温存で「範囲外→再送しない」保持（no-op 委譲なら未編集 spec 丸ごと再送＝leak を防止）・hedge 文言は宛先非依存で真・E2E は旧 `egress=None` なら落ちる正当な退行検知。

回収:
- **Nit-1**（`once` 非対称が一読で気付きにくい）→ `HostNet::fetch_spec` に「once は fetch 側がリセット・再送は温存が正」の doc 一行を追記（回収済）。
- **Nit-2**（`interactive=true` 誤配線時の `EgressBlocked` latent）→ fetchmin `Err` アームの到達不能コメントで足りると判断し **据え置き**（`debug_assert` は follow-up 候補）。
- **Nit-3**（resend→armed fetch の bleed 防止回帰テスト）→ 構造的に保証済み（両経路が毎回 interactive を再設定）ゆえ **据え置き**（belt-and-suspenders は follow-up 候補）。
