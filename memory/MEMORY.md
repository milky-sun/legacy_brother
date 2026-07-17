# memory index（薄い pointer のみ——教訓の正典は docs/design/DEVELOPMENT.md）

- **セッション再開はまず handoff**: `docs/sessions/2026-07-17_handoff_android_go_images.md`（最新・深夜追記: socket/rustls no_std も実機 go＝Android 残 Blocker は no_std HTTP 層が最大）→ 環境の非自明ポイントは `docs/sessions/2026-07-17_handoff_mvp_completion.md` §3

- 開発・文書ルールの正典: `docs/design/DEVELOPMENT.md`（鉄律=移植性最上位・レビュー規約・進め方）
- 設計の入口: `docs/design/architecture/00_overview.md`（**実3＝MVP 完成・検証済 2026-07-17**）
- MVP 検証記録: `docs/implement/09_mvp_verification.md`（全 11 項目・人間検証含む）
- 次の候補: `docs/design/roadmap/` — 02 Android 4 移植（ビルド/暗号/socket/rustls は実測 go 済 2026-07-17。残=no_std HTTP 層・DNS 実測・JNI 型設計）・05 画像表示の実3 昇格 ratify（人間）・03 動画・04 backlog（タブ・文字コード等）
- 検証ツール: `cargo run -p shell-host --example render_fixture -- <URL> <out.png> [幅] [scale]`（この端末はスクリーン収録権限なし→ screencapture 不可）
- プロジェクト目的の要点: レガシー **OS**（Android 4 機体）サポートが目的。閲覧対象はモダンサイトを含む（user 2026-07-16）
