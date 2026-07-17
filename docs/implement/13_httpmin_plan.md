# httpmin 実装 Plan（no_std HTTP/1.1 クライアント） [2026-7-17-android-port]

> 状態: 実2b 実装済・検証要 · 最終更新: 2026-07-17 · SoT: [`roadmap/02 §no_std HTTP クライアント層`](../design/roadmap/02_android_port.md)（設計・独立レビュー APPROVE 済み）
> 実装・単体 37 件・実機 E2E（implement/12 N5）・コードレビュー回収（APPROVE）まで完了。残＝hal-android 本実装での実戦投入。
> **これは何か**: 設計を code に落とす配線 doc。設計判断はすべて roadmap/02 側が正準で、本 doc は列挙のみ。

## 1. crate 構成

- `crates/httpmin/`（workspace member・core 群に追加。`tools/check.sh` の no_std 純度検査対象に加える）
- 依存: `httparse`（default-features 無効）・`miniz_oxide`（default-features 無効＋with-alloc）・`urlmin`（path）。
  いずれも no_std 実証済み（httparse/miniz_oxide は armv7/API19 実機まで実測——implement/12 N4）。

## 2. 公開 API（`crates/httpmin/src/lib.rs`）

| 項目 | 内容 |
|---|---|
| `StreamError` | `Dns / Connect / Tls / Timeout / Io`（発生源は注入側） |
| `trait Stream` | `read(&mut [u8]) -> Result<usize, StreamError>`（`Ok(0)`=EOF）・`write_all(&[u8]) -> Result<(), StreamError>` |
| `trait Connector` | `connect(host, port, tls) -> Result<Box<dyn Stream>, StreamError>` |
| `FetchError` | `hal::NetError` と同型の 6 種（httpmin は hal に依存しない——機械写像は hal 実装層） |
| `FetchResponse` | `status: u16`・`headers: Vec<(String, String)>`（生値。非 UTF-8 値は lossy）・`body: Vec<u8>`・`final_url: String`。`header(name)` は大小無視の取り出しヘルパ |
| `fetch(connector, url)` | 本体。リダイレクト追従込みの 1 リクエスト実行 |
| 定数 | `MAX_BODY_BYTES=32MiB`・`MAX_HEADER_BYTES=64KiB`・`MAX_HEADERS=64`・`MAX_REDIRECTS=10`・`MAX_INTERIM_RESPONSES=10`・`MAX_CHUNK_SIZE_LINE=8KiB` |

設計にない微小決定（本 doc で宣言）: ①リクエストに `User-Agent: legacy_brother/0.1` を送る（UA 無しを拒否する
サーバ対策・定数宣言） ②Host ヘッダはポートが既定（80/443）以外のとき `host:port` 形式 ③`x-gzip` は gzip の
別名として受理（RFC 9110）④ヘッダ値の生バイトが非 UTF-8 の場合は lossy 変換（描画対象は Content-Type 等の
ASCII 想定ヘッダのみ）。

## 3. 内部の流れ（設計 roadmap/02 の写し・アンカーのみ）

`fetch` → redirect ループ（`crates/httpmin/src/lib.rs:fetch`）:
url parse（urlmin）→ scheme 検査 → `Connector::connect` → リクエスト直列化 → ヘッダ受信
（`\r\n\r\n` まで・64KiB 上限）→ httparse parse → 1xx skip ループ → framing 判定
（chunked＞CL＞EOF・204/304 は no-body 優先）→ body 受信（wire 32MiB 上限）→
Content-Encoding 処理（gzip コンテナ parse 自作＋`decompress_to_vec_with_limit`）→
3xx なら Location 解決（urlmin `resolve`）して再ループ。

## 4. 検証（単体テスト・モック Stream）

roadmap/02 §検証計画 1 の全項目: framing 3 種＋優先順位（CL+chunked 同時）・1xx（103）読み捨て＋上限・
204/304（CL 付きでも body を読まない）・gzip（optional フィールド付き・爆弾→伸長後上限）・未知 CE=Io・
リダイレクト（相対解決・チェーン後 final_url・上限・Location 欠落・非 http(s)）・4xx ボディ返却・
ヘッダ上限・CL 途中切断=Io・EOF 終端と切断の区別・chunked の Partial 再試行＋trailer 読み捨て・
Host ヘッダのポート表記・大小無視ヘッダ取り出し。

実機 E2E（検証計画 2）は net-probe に httpmin を組み込んで実施し、結果は implement/12 に追記する。
