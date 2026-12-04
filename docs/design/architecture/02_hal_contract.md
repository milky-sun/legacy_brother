# HAL 契約 — OS 依存の境界 [2026-7-16-index]

> 状態: 実3 検証済 · 最終更新: 2026-07-17 · SoT: このdoc（ホスト実装まで検証済。Android 実装は roadmap/02 で育成中） 
> **核心**: エンジンと shell が借りる OS 機能を trait に**列挙**し（＝「厳選 syscall」の実体）、実装をプラットフォームごとに差し替える。借り手は trait の向こうを一切知らない。
> 全体像は [`00_overview.md`](00_overview.md)。呼び手（エンジン側）の契約は [`01 §engine API`](01_engine_pipeline.md)。

## 1. 二層の区別 — HAL trait と shell プラットフォーム層 [2026-7-16-hal-boundary]

OS 依存は 2 種類あり、混ぜない:

- **HAL trait（crates/hal）**: エンジンと shell が**共有する** OS 機能の境界。**Net / Storage / Clock / FontProvider** の 4 つ（＋将来 VideoSurface のスロット）。呼び手は分かれる——**エンジンが借りるのは Net と FontProvider**（ページを作る計算に必要な入力）、**Storage と Clock の呼び手は shell**（ブックマーク・履歴の永続化とタイムスタンプ）。
- **shell プラットフォーム層**: ウィンドウ生成・ピクセルの blit・入力イベント配送。これは trait にしない——エンジンは画面を知らずピクセルバッファを**返すだけ**であり、blit と入力はプラットフォームごとの shell 実装（ホスト=winit+softbuffer、Android=Java の SurfaceView）がそれぞれの流儀で行う。エンジン出力は RGBA が正準で、表示先形式（softbuffer は 0RGB の u32）への変換は blit 時に shell が行う。

この区別により「HAL trait を増やさない圧力」が働く。trait に載るのは **OS からしか得られない機能**だけ。

## 2. trait 契約 [2026-7-16-hal-boundary]

| trait | 契約 | 用途 |
|---|---|---|
| `Net` | `fetch(url) -> Result<Response>`。Response ＝ 本文バイト列＋**最終 URL**（リダイレクト後）＋Content-Type。Error 型は DNS/接続/TLS/timeout を区別する | ページ・外部 CSS の取得。最終 URL は相対リンク解決の基底に必須 |
| `Storage` | key-value の `get(key) -> Option<Bytes>` / `put(key, bytes)` | ブックマーク・履歴の永続化（値は shell が JSON 化） |
| `Clock` | `unix_millis() -> u64` | 履歴のタイムスタンプ |
| `FontProvider` | `sans_font() -> &[u8]`（TTF/OTF バイト列） | テキスト描画。**CJK グリフを含むことが契約**（[`01 §テキストとフォント`](01_engine_pipeline.md)） |

- 追加時の規律: trait にメソッドを足したら**全実装と呼び手を同時に配線**する（writer-only skew の回避。[`DEVELOPMENT §4`](../DEVELOPMENT.md)）。
- `VideoSurface` は将来スロットとして予約（中身は需要ベース実装。設計は [`roadmap/03`](../roadmap/03_video.md) で育成し、確定時に本表へ 1 行追加する）。

## 3. ホスト実装 hal-host [2026-7-16-hal-boundary][2026-7-21-hal-boundary][2026-12-4-conformance]

- **Net**: `httpmin`（no_std の HTTP/1.1 クライアント・Android と共通）＋`fetchmin`（Cookie・キャッシュ・egress）＋`rustls`（暗号 provider は ring・CA は `webpki-roots` の Mozilla 束を同梱・メジャーバージョンを pin）。`file://` はこの層で `std::fs` に振り分ける（ローカル HTML のテスト経路）。timeout 等の稼働に効く値は定数で明示宣言。
  - **証明書の失効確認（OCSP/CRL）はしない**（決定 2026-12-04・[`roadmap/25 §3`](../roadmap/25_conformance.md)）: 接続ごとに CA へ問い合わせると、遅延が増え、閲覧先が CA に漏れ、到達できないときは通す（soft-fail）しかなく防御として効かない。主要ブラウザもオンラインの OCSP を常用しない。期限切れ・host 名不一致・未知のルート・弱い暗号・TLS 1.0/1.1 は拒否することを badssl.com で確かめた（負例 24/25・失効だけ接続）。
- **Storage**: `std::fs` の JSON ファイル（プロファイルディレクトリ配下）。`put` は temp ファイルへ書き切ってから同一 dir 内で rename する（atomic 置換）——プロセス中断で本体が部分書きにならないことを保証する。電源断 durability（fsync）はスコープ外。初期化時に temp 残骸（クラッシュで残る `.tmp.` 中間ファイル）を掃除する（構文判定・best-effort）。
- **Clock**: `std::time::SystemTime`。
- **FontProvider**: CJK グリフを含むフォント（Noto Sans CJK JP 等）を同梱またはシステムから読込。

## 4. Android 実装（予約スロット） [2026-7-16-android-port]

🔗依存: android-port（SoT は roadmap 側）

本節は予約スロットに徹する（未 ratify の設計を契約 doc に焼き込まない——[`DEVELOPMENT §2.1`](../DEVELOPMENT.md)）。方式の決定事項（Java+JNI・rustls＋CA ストア同梱・システムフォント読込第一候補）と未設計項目の**正準は [`roadmap/02_android_port.md`](../roadmap/02_android_port.md)**。設計確定・実装・検証を経た時点で、昇格チェックリストに従い本節へ吸収する。

## 参考文献

- rustls（TLS 実装は Rust・暗号 provider は要選定）: <https://github.com/rustls/rustls>
- ureq（軽量 HTTP クライアント・rustls 対応）: <https://github.com/algesten/ureq>
- softbuffer（CPU フレームバッファの窓表示）: <https://github.com/rust-windowing/softbuffer>
