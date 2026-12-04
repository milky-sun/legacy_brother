# implement/31 — cookie-policy 実装計画（per-origin cookie 可否・host 完結）

> 状態: 実3 検証済（host＝独立設計/コードレビュー APPROVE→回収済・422 緑。**Android enforce は closure `android-http-state` で配線済**〔2026-08-29・既定 Allow のみ＝per-site 操作 UI は後続〕） · 最終更新: 2026-08-29 · SoT: [`architecture/02 §6.2`](../design/architecture/02_hal_contract.md)（本 doc は実装配線）
> 正典: [`architecture/02 §6.2`](../design/architecture/02_hal_contract.md)（cookie 細粒度ポリシー）。
> site-policy phasing ②（`autofetch-policy`③済・`egress-consent`③済に続く中規模）。
> user 方針＝「実機なし、設計実装可能の限り進む」∴ 実機必須の `policy-store-android` を保留し host 完結の本 closure を実施。
> 前 closure `egress-consent`（implement/30）の `fetchmin::policy`／`StateStore` 永続／shell about: UI／`HostNet` inherent の流儀をそのまま踏襲する。

## 独立設計レビュー（デモ特例 §5.1 条件①）

**APPROVE**（Round 1 REQUEST_CHANGES 相当の Major-1 →回収→Round 2 で CONFIRMED・実コード裏取り済・`cargo test --workspace` 0 失敗）。enforce 層（a-d）は非対称・非回帰の観点で健全と実証。ゲート＝**Major-1**（cookie マネージャの表示キー〔cookie domain〕と enforce キー〔request host〕の不一致による under-enforcement）→ **UI 操作キーを request host に揃える**（§1 判断 2 の ⚠️・§2-(e) `cookie_policy_hosts`）で回収＝Round 2 で「キー空間統一・新規 fail-open 無し・cross-subdomain/third-party は文書化済み scope 境界」を確認。Minor-2（domain/host 混同の文言）→§2-(e) 明確化。Minor-3（Deny は削除指示も無視）→§1 判断 5 に honest 追記。Nit-4（split_once None の安全 no-op）→実装済。Round 2 新規 Minor（shell-host テストの低頻度並列フレーク＝**既存の** env ベース `TestProfile` 競合の露呈・cookie 機能欠陥ではない）→ dedup+sort を純関数 `merge_policy_hosts` に抽出し env 変異テスト 1 本を純テスト化して回収（追加 env テストを減らす）。

**独立コードレビュー（実装）＝APPROVE**（Blocker/Major/Minor **0**・Nit 2）。全観点を実コード＋テスト＋clippy で CONFIRMED（engine diff 空／既存テスト無改変緑／Deny 送受抑止／SessionOnly 降格＋削除温存／別キー永続・破損 skip・atomic put／二重 borrow なし／about:cookie 傍受衝突なし／Major-1 の request-host キー反映）。Nit-1（hal-host E2E の永続 temp dir 再利用で弁別力低下）→テスト先頭で state dir を除去して回収。Nit-2（SessionOnly 降格の冗長 persist＝既存パターン）→据え置き。

## 0. 目的とスコープ

各サイト（host）ごとに cookie の可否を **Allow（既定・現挙動）／Deny／SessionOnly** から選べるようにする。enforce は既存チョークポイント `fetchmin::Jar` の `cookie_header`/`store`（＝httpmin の `CookieJar` hook）に per-origin gate を挟む。ポリシー**評価**は `fetchmin::policy` の純ロジック、**状態・永続**は Jar 内テーブル＋`StateStore`、**UI**は shell の `about:cookies`。

- **engine 無改変**（cookie は既に Net 実装内・engine は関与しない＝鉄律実証を継続）。
- **hal::Net trait 無改変**（inherent メソッド追加のみ＝`set_force_revalidate`/`arm_egress_gate` 前例）。
- **honest scope（本 closure 外）**: third-party cookie 制限（first-party 文脈が要る＝architecture/02 §5.5 保留）・SameSite 判定・登録ドメイン厳密化（PSL）・Deny 時の既存 cookie 自動 purge・消去 UI・Android enforce（architecture/02 §5.7 の hal-android fetchmin 配線が前提＝現状 bare httpmin で jar 非経由）。

## 1. 設計判断（要 ratify＝独立設計レビューへ）

architecture/02 §6.2 は概ね規定的で本計画はそれに忠実。明示的にレビューへ掛ける判断は以下:

1. **ポリシーテーブルを Jar 内に置く**（roadmap §4 は「jar は policy テーブルへの**参照**を構築時に受け取る」と書くが、テーブルを Jar に**内包**する）。理由＝cookie policy を消費するのは jar hook 唯一で、共有参照（Rc/RefCell や HostNet 側の別 RefCell＋fetch へ ref 手渡し）より内包が単純・所有が明快。`egress-consent` は EgressHook が別 trait で別注入ゆえ `EgressGuard` を別構造にしたが、cookie policy は同じ trait・同じ hook に属するので jar と同居が自然。**enforce 点・純ロジック分離・永続様式は §4 の意図と同一**。
2. **host 完全一致キー（suffix マッチ無し）を「host ベース近似」とする**（§3・`EgressGuard::policy_for` と同型）。`www.example.com` と `example.com` は別キー。過小マッチは「そのサイトだけ効く」honest degradation で、`egress` と対称。
   - **⚠️ UI キーは request host に揃える（設計レビュー Major-1 回収）**: enforce は `policy_for(&url.host)`＝**request host** でキーするが、cookie 一覧が持つのは `CookieView.domain`（Set-Cookie の Domain 属性）＝別キー空間。UI が cookie domain を actionable キーにすると、`Domain=example.com` cookie を `www.example.com` で受けたケースでユーザーが「example.com 拒否」を押しても実 request（www.example.com）は Allow のまま素通り＝**silently ineffective な under-enforcement**。∴ **cookie マネージャの操作対象 host は request host（訪問履歴の host ∪ 設定済み policy host）から生成**し、cookie 一覧の domain は**情報表示のみ**（actionable にしない）。cross-subdomain・third-party（サブリソース host）は honest degradation として範囲外（roadmap §4 の third-party 保留と整合）。
3. **SessionOnly の降格は将来失効 cookie のみ**（削除指示＝`expiry<=now` はそのまま削除させる）。「session へ強制降格」で削除指示まで生存させない安全性の細部。
4. **about:cookies に cookie 値を出さない**（診断ページに秘密を晒さない・name/domain/path/flags/session-or-persistent のみ）。net-inspector は「ユーザーが送った request」を映すが、cookie manager は保管中の秘密を扱うため値は伏せる。
5. **Deny は既存保管 cookie を purge しない**（§4 は store no-op／header None のみ規定）。Deny host には header_for が None を返すため送出されず・store も no-op ゆえ増えない＝目的達成。**Deny 中はサーバの削除指示（過去 expiry の Set-Cookie）も受理しない**ため既存分は消去 UI（backlog）まで jar に滞留するが、header_for=None ゆえ送出されず実害は無い（設計レビュー Minor-3）。既存分の掃除は消去 UI（backlog）へ。

デバッグ可能性（デモ特例 §5.1 条件②）＝about:cookies で現ポリシー・保管 cookie を可視化・既存 net-inspector で送出 Cookie ヘッダ（Deny で消えること）を確認できる。

## 2. レイヤ別 as-planned

### (a) fetchmin::policy（純ロジック・no_std）

`EgressPolicy` と対称に `CookiePolicy` を追加:

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CookiePolicy {
    #[default]
    Allow,        // 既定・現挙動（送出・受理とも制限なし）
    Deny,         // 送出も受理もしない
    SessionOnly,  // 送出/受理はするが永続 cookie を作らせない
}
impl CookiePolicy { pub fn token(&self)->&'static str; pub fn from_token(s:&str)->Option<Self>; }
// token: allow / deny / session。未知は None（forward-compat）。
```

テスト: token roundtrip・未知トークン None。

### (b) fetchmin::cookie（Jar への gate＋policy テーブル）

Jar に per-host policy テーブルと dirty を追加（cookie の永続 dirty とは**別**フラグ）:

```rust
policies: BTreeMap<String, CookiePolicy>,  // Allow(=既定) は載せない
policy_dirty: bool,
```

メソッド（純・StateStore 非依存＝cookie.rs は clean な RFC 6265 モジュールを保つ）:
- `policy_for(&self, host)->CookiePolicy`（無ければ Allow）
- `set_policy(&mut self, host, CookiePolicy)`（Allow はエントリ削除・`policy_dirty=true`）
- `is_policy_dirty`/`clear_policy_dirty`
- `serialize_policies(&self)->Vec<u8>`（`host\ttoken` 行・Allow は書かない・egress blob 同型・host は tab/改行を含まないため escape 不要＝egress と同基準）
- `load_policies(&mut self, blob)`（`host\ttoken` を parse・未知トークン/壊れ行 skip・末尾 `policy_dirty=false`）
- `policy_list(&self)->Vec<(String,CookiePolicy)>`（UI 用・非既定のみ・BTreeMap 順＝安定）
- `views(&self)->Vec<CookieView>`（UI 用サマリ・値は含めない）

enforce（既存ロジックの**前段**に gate）:
- `header_for`: 先頭で `policy_for(&url.host)==Deny` なら `None` を返す（送出しない）。SessionOnly/Allow は既存どおり。
- `store_from`: 先頭で policy を引く。`Deny` は即 return（受理しない）。`SessionOnly` は parse 後、**将来失効 cookie のみ** `expiry_unix=None` に降格（`Some(e) if e>now` の時だけ・削除指示は温存）。以降は既存ロジック（serialize は session cookie を除外するため永続化されない）。

`CookieView`（新規・cookie.rs）:
```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CookieView { pub domain, name, path: String; pub secure, http_only, session: bool }
```

テスト（tests.rs へ追加・既存 cookie テストは無改変で緑＝非回帰）:
- Deny host は header None・store no-op（保管数不変）
- SessionOnly は送出される・保管されるが serialize に載らない（永続しない）・削除指示は削除される
- Allow（既定・未設定）は現挙動と一致（非回帰）
- policy 直列化 roundtrip（Allow は書かれない）・破損/未知トークン skip
- policy_list / views の内容

### (c) fetchmin::lib（永続 orchestration）

- `pub const COOKIE_POLICY_KEY: &str = "cookie_policy";`
- `pub use policy::CookiePolicy;`・`pub use cookie::CookieView;`
- `load_jar` を拡張: cookie blob 復元後に `COOKIE_POLICY_KEY` blob を読み `jar.load_policies` を呼ぶ（無ければ既定＝空）。
- `pub fn persist_cookie_policy(store, jar)`: `is_policy_dirty` なら `put(COOKIE_POLICY_KEY, serialize_policies)`＋`clear_policy_dirty`（`persist_jar` と同型）。

テスト: load_jar が policy blob も復元する（MockStore で往復）。

### (d) hal-host（inherent メソッド・trait 無改変）

`HostNet` に追加（`set_egress_policy` と同型・state と jar は別 RefCell ゆえ同時 borrow_mut 可）:
- `set_cookie_policy(&self, host, CookiePolicy)`＝`jar.set_policy` → `persist_cookie_policy(state, jar)`
- `cookie_policy_list(&self)->Vec<(String,CookiePolicy)>`
- `cookie_views(&self)->Vec<CookieView>`

lib.rs 再エクスポート: `CookiePolicy`・`CookieView`。

テスト（net.rs・ローカル HTTP サーバ E2E）:
- Deny 設定後、cross/same 問わず当該 host へ Cookie ヘッダが送られない（既存 `e2e_cookie_roundtrip_via_redirect` 型のサーバで確認）
- set → persist → 新 HostNet で load（policy 永続の往復）

### (e) shell-host（about:cookies UI・決定傍受）

- `internal_page_html` に `"about:cookies" => Some(cookies_page(&self.cookie_policy_hosts(), &self.net.cookie_views(), &self.net.cookie_policy_list()))`
- `cookie_policy_hosts(&self)->Vec<String>`（新規・worker）: **request host** ソース＝訪問履歴（`load_history_log`→`site_key`）∪ 設定済み policy host を重複排除・安定順で返す（＝enforce キーと一致・Major-1）。
- `cookies_page(hosts, views, policies)`（新規・bookmarks_page 同型）: 
  - 「ポリシーは訪問先サイト（host）ごと」の説明
  - 現ポリシー（非既定）一覧
  - **ポリシー変更**: `hosts`（request host）各々に `about:cookie/<policy>/<host>` の 3 リンク（allow/deny/session）。空なら hint。**cookie domain は actionable にしない**（Major-1）。
  - 保管 cookie 一覧（domain/name/path/flags/session・値なし・escape_html・**情報表示のみ**）
- `navigate` 冒頭で `about:cookie/`（egress の `about:egress/` 傍受と同位置・**より長い prefix を先に**判定）を傍受→`handle_cookie_decision(rest)`:
  - `rest` を `split_once('/')` で `(policy_token, host)` に分解（policy token に `/` 無し・host に `/` 無し＝urlmin 検証済）
  - `CookiePolicy::from_token` で解釈（未知は no-op で about:cookies へ）
  - `self.net.set_cookie_policy(host, policy)` → `navigate("about:cookies")` で再描画（履歴は about: ゆえ record されない）
- `about:home` のヘルプに `about:cookies` リンク・キーバインド行を追記。
- キーバインド `Cmd+K` → `nav_url("about:cookies")`（"k" が未使用＝b/y/d/i/r/[/] と衝突しない）。

テスト（shell-host）:
- `cookies_page` が policy リンク・保管 cookie・escape・空 hint を出す
- `about:cookie/deny/example.com` 傍受で `set_cookie_policy` が呼ばれ about:cookies が返る（Worker 単体）

## 3. 非回帰の要（architecture/02 §6-4）

- **ポリシー未設定（全 Allow）で cookie 送受が現挙動と完全一致**: 既存 cookie テスト（tests.rs・net.rs `e2e_cookie_roundtrip_via_redirect`）を**無改変で緑**に保つ（gate は Allow 時 no-op path＝早期 return しない）。
- `cargo test --workspace` 全緑（egress 完遂時 406＋本 closure 追加分）。
- clippy 本 closure 由来ゼロ。

## 4. コミット粒度

`CookiePolicy`/`CookieView`/`Jar` gate/lib 永続/hal-host/shell UI は**新規型追加**が主で網羅 match 破壊を伴わない（`NetError` に variant を足さない）ため、egress のような「全 crate 1 commit 強制」は不要。ただし依存順（fetchmin → hal-host → shell）で 1〜2 commit に分けられる。実装後の状況で判断（feat 1 本＋doc/nit 1 本を基本線）。

## 5. 検証手順

1. `cargo test --workspace`（全緑・新規テスト含む）
2. `cargo clippy --workspace`（本 closure 由来ゼロ）
3. `cargo build -p shell-host`（about:cookies の dogfood 描画が壊れない）
4. 独立コードレビュー（観点＝engine diff 空／既存 cookie テスト無改変緑＝非回帰／Deny の送出抑止／SessionOnly の非永続＋削除指示温存／escape 漏れなし／二重 borrow panic なし／about:cookie 傍受の prefix 順）
