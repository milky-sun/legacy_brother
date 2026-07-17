# Android net/TLS probe（socket 経路・rustls no_std 実機実測） [2026-7-17-android-port]

> 状態: 実3 検証済 · 最終更新: 2026-07-17 · SoT: [`roadmap/02`](../design/roadmap/02_android_port.md)（本 doc は計測の実施記録）
> **目的**: [`roadmap/02`](../design/roadmap/02_android_port.md) の未設計 Blocker「socket 経路」「rustls no_std 統合（TimeProvider 含む）」を**実機で実測**し go/no-go 判定する。
> 前提の probe（ビルドチェーン・暗号 provider）は [`implement/10`](10_android_blocker_probe.md) で go 済み。probe 資産は `experiments/`（main workspace 外）。

## 1. 計測項目

| # | 問い | 方法 | 判定 |
|---|---|---|---|
| N1 | dlopen された no_std `.so` から **libc socket 直叩き**（socket/connect/send/recv）で TCP 通信できるか | probe cdylib の `probe_http` が 127.0.0.1:8080 へ接続し HTTP GET → 応答受信 | 応答バイト受信 |
| N2 | **rustls 0.23 no_std（unbuffered API）＋ ring ＋ webpki-roots ＋ 自前 TimeProvider** が armv7/API19 ビルドを通り、実機で**本物の証明書チェーン検証込み**の TLS ハンドシェイクを成立させられるか | `probe_tls` が 127.0.0.1:8443（→USB トンネル→ letsencrypt.org:443）へ SNI=letsencrypt.org でハンドシェイク → HTTPS GET → 平文受信 | ハンドシェイク成立＋HTTP 応答 |
| N3 | 生成 `.so` が API19 の bionic で解決できるか（socket 系・乱数・時刻シンボル含む） | `llvm-readelf --dyn-syms` の未定義シンボルを NDK r25 の android-19 スタブと照合 | 未解決シンボル 0 |
| N4 | no_std HTTP 層の委譲候補 **httparse・miniz_oxide** が armv7/API19 no_std でビルド・動作するか（roadmap/02 の HTTP 層設計の裏付け） | `probe_http_parse` がヘッダ parse＋zlib 伸長を実機実行 | 期待値 205 が返る |
| N5 | **httpmin**（実装後の E2E・roadmap/02 §検証計画 2）＋ rustls unbuffered の `httpmin::Stream` ラッパ（hal-android の雛形）が実機で通しで動くか | `probe_httpmin` が `https://letsencrypt.org/` を fetch | status 200・body が参照値と一致 |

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

## 3. 実施記録（2026-07-17・全項目クリア）

| # | 結果 | 詳細 |
|---|---|---|
| N1 | ✅ go | `probe_http` が 216 byte の HTTP 応答を受信（`HTTP/1.0 200 OK`＋本文）。dlopen された no_std `.so` から libc `socket/connect/send/recv` 直叩きで TCP 通信成立 |
| N2 | ✅ go | `probe_tls` が **letsencrypt.org と実 TLS ハンドシェイク成立**、HTTPS GET で平文 91,328 byte（`HTTP/1.0 200 OK`）受信。rustls 0.23.42 no_std（unbuffered）＋ring＋webpki-roots＋libc `time()` の TimeProvider がすべて実機側で動作 |
| N2 反証 | ✅ 期待通り失敗 | `probe_tls_badhost`（検証名だけ `wrong-host.example.com` に変更）は `InvalidCertificate(NotValidForNameContext …)` で **-24 拒否**——証明書検証が実際に効いている証拠 |
| N3 | ✅ go | 未定義シンボル 20 種（socket 系・`syscall`・`open/read/poll`・`time`・`getauxval` 等）は **API19 スタブ libc/libdl にすべて存在**（照合時は `@@LIBC` 版サフィックスを剥がすこと） |
| N4 | ✅ go | httparse 1.x（実測解決 **1.10.1**）・miniz_oxide 0.8.9（いずれも `default-features = false`）が armv7 no_std ビルド通過・**新規の未解決シンボルゼロ**・実機で `probe_http_parse` が期待値 205（ヘッダ 2 件 parse＋"hello" の zlib 伸長）を返却 |
| N5 | ✅ go | `probe_httpmin` が実機で **status=200・Content-Type: text/html・`Content-Encoding: gzip` を伸長して body 89,095 byte**（非圧縮直取得時の Content-Length と一致）・final_url 正常。**httpmin の CL framing＋gzip 経路＋rustls Stream ラッパ（close_notify のみ Ok(0) の契約実装）が通しで動作**。シンボル監査も未解決ゼロのまま |

**実行環境**: KYV43（Android 7.1.2・armeabi-v7a 互換モード）＋ `adb reverse tcp:8080/8443`。host 側は
`python3 -m http.server 8080` と `host/tls_relay.py`（letsencrypt.org:443 素通し）。

### 判明した注意点（設計へ反映すべき事実）

1. **ring の乱数は API19 で自足する**: 未定義シンボルに `getrandom`（bionic では API28+）が**無い**——
   `syscall`（getrandom syscall 直呼び）＋ `/dev/urandom` fallback（`open/read/poll`）で構成され、
   旧 OS でも乱数経路が成立する。`getauxval` 要求（API18+）は implement/10 既知のまま変わらず。
2. **rustls unbuffered の駆動パターン**（hal-android 設計の雛形）: `process_tls_records` →
   `EncodeTlsData`（encode して送信）/`TransmitTlsData`（`done()`）/`BlockedHandshake`（追加受信）/
   `WriteTraffic`（`encrypt` でアプリデータ送信）/`ReadTraffic`（`next_record` で平文取り出し）/
   `PeerClosed`（close_notify＝HTTP/1.0 の正常終端）。**毎ループ `discard` 分を入力バッファ前詰め**で捨てる
   （怠ると同一レコード再処理）。
3. **TimeProvider は libc `time()` を包むだけで足りた**（HAL Clock との配線は本実装時に統合）。
4. `.so` サイズは **903KB**（opt-level=z・ring＋rustls＋webpki-roots 同梱）——APK サイズ試算の基礎値。
5. ビルドには `CC_armv7_linux_androideabi`（API19 clang）に加え **`AR_armv7_linux_androideabi`
   （NDK の llvm-ar）**も必要（ring の cc-rs が `arm-linux-androideabi-ar` を探して失敗する）。
6. 実機の Wi-Fi は有効化不能（`svc wifi enable`・機内モード解除とも radio が起きない）——
   **`adb reverse` の USB トンネルで TCP 経路を代替**できる（TLS の計測有効性は §1 の注のとおり保たれる）。

### probe 資産の場所

- `experiments/net-probe-api19/` — probe cdylib（`src/lib.rs` に N1/N2/反証/N4 の 4 export）
- `experiments/net-probe-api19/host/tls_relay.py` — TLS 素通し中継（host 側）
- `experiments/loader/net_loader.c` — dlopen ローダ（API19 clang でビルド）

### 再現手順（要約）

```
cd experiments/net-probe-api19
export CC_armv7_linux_androideabi=<NDK r25 の armv7a19-clang>
export AR_armv7_linux_androideabi=<NDK r25 の llvm-ar>
cargo build --release --target armv7-linux-androideabi
python3 -m http.server 8080 &          # host 側
python3 host/tls_relay.py &            # host 側（:8443→letsencrypt.org:443）
adb reverse tcp:8080 tcp:8080
adb reverse tcp:8443 tcp:8443
adb push target/.../libnet_probe_api19.so /data/local/tmp/
adb push ../loader/net_loader /data/local/tmp/   # 要 API19 clang ビルド
adb shell /data/local/tmp/net_loader \
  /data/local/tmp/libnet_probe_api19.so all
```
