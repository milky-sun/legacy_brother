# Stage 6 実装 Plan — hal-host（ホスト HAL 実装） [2026-7-16-hal-boundary]

> 状態: 実3 検証済 · 最終更新: 2026-07-16 · SoT: このdoc（契約は [`architecture/02 §ホスト実装`](../design/architecture/02_hal_contract.md)）
> 検証結果（2026-07-16）: check.sh 全通過＋**実ネットワーク実測 OK**——rustls 経由 https://example.com 取得・リダイレクト後の最終 URL・file://・Storage roundtrip/不正キー拒否・CJK フォント読込（Arial Unicode.ttf）
> スコープ: roadmap/01 Stage 6 ＝ Net（ureq 3.x＋rustls・file://）・Storage（ファイル）・Clock・FontProvider（CJK フォント読込）。

## Net（アンカー: `crates/hal-host/src/net.rs`）

- `ureq` 3.x（rustls・gzip・redirect 追従は default feature）。**`http_status_as_error(false)`** で 4xx/5xx もボディを返す（契約: エラーページもコンテンツとして描画）。
- 稼働に効く値の明示宣言: `TIMEOUT_SECS = 15`・`MAX_BODY_BYTES = 32MB`（定数）。
- 最終 URL は `ResponseExt::get_uri()`（リダイレクト後＝相対解決の基底）。
- `file://` はこの層で `std::fs` に振り分け。Content-Type は拡張子から推定（html/css/txt/その他）。
- エラー写像: ureq::Error → `hal::NetError`（HostNotFound→Dns / Timeout→Timeout / TLS 系→Tls / 接続系→Connect / その他→Io）。

## Storage / Clock / FontProvider

- Storage: プロファイルディレクトリ（`$LB_PROFILE_DIR`、既定 `~/.legacy_brother/`）にキー＝ファイル名で保存。キーは `[A-Za-z0-9_-]` のみ許可（パストラバーサル防止）。
- Clock: `SystemTime::now()` の UNIX ms。
- FontProvider: 候補パスの先頭一致を読込——`$LB_FONT_PATH` → `/System/Library/Fonts/Supplemental/Arial Unicode.ttf`（CJK 込み TTF・macOS 標準）→ Hiragino Sans GB.ttc。見つからなければ構築時にエラー（豆腐は契約違反——早期失敗）。

## テスト

file:// 取得（temp ファイル）/ Storage roundtrip＋不正キー拒否 / Clock > 0 / FontProvider 読込。ネットワーク実測（https://example.com・リダイレクト）は `#[ignore]` テストとし、検証時に `--ignored` で実行（CI 非依存）。

## 検証

`bash tools/check.sh` 全通過＋`cargo test -p hal-host -- --ignored`（実ネットワーク）。通過で Stage 6 完了。
