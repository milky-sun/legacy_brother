# HAL 契約 — OS 依存の境界 [2026-7-16-hal-boundary]

> 状態: 設3=実0 設計確定 · 最終更新: 2026-07-16 · SoT: このdoc
> **核心**: エンジンが借りる OS 機能を trait に**列挙**し（＝「厳選 syscall」の実体）、実装をプラットフォームごとに差し替える。エンジンは trait の向こうを一切知らない。
> 全体像は [`00_overview.md`](00_overview.md)。呼び手（エンジン側）の契約は [`01 §engine API`](01_engine_pipeline.md)。

## 1. 二層の区別 — engine-facing HAL と shell プラットフォーム層 [2026-7-16-hal-boundary]

OS 依存は 2 種類あり、混ぜない:

- **engine-facing HAL（crates/hal の trait）**: エンジンがページを作るために借りる機能。**Net / Storage / Clock / FontProvider** の 4 つ（＋将来 VideoSurface のスロット）。
- **shell プラットフォーム層**: ウィンドウ生成・RGBA の blit・入力イベント配送。これは trait にしない——エンジンは画面を知らず RGBA を**返すだけ**であり、blit と入力はプラットフォームごとの shell 実装（ホスト=winit+softbuffer、Android=Java の SurfaceView）がそれぞれの流儀で行う。

この区別により「HAL trait を増やさない圧力」が働く。trait に載るのは**エンジンの計算に必要な入力**だけ。

## 2. trait 契約 [2026-7-16-hal-boundary]

| trait | 契約 | 用途 |
|---|---|---|
| `Net` | `fetch(url) -> Result<Response>`。Response ＝ 本文バイト列＋**最終 URL**（リダイレクト後）＋Content-Type | ページ・CSS の取得。最終 URL は相対リンク解決の基底に必須 |
| `Storage` | key-value の `get(key) -> Option<Bytes>` / `put(key, bytes)` | ブックマーク・履歴の永続化（値は shell が JSON 化） |
| `Clock` | `unix_millis() -> u64` | 履歴のタイムスタンプ |
| `FontProvider` | `sans_font() -> &[u8]`（TTF/OTF バイト列） | テキスト描画。**CJK グリフを含むことが契約**（[`01 §テキストとフォント`](01_engine_pipeline.md)） |

- 追加時の規律: trait にメソッドを足したら**全実装と呼び手を同時に配線**する（writer-only skew の回避。[`DEVELOPMENT §4`](../DEVELOPMENT.md)）。
- `VideoSurface` は将来スロットとして予約（中身は需要ベース実装。設計は [`roadmap/03`](../roadmap/03_video.md) で育成し、確定時に本表へ 1 行追加する）。

## 3. ホスト実装 hal-host [2026-7-16-hal-boundary]

- **Net**: `ureq`+`rustls`（純 Rust TLS）。http/https のリダイレクト・gzip は ureq に委譲。`file://` はこの層で `std::fs` に振り分ける（ローカル HTML のテスト経路）。timeout 等の稼働に効く値は定数で明示宣言。
- **Storage**: `std::fs` の JSON ファイル（プロファイルディレクトリ配下）。
- **Clock**: `std::time::SystemTime`。
- **FontProvider**: CJK グリフを含むフォント（Noto Sans CJK JP 等）を同梱またはシステムから読込。

## 4. Android 実装（予約） [2026-7-16-android-port]

🔗依存: android-port（詳細設計は roadmap で育成中。確定時に本節へ吸収）

JNI 経由で Java 層に委譲するのは Storage（アプリ内部ストレージ）・入力・（将来）動画。**Net の TLS は system TLS でなく rustls＋CA ストア（webpki-roots）を同梱する**——Android 7.1.1 以前は ISRG Root X1 を信頼ストアに持たず Let's Encrypt 系サイトの検証が全滅し、4.x は TLS 1.2 が既定無効のため、OS の暗号スタックに依存すると現代 Web に届かない（rustls は 0.23 で no_std 対応済み）。FontProvider は**システムフォント読込**（`/system/fonts/` の CJK フォールバック）を第一候補とし、asset 同梱は fallback。方式決定の経緯（C/NDK 却下）は [`却下案`](../却下案.md)、設計の現在地は [`roadmap/02_android_port.md`](../roadmap/02_android_port.md)。

## 参考文献

- rustls（純 Rust TLS。0.23 で no_std 対応）: <https://github.com/rustls/rustls/releases/tag/v/0.23.0>
- Let's Encrypt 証明書の互換性（Android 7.1.1 以前は ISRG Root X1 不在）: <https://letsencrypt.org/docs/certificate-compatibility/>
- ureq（軽量 HTTP クライアント・rustls 対応）: <https://github.com/algesten/ureq>
- softbuffer（CPU フレームバッファの窓表示）: <https://github.com/rust-windowing/softbuffer>
