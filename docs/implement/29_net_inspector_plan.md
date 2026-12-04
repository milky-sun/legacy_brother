# implement/29 — net-inspector（RequestSpec の fetch ログと診断）host 先行

> 状態: 計画（設計正典＝[`roadmap/22`](../design/roadmap/22_resource_filter.md) §7.3 forward・[`architecture/02 §6.4`](../design/architecture/02_hal_contract.md) §4.3/§7.2・design review APPROVE 済）· closure=`net-inspector`（`request-spec` phasing 2・`request-spec-core` の直接の続き）· 対象=host（`about:network` で dogfood 検証。Android は architecture/02 §5.7 配線後の別 closure）

## 0. 位置づけとスコープ判断

`request-spec-core`（[`implement/27`](27_request_spec_core_plan.md)・完遂）で httpmin の送出は `build_spec`→`to_wire` の 2 段になり、送出リクエストが由来タグ付きの `RequestSpec`（`crates/httpmin/src/spec.rs`）としてデータ化された。ただし現状 `send_request`（`crates/httpmin/src/lib.rs:230`）は spec を組んで直列化した後**捨てている**——検査・記録の取り付く島がまだ無い。

本 closure `net-inspector`（[`architecture/02 §6.4`](../design/architecture/02_hal_contract.md)・[`roadmap/22 §7.3`](../design/roadmap/22_resource_filter.md)）は、**各 fetch の RequestSpec（＋応答サマリ）を Net 実装内ログに残し、shell が getter で読む**（cookie/cache と同じ「Net 実装内・trait 面不変」の流儀＝[`architecture/02 §5`](../design/architecture/02_hal_contract.md) 同型）。host の自作エンジンには `about:` ページ機構（home/bookmarks/history）が既にあり、**`about:network` を history と同型に dogfood レンダリング**すれば host で視認できる（Android の overlay Network タブは別 closure）。

### スコープ（含む / 繰り延べ）

- **含む**（診断＝読み取り面）: ①httpmin が組んだ RequestSpec を呼び手へ surface する observer フック（additive・既定 no-op）②fetchmin が各 fetch の `RequestRecord`（url・最終 url・disposition・status・body 長・first-hop の RequestSpec）を注入ログへ記録③HostNet がログを保持し inherent getter で露出④`about:network` が一覧＋各項目の由来タグ付きヘッダ/param・`to_curl` 文字列を表示（読み取りのみ）。
- **繰り延べ**（明記・後続 closure）: **編集・再送（`fetch_spec`）・エクスポート共有インテント**は `egress-consent`／forward（[`architecture/02 §6.3`](../design/architecture/02_hal_contract.md)）。**Android の overlay Network タブ**は architecture/02 §5.7（Storage/状態層の hal-android 配線）後。`to_curl` はクリップボード/共有に渡さず **about:network に読み取り表示するのみ**（コピーは host では選択、Android は forward）。

## 1. 鉄律の遵守

- **crates/engine 無改変**: engine は従来どおり `net.fetch(url)` を呼ぶだけ。ログは Net 実装（HostNet）が持つ。engine の API・Frame 変更なし。
- **hal::Net trait 面無改変**: `fetch(&self, url)` は不変。ログ getter は **HostNet の inherent メソッド**（`set_force_revalidate` 前例と同型＝trait に露出しない）。
- **httpmin の trait 面は additive のみ**: `FetchOptions` に `observer: Option<&mut dyn SpecObserver>` を **1 フィールド追加**（`#[derive(Default)]` は `Option` の None 既定で維持）。`SpecObserver` は新規 trait だが呼び手が None なら一切呼ばれない＝既定挙動不変。**`httpmin::fetch`（default options）を使う hal-android には透過**（observer=None）。
- **byte 一致の維持**: observer は `build_spec` と `to_wire` の**間**で呼ぶだけ。直列化ロジック（`to_wire`）は無改変ゆえ、`request-spec-core` が立証した「未編集 spec の to_wire＝旧 send_request と byte 一致」は保たれる（既存 httpmin テストが期待値無改変で緑＝回帰の芯）。
- **fetchmin の署名変更は許容**（内部 crate・hal::Net trait でない）: `fetch(...)` に `log: Option<&mut Vec<RequestRecord>>` を追加。**呼び手は hal-host のみ**（hal-android は fetchmin 非依存＝`crates/hal-android/src/net.rs:82` が `httpmin::fetch` 直呼び）。ゆえにリップルは hal-host 1 箇所＋fetchmin 自身のテスト。

## 2. httpmin（`crates/httpmin/src/lib.rs`）

### 2.1 observer フック

```rust
/// 送出直前の RequestSpec を観測する注入面（architecture/02 §6.4 の hook 位置）。
/// hop ごとに build_spec 直後・to_wire 前に呼ばれる。既定（None）なら一切呼ばれず挙動不変。
pub trait SpecObserver {
    fn on_request(&mut self, spec: &spec::RequestSpec);
}
```

`FetchOptions` に `pub observer: Option<&'a mut dyn SpecObserver>` を追加（`jar` と同じ借用寿命 `'a`）。

`fetch_with` の hop ループ内、現 `send_request(...)` 呼び出しを次へ差し替え:

```rust
let spec = spec::build_spec(&current, port, default_port, cookie.as_deref(), extra);
if let Some(obs) = opts.observer.as_mut() {
    obs.on_request(&spec);
}
let wire = spec::to_wire(&spec)?;
stream.write_all(&wire).map_err(FetchError::from)?;
```

`send_request` は本 2 段（build_spec→to_wire）を内包していただけなので**インライン化して削除**（呼び手は fetch_with のみ）。挙動は不変（同じ 2 関数を同じ順で呼ぶ・observer は間に挟むだけ）。

**⚠️Minor-1 回収（設計レビュー）**: `crates/httpmin/src/tests.rs:647`・`:667` は `FetchOptions { jar, first_hop_headers }` を **`..FetchOptions::default()` 無しで網羅列挙**している（他の呼び手は default spread 有り）。`observer` 追加でこの 2 箇所が「missing field」でコンパイル破綻するため、**機械的に `observer: None,` を追記**（ランタイム期待値は不変）。「httpmin テスト無編集」ではない点を明記。

### 2.2 テスト（`crates/httpmin/src/spec.rs` の tests か lib のモック経路）

- observer=None で従来テスト全緑（回帰の芯・**期待値無改変**）。
- observer を渡すと hop 0 で spec が届く（URL・Host ヘッダ・Cookie ヘッダの有無を確認）。redirect で hop ごとに複数回届く（2 hop で 2 回・URL が変わる）。
- observer が例外を投げない（no_std・panic 不可）ことは型で保証（戻り値なし・`&spec` 借用のみ）。

## 3. fetchmin（`crates/fetchmin/src/lib.rs`）

### 3.1 型

```rust
/// fetch の帰結（診断の中核・roadmap/22 §7.3「cache 列」）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Disposition {
    Network,      // ネットへ出た（wire request 送出。redirect 込み——final_url で判別）
    CacheHit,     // fresh キャッシュヒット（ネット不発）
    NotModified,  // 条件付き GET→304（保存 body 再利用）
}

/// 1 回の合成 fetch の記録（net-inspector ログの 1 行）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestRecord {
    pub url: String,          // 要求 URL（呼び手が渡した元 URL）
    pub final_url: String,    // 最終 URL（redirect 後・キャッシュは正規化 URL）
    pub disposition: Disposition,
    pub status: u16,          // 最終応答（キャッシュヒットは 200・エラーは 0）
    pub body_len: usize,      // 応答 body 長
    /// first-hop の送出記述子。CacheHit は wire request が無いため None。
    pub spec: Option<httpmin::spec::RequestSpec>,
}
```

`RequestSpec` は `httpmin::spec::RequestSpec`（Clone・PartialEq 実装済）を再エクスポートして使う（fetchmin は httpmin 依存済み）。

### 3.2 first-hop spec の捕捉

fetchmin 内部に observer 実装を置く:

```rust
struct FirstSpecCapture {
    spec: Option<httpmin::spec::RequestSpec>,
}
impl httpmin::SpecObserver for FirstSpecCapture {
    fn on_request(&mut self, spec: &httpmin::spec::RequestSpec) {
        if self.spec.is_none() {
            self.spec = Some(spec.clone()); // 最初の hop のみ（redirect の元リクエスト）
        }
    }
}
```

### 3.3 `fetch` の配線

署名に `log: Option<&mut Vec<RequestRecord>>` を末尾追加。各 exit 直前に 1 レコード push:

- **fresh ヒット**（現 `:73` return 前）: `CacheHit`・status 200・body 長・spec=None・final_url=正規化 URL。
- **httpmin 呼び出し**: `FetchOptions.observer = Some(&mut capture)` を渡す。`?` で早期 Err する現形を `match` に開き、**Err 時も記録**（`Network`・status 0・body 0・spec=capture.spec〔write 前失敗なら None〕）してから `return Err(e)`。**⚠️Nit-1 回収**: リファクタは「log push＋`return Err(e)`」だけに留め、現行の「エラー時は persist_jar しない」挙動を保存する（誤って persist 経路を通さない）。
- **304 マージ**（現 `:133`＝保存エントリあり）: `entry_to_response` が **status:200・保存 body** を返す＝**status=200・disposition=NotModified**（cache 列で「304 再検証」と読める）・spec=capture.spec。
- **⚠️Minor-2 回収 — エントリ無し 304**（現 `:137`）: 条件を送っていないのにサーバが返した 304 を**生のまま `return Ok(res)`**（body 空＝`read_body` が 304 で空 Vec）。保存 body は返らないため `:133` と**分離**し、**disposition=`Network`・status=res.status（304）・body_len=res.body.len()（0）**・spec=capture.spec で記録（サーバ異常を実態どおり見せる）。
- **通常応答**（現 `:200`）: `Network`・status=res.status・body 長・spec=capture.spec・final_url=res.final_url（redirect は final≠url で判別可）。

記録は「push するだけ」の局所追加ゆえ、キャッシュ判定ロジック（delicate）は無改変。`log.as_deref_mut()` で都度リボローし借用を跨がない。

### 3.4 テスト（`crates/fetchmin/src/tests.rs`）

既存テストは `fetch(...)` の呼び手ゆえ**全て末尾に `None` を追加**（挙動不変）。新規:

- ログ Vec を渡し、mock connector（`net.rs` の `spawn_server` 相当が fetchmin テストに無ければ最小 stub connector を追加）で:
  - 通常 200 → `Network`・spec.is_some()・spec の Host/URL 一致。
  - 2 回目 fresh ヒット → `CacheHit`・spec=None・ネット不発（既存 e2e と同じ構図）。
  - force-revalidate→304 → `NotModified`・保存 body・spec に `If-None-Match` が Conditional で載る。
  - Cookie 送出時 → spec の headers に `Cookie`（Source::Cookie）。
  - 接続エラー → `Network`・status 0。

## 4. hal-host（`crates/hal-host/src/net.rs`）

- `HostNet` に `log: RefCell<Vec<fetchmin::RequestRecord>>` を追加。
- 上限 `MAX_REQUEST_LOG: usize = 256`（超過は先頭から drain＝リングバッファ・メモリ上限を明示宣言＝[`DEVELOPMENT §4`](../design/DEVELOPMENT.md)）。
- `fetch`:
  - `file://` 経路（`:50`）も**記録**（`Network`・status 200 or 0・spec=None＝wire request が無い）＝inspector が全リソース取得を見せる honest さ。
  - HTTP 経路は `fetchmin::fetch(..., Some(&mut self.log.borrow_mut()))` を渡す（`state`/`jar` と別 RefCell ゆえ同時 borrow_mut 可）。push 後に `cap_log()` で上限適用。
- inherent getter:
  - `pub fn request_log(&self) -> Vec<fetchmin::RequestRecord>`（clone スナップショット・shell が読む）。
  - `pub fn clear_request_log(&self)`（inherent API のみ提供。**⚠️Nit-2 回収**: about:network はリンク＝URL ナビゲーションのみで Rust メソッドを叩く導線が無く（§5.2 でキーバインドも増やさない）、本 closure では**クリア導線を UI に出さない**＝API のみで呼び手は後続。ログはセッション横断で見える）。
- `fetchmin::{RequestRecord, Disposition}` と `httpmin::spec::{RequestSpec, Source, Header, Param}` を必要に応じ re-export（shell が about:network 生成で読む）。
- テスト: 既存 `spawn_server` を流用し、2 fetch 後に `request_log()` が 2 行・disposition が期待通り・spec のヘッダを確認。`clear_request_log` で空。上限 drain（少数で境界確認）。

## 5. shell-host（`crates/shell-host/src/main.rs`）

### 5.1 `about:network` 内部ページ

`internal_page_html(&self, url)` に `"about:network" => Some(network_page(&self.net.request_log()))` を追加（`self.net` は `&self` で `request_log()` を呼べる）。about: ページは `load_or_internal` が net を経由せず組む（`:395`）ゆえ**自分自身をログ汚染しない**。

`fn network_page(log: &[fetchmin::RequestRecord]) -> String`（`history_page` と同型・engine で描画する自作 HTML）:

- 空なら「まだ取得がありません」。
- 各レコード（新しい順）を 1 ブロック:
  - 見出し行: `[disposition] status url`（disposition は Network/キャッシュ/再検証を日本語ラベル・`escape_html`）。
  - `final_url`（url と異なるとき＝redirect のみ表示）・`body_len`。**⚠️Nit-3 回収**: redirect 行（final≠url）には「表示 spec は元リクエスト（first-hop）・後続 hop の spec は非表示」の旨を 1 文添え、spec の誤読を防ぐ。
  - spec があれば由来タグ別に列挙: 送出ヘッダ（Intrinsic は畳んで「クライアント既定 4 種」・**Cookie/QueryParam/Conditional/UserEdited を強調表示**＝「送った cookie/param」）・query param。
  - `to_curl(spec)` を `<pre>` 相当（table か等幅想定・現状 engine に pre 無ければ通常段落＋改行区切り）で読み取り表示。
- 全 URL/値は `engine::escape_html` を通す（`?a=1&b=2` の `&` エスケープは bookmarks テストと同基準）。

### 5.2 導線

- `about:home` の説明リストに「`about:network`: 通信ログ」を 1 行追加＋リンク。
- キーバインドは**増やさない**（`r/[/]/d/b/y/i` は据え置き）。address bar に `about:network` を打つ／about:home のリンクで到達。discoverability はリンクで足りる（host は開発/dogfood 用途）。

### 5.3 テスト

- `network_page(&[])` が「まだ取得がありません」を含む。
- 1 レコード（`Network`・spec に Cookie/QueryParam）を渡すと url・「キャッシュ」でなく「Network」ラベル・cookie 値・param・`curl` を含む。エスケープ（`<`/`&`）確認。
- worker 経由: file:// の実ページを navigate→`about:network` を navigate→Rendered が返る（統合の煙）。あるいは `internal_page_html("about:network")` が Some を返す単体。

## 6. 検証方針

1. **非回帰（最重要）**: `cargo test --workspace` 全緑。httpmin 既存テスト（redirect・cookie・条件付き GET）が**期待値無改変**（observer=None ゆえ byte 一致維持）。fetchmin 既存テストは `None` 追加で挙動不変。
2. **fetchmin 単体**: disposition の割当（Network/CacheHit/NotModified/error）・spec 捕捉（first-hop・Cookie/Conditional の由来タグ）。
3. **hal-host E2E**（`spawn_server`）: 実 socket ローカルサーバで 2 fetch→`request_log()` が正確・上限 drain。
4. **shell-host**: `network_page` の描画（ラベル・cookie/param・curl・エスケープ）。worker 統合の煙。
5. **host 視認**（任意・GUI）: `cargo run -p shell-host -- https://example.com/` → address bar に `about:network` → 取得一覧が自作エンジンで描画されること（ディスプレイのある環境で）。テストが主・視認は補助。

## 7. リスクと不変条件

- **byte 一致**: `to_wire` を触らない・observer は間に挟むだけ。既存 httpmin テストが緑であることが機械的証拠。
- **借用**: HostNet の 3 RefCell（state/jar/log）同時 borrow_mut は別セルゆえ安全。fetchmin の `log` は都度リボロー。
- **メモリ**: ログは上限 256 のリング（明示宣言）。spec の clone は 1 fetch 1 個・小サイズ。
- **honest scope**: first-hop spec のみ記録（redirect の後続 hop spec は v1 では残さない＝§3.2 コメント）。編集/再送/エクスポート実行は繰り延べ（§0）。about:network は読み取り専用。
- **Android 透過**: hal-android は `httpmin::fetch`（observer=None）・fetchmin 非依存ゆえ本 closure の変更に一切触れない（コンパイルのみ確認）。

## 8. 昇格先予約

検証後、[`architecture/02 §Net/§HTTP 状態層`](../design/architecture/02_hal_contract.md)（httpmin observer 契約・fetchmin RequestRecord・HostNet ログ getter）と [`architecture/00`](../design/architecture/00_overview.md)（about:network の shell 診断面）へ吸収。closure `net-inspector` を [`GLOSSARY`](../design/GLOSSARY.md) へ追記。
