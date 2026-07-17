# HTTP 状態層の実装 Plan（fetchmin＋hal-host 一本化） [2026-7-18-http-state]

> 状態: 実1 Plan済 · 最終更新: 2026-07-18 · SoT: 設計は [`roadmap/06`](../design/roadmap/06_http_state.md)（設3=実0・レビュー APPROVE 済）
> **これは何か**: roadmap/06 を実装へ落とすコード列挙・配線・commit 区切り。設計判断はここに書かない（roadmap/06 が正準）。
> 進行: 本 doc の「commit 区切り」順に実装し、済んだ区切りへ ✅ を付ける。

## commit 区切り（設計 §3 の順序どおり・各区切りでテスト green）

1. **一本化**: hal-host の http(s) を httpmin 経路へ置換（ureq 除去）→ 実サイト回帰
2. **httpmin 拡張**: `fetch_with`・`CookieJar` hook・`first_hop_headers`（既存 fetch 挙動保存）
3. **fetchmin crate**: cookie module → cache module → 合成 fetch（module ごとに commit 可）
4. **配線**: `hal::Storage::remove`＋HostNet の状態層切替＋shell-host（リロード＝ForceRevalidate）
5. **E2E＋docs 整理**（roadmap/06 → 実2b・本 doc へ検証記録）

## 1. 一本化（hal-host）

- 依存: `ureq` を外し `httpmin`（path）・`urlmin`（path）・`rustls 0.23`（default-features=false, features=["ring","std","tls12"]）・`webpki-roots` を追加。
- 新規 `crates/hal-host/src/connector.rs`:
  - `HostConnector`（`httpmin::Connector` 実装）: DNS＝`(host, port).to_socket_addrs()`（失敗→`StreamError::Dns`）→ 各 addr へ `TcpStream::connect_timeout`（15s・全滅→`Connect`）→ `set_read_timeout`/`set_write_timeout`（15s）。
  - `PlainStream`（TCP そのまま）と `TlsStream`（`rustls::StreamOwned<ClientConnection, TcpStream>`）の 2 つの `httpmin::Stream` 実装。
  - io error 写像: `WouldBlock`/`TimedOut`→`Timeout`・close_notify 正常 EOF→`Ok(0)`・close_notify 無し切断（`UnexpectedEof`）→`Io`（roadmap/02 の TLS Stream 契約とパリティ）。
  - `ClientConfig` は ring provider＋webpki-roots を一度だけ構築し `Arc` 共有。
- `net.rs`: `fetch` の http(s) 分岐を `httpmin::fetch(&mut HostConnector, url)` に置換し、`FetchResponse`→`hal::Response` 写像（Content-Type は `header("content-type")`・`FetchError`→`NetError` 機械写像）。`file://`・`guess_content_type` は不変。
- 回帰: 既存単体（file://系）＋ `--ignored` 実ネット 2 件＋ `render_fixture` で example.com / letsencrypt.org / Wikipedia（旧経路 PNG との目視比較で可——ピクセル完全一致は求めない。フォント・レイアウトは不変なので大差は出ない前提）。

## 2. httpmin 拡張

- `CookieJar` trait・`FetchOptions`（`jar: Option<&mut dyn CookieJar>`・`first_hop_headers: &[(&str, &str)]`）を追加。
- `fetch_with(connector, url, opts)`: ループ内 `send_request` 直前に `jar.cookie_header(&current)` → `Cookie:` 行を組む。`read_body` 後・`redirect_target` 判定の**前**に、`head.headers` の `set-cookie` 全件を 1 本ずつ `jar.store(&current, v)`（`crates/httpmin/src/lib.rs:fetch` のループが挿入点）。`first_hop_headers` は `_hop == 0` のみ `send_request` に渡す。
- `send_request` に追加ヘッダ slice 引数を足す（既存呼び出しは空 slice）。
- 既存 `pub fn fetch` ＝ `fetch_with(connector, url, FetchOptions::default())` の薄い wrapper（既存 37 テスト無改変で green が挙動保存の証明）。
- 追加テスト: hop ごとの送出/回収（302 で Set-Cookie → 次 hop の Cookie ヘッダ）・first_hop_headers が redirect 先に付かない・Set-Cookie 複数行の非 fold。

## 3. fetchmin crate

- `crates/fetchmin`（no_std＋alloc）。依存: `httpmin`・`urlmin` のみ。workspace members へ追加。
- `src/cookie.rs`: `Cookie` 型・`Jar`（`httpmin::CookieJar` 実装・`set_now(unix_secs)`）・`parse_set_cookie`・domain/path マッチ（RFC 6265 §5.1）・default-path（§5.1.4）・受理規則（Domain 拒否条件・Secure/https・制御文字・`MAX_COOKIE_BYTES`）・送出順（path 長降順→created 昇順）・上限 purge/LRU・`serialize`/`deserialize`（v1 TSV・percent-escape・破損行 skip・session cookie 除外）・IMF-fixdate（＋旧 2 形式）parser・うるう年込み日付→unix 変換（自作・テストで検証）。
- `src/cache.rs`: `CacheEntry`（メタ＋body の blob encode/decode・空行区切り）・`freshness_lifetime`（max-age＞Expires-Date＞heuristic 10%/24h 上限・query 付き heuristic 禁止）・`current_age`（stored_at＋initial_age）・保存可否（GET 200・final==request・no-store・Vary 制限・サイズ上限）・`cache_key`（既定ポート正規化→FNV-1a 64・`cache_` prefix）・index の encode/decode と LRU eviction 判定。
- `src/lib.rs`: `StateStore` trait（get/put/remove）・`Mode`（Normal/ForceRevalidate）・`fetch(store, jar, connector, now, url, mode)`——lookup→fresh 判定→条件付きヘッダ→`httpmin::fetch_with`→304 マージ/200 差し替え/redirect 時エントリ削除→保存判定→eviction→jar dirty なら put。
- テスト: roadmap/06 §10-1 の列挙を機械的に網羅（モック Connector は httpmin テストの流儀を踏襲）。

## 4. 配線

- `crates/hal/src/lib.rs`: `Storage::remove(&mut self, key: &str)` 追加 → 同 commit で `HostStorage`（`fs::remove_file`）と fetchmin adapter・shell 側 mock（テスト用実装）を全部配線。
- `HostNet`: `new(state: HostStorage)` へ変更（`RefCell` 内包・`SystemTime` で now）。`set_force_revalidate(bool)` を追加。`fetch` は fetchmin::fetch 経由へ。
- `shell-host/src/main.rs`: `Browser::new` で Net 用の `HostStorage` を注入（`crates/shell-host/src/main.rs:88`）・`reload`（`:231`）で set→navigate 完了後に解除。

## 5. 検証記録（実施時に追記）

- [ ] 全ワークスペーステスト green・`cargo build -p fetchmin` 単体（no_std 純度）・`cargo tree -p fetchmin` で std 混入なし
- [ ] 一本化回帰（render_fixture 3 サイト）
- [ ] httpbin.org Cookie 往復・キャッシュ再訪ヒット（ログで 2 回目ネット不発）
