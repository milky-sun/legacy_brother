# HTTP 状態層の実装 Plan（fetchmin＋hal-host 一本化） [2026-7-18-http-state]

> 状態: 実2b 実装済・検証要 · 最終更新: 2026-07-18 · SoT: 設計は [`architecture/02 §5`](../design/architecture/02_hal_contract.md)
> **これは何か**: architecture/02 §5 を実装へ落とすコード列挙・配線・commit 区切り＋検証記録。設計判断はここに書かない（architecture/02 §5 が正準）。
> ホスト側は実装・検証・コードレビュー回収まで完了（下の検証記録）。残＝hal-android 配線・実機（Android 本実装フェーズ・user 保留）。

## commit 区切り（設計 §3 の順序どおり・各区切りでテスト green）

1. ✅ **一本化**: hal-host の http(s) を httpmin 経路へ置換（ureq 除去）→ 実サイト回帰（c68626c）
2. ✅ **httpmin 拡張**: `fetch_with`・`CookieJar` hook・`first_hop_headers`（既存 fetch 挙動保存）（e978f3b）
3. ✅ **fetchmin crate**: cookie module → cache module → 合成 fetch（abb16aa）
4. ✅ **配線**: `hal::Storage::remove`＋HostNet の状態層切替＋shell-host（リロード＝ForceRevalidate）（80d8564）
5. ✅ **E2E＋docs 整理**（c1b4d73・コードレビュー回収=8401063）

**Plan からの実装時逸脱（記録）**: ①`CookieJar::cookie_header` は `&mut self`（送出時の last_access＝LRU 根拠更新のため） ②E2E は httpbin.org でなく**テスト内ローカル HTTP サーバ**（外部依存なし・接続数カウントで「ネット不発」を機械証明・常時実行に格上げ） ③キャッシュキーは `cache_<hex>`（`/` 不可＝Storage キー字種制限。architecture/02 §5 に反映済み）。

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
- テスト: implement/14 付録 A-1 の列挙を機械的に網羅（モック Connector は httpmin テストの流儀を踏襲）。

## 4. 配線

- `crates/hal/src/lib.rs`: `Storage::remove(&mut self, key: &str)` 追加 → 同 commit で `HostStorage`（`fs::remove_file`）と fetchmin adapter・shell 側 mock（テスト用実装）を全部配線。
- `HostNet`: `new(state: HostStorage)` へ変更（`RefCell` 内包・`SystemTime` で now）。`set_force_revalidate(bool)` を追加。`fetch` は fetchmin::fetch 経由へ。
- `shell-host/src/main.rs`: `Browser::new` で Net 用の `HostStorage` を注入（`crates/shell-host/src/main.rs:88`）・`reload`（`:231`）で set→navigate 完了後に解除。

## 5. 検証記録（2026-07-18 実施）

- [x] 全ワークスペーステスト green（27 suite。fetchmin 31・httpmin 42・hal-host 11）・`cargo build -p fetchmin` 単体 OK・`cargo tree -p fetchmin` は httpmin/httparse/miniz_oxide/adler2/urlmin のみ（std 混入なし）
- [x] 一本化回帰: `render_fixture` で example.com（190px/リンク1）・letsencrypt.org（5594px/リンク178・画像/CJK 込み目視確認）・ja.wikipedia.org（4370px/リンク136）——TLS・gzip・chunked・redirect を実サイトで確認。実ネット ignored テスト 2 件も green
- [x] Cookie 往復・キャッシュヒット・ForceRevalidate: テスト内ローカル HTTP サーバで決定的に検証（`crates/hal-host/src/net.rs:e2e_cache_second_fetch_skips_network` ほか 3 件——キャッシュヒットは**接続数が増えない**ことで機械証明）
- [x] 独立コードレビュー: Round1 CONDITIONAL（Major1=Secure Cookie の平文上書き・Minor2）→ 全件回収（8401063）→ 回収確認 APPROVE
- [ ] Android 実機（hal-android 本実装フェーズに合流・user 保留）

## 付録 A. 設計時の検証計画と backlog との差分（旧 implement/14 付録 A・§11・2026-12-05 移設）

設計は [`architecture/02 §5`](../design/architecture/02_hal_contract.md) へ昇格した（T-14）。設計時に立てた検証計画と backlog の整理を、記録としてここに残す。

### A.1 検証計画

1. **fetchmin 単体（ホスト std・モック Connector/StateStore）**: Set-Cookie parse（属性・失効・拒否規則・Secure/https 規則・制御文字）／domain・path マッチと送出順／上限と LRU eviction／直列化往復（percent-escape 含む）・破損行の寛容回復／freshness 表（max-age・Expires・heuristic・query 除外・Age 加算）／304 マージ・200 差し替え・redirect 時のエントリ削除／Vary 拒否・no-store・private 保存可／ForceRevalidate。
2. **httpmin 拡張の単体**: redirect hop ごとの jar 送出・回収（ログイン 302 型のシナリオ）／`first_hop_headers` が redirect 先に付かないこと／`Set-Cookie` を fold しないこと／既存 fetch の挙動保存（既存 37 件が無改変で通る）。
3. **一本化の回帰**（状態層を載せる前に単独で）: `render_fixture` で example.com・letsencrypt.org・Wikipedia を新旧経路比較（status・Content-Type・本文・final_url のスポット一致）。
4. **実サイト E2E**: httpbin.org（`/cookies/set` → `/cookies` で往復確認・redirect 込み）と、Cache-Control を返す実サイトの再訪でヒット（2 回目がネット不発）をログで確認。
5. Android 実機＝**実施済み**（2026-08-29・KYV43/API25・[`implement/34 §5.1`](34_android_http_state_plan.md)）。⚠️API19 実機は機体調達不可が確定（user 2026-08-29）＝下限の担保はビルド＋シンボル監査で行う。

### A.2 backlog との差分

- 本 doc へ吸収: 「Cookie」「HTTP キャッシュ」「HTTP 経路の一本化」「hal-host の伸長後ガード」（一本化で自動解消）。
- 新規起票: 「PSL 縮約版の同梱」「SameSite 判定・third-party 制限（フォーム対応時に必須化）」「恒久 redirect（301/308）のキャッシュ」。
- 残置（本 closure で解かない）: 「fetch の全体デッドライン」（hal-host も syscall 単位 timeout になる旨を行に反映）・「HTTP keep-alive」・「Cookie/キャッシュの消去 UI」（新規起票）。

