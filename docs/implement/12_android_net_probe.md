# Android net/TLS probe（socket 経路・rustls no_std 実機実測） [2026-7-17-android-port]

> 状態: 実2a 実験・観測要 · 最終更新: 2026-07-17 · SoT: [`roadmap/02`](../design/roadmap/02_android_port.md)（本 doc は計測の実施記録）
> **目的**: [`roadmap/02`](../design/roadmap/02_android_port.md) の未設計 Blocker「socket 経路」「rustls no_std 統合（TimeProvider 含む）」を**実機で実測**し go/no-go 判定する。
> 前提の probe（ビルドチェーン・暗号 provider）は [`implement/10`](10_android_blocker_probe.md) で go 済み。probe 資産は `experiments/`（main workspace 外）。

## 1. 計測項目

| # | 問い | 方法 | 判定 |
|---|---|---|---|
| N1 | dlopen された no_std `.so` から **libc socket 直叩き**（socket/connect/send/recv）で TCP 通信できるか | probe cdylib の `probe_http` が 127.0.0.1:8080 へ接続し HTTP GET → 応答受信 | 応答バイト受信 |
| N2 | **rustls 0.23 no_std（unbuffered API）＋ ring ＋ webpki-roots ＋ 自前 TimeProvider** が armv7/API19 ビルドを通り、実機で**本物の証明書チェーン検証込み**の TLS ハンドシェイクを成立させられるか | `probe_tls` が 127.0.0.1:8443（→USB トンネル→ letsencrypt.org:443）へ SNI=letsencrypt.org でハンドシェイク → HTTPS GET → 平文受信 | ハンドシェイク成立＋HTTP 応答 |
| N3 | 生成 `.so` が API19 の bionic で解決できるか（socket 系・乱数・時刻シンボル含む） | `llvm-readelf --dyn-syms` の未定義シンボルを NDK r25 の android-19 スタブと照合 | 未解決シンボル 0 |

**ネットワーク経路の注**: 実機（KYV43）は Wi-Fi が有効化不能（機内モード解除・`svc wifi enable` とも radio が起きない——キャリア/機体側制約）。このため **`adb reverse` で USB トンネル**（実機の 127.0.0.1:port → host 経由で実サーバへ TCP 転送）を使う。TLS はエンドツーエンドで実サーバと張るため、**暗号・証明書検証・時刻源はすべて実機側の probe コードで実行**され、計測の有効性は保たれる（USB を通るのは暗号化済みバイト列のみ）。

**スコープ外（残課題）**: 実機側の **DNS 解決（getaddrinfo）** はネットワーク不在のため実行実測できない——シンボル解決（N3）までの静的担保に留め、Wi-Fi 可能な実機/エミュレータ確保時の残項目とする。

## 2. probe の構成

- 置き場所: `experiments/net-probe-api19/`（`[workspace]` 空テーブルで独立・implement/10 と同流儀）。
- `src/lib.rs`: `#![no_std]` cdylib。bionic `memalign`/`free` 委譲アロケータ・unwind スタブは `engine-so-api19` から流用。export は:
  - `probe_http(buf, cap) -> i32` — libc socket 直叩きで 127.0.0.1:8080 へ HTTP/1.0 GET。受信バイト数（負値=失敗段階コード）。
  - `probe_tls(buf, cap) -> i32` — rustls `UnbufferedClientConnection` を自前 read/write ループで駆動し HTTPS GET。平文受信バイト数（負値=失敗段階コード）。
- 依存: `rustls 0.23`（`default-features = false, features = ["ring"]`）・`webpki-roots`・`libc`（`default-features = false`）。TimeProvider は libc `time()` を包む自前実装。
- `experiments/loader/net_loader.c`: dlopen して上記 2 関数を呼び、先頭バイトを表示（API19 clang でビルド）。
- host 側ハーネス: `experiments/net-probe-api19/host/`（HTTP 応答サーバ・TLS 中継スクリプト）＋ `adb reverse tcp:8080` / `tcp:8443`。

## 3. 実施記録

（実測後に記入）
