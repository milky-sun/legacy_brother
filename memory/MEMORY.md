# memory index（薄い pointer のみ——教訓の正典は docs/design/DEVELOPMENT.md）

- [デモ段階の ratify 特例](demo-phase-ratify-waiver.md) — レビュー APPROVE＋ログ機構で人間 ratify 不要（正典=DEVELOPMENT §5.1）。対象 OS 下限は Android 4.4+/API19 に user 確定（2026-07-17）

- **セッション再開はまず handoff**: `docs/sessions/2026-07-18_handoff_http_state_design.md`（最新: Cookie＋HTTP キャッシュ＝roadmap/06 設計確定（設3=実0・レビュー APPROVE）。**user 方針=設計続行・実機テスト保留は継続**）→ 環境の非自明ポイントは `docs/sessions/2026-07-17_handoff_mvp_completion.md` §3

- 開発・文書ルールの正典: `docs/design/DEVELOPMENT.md`（鉄律=移植性最上位・レビュー規約・進め方）
- 設計の入口: `docs/design/architecture/00_overview.md`（**実3＝MVP 完成・検証済 2026-07-17**）
- MVP 検証記録: `docs/implement/09_mvp_verification.md`（全 11 項目・人間検証含む）
- 次の候補: `docs/design/roadmap/` — 06 HTTP 状態層（Cookie＋キャッシュ）は**設計確定・実装待ち**（fetchmin＋hal-host 一本化・ホスト完結で実機不要）・02 Android 移植は設計フェーズ完了（次=hal-android＋Java シェル本実装。残実測=DNS・4.4 実機）・05 画像表示の実3 昇格 ratify（人間）・03 動画・04 backlog（ナビ非同期化・タブ・文字コード等）
- 検証ツール: `cargo run -p shell-host --example render_fixture -- <URL> <out.png> [幅] [scale]`（この端末はスクリーン収録権限なし→ screencapture 不可）
- プロジェクト目的の要点: レガシー **OS**（Android 4 機体）サポートが目的。閲覧対象はモダンサイトを含む（user 2026-07-16）
