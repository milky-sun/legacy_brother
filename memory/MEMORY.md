# memory index（薄い pointer のみ——教訓の正典は docs/design/DEVELOPMENT.md）

- [デモ段階の ratify 特例](demo-phase-ratify-waiver.md) — レビュー APPROVE＋ログ機構で人間 ratify 不要（正典=DEVELOPMENT §5.1）。対象 OS 下限は Android 4.4+/API19 に user 確定（2026-07-17）

- **セッション再開はまず handoff**: `docs/sessions/2026-07-18_handoff_http_state_design.md`（最新: roadmap/06=Cookie＋キャッシュを設計→**ホスト実装・検証・コードレビューまで完了（実2b）**。**user 方針 2026-07-18=実機以外は解禁・次セッションも実機保留のまま設計と実装を続行**）→ 環境の非自明ポイントは `docs/sessions/2026-07-17_handoff_mvp_completion.md` §3

- 開発・文書ルールの正典: `docs/design/DEVELOPMENT.md`（鉄律=移植性最上位・レビュー規約・進め方）
- 設計の入口: `docs/design/architecture/00_overview.md`（**実3＝MVP 完成・検証済 2026-07-17**）
- MVP 検証記録: `docs/implement/09_mvp_verification.md`（全 11 項目・人間検証含む）
- 次の候補: `docs/design/roadmap/` — 06 HTTP 状態層は**ホスト完了・残=hal-android 配線と実機**・02 Android 移植（次=hal-android＋Java シェル本実装。ビルドまで解禁・実機スモークのみ保留）・05 画像表示の実3 昇格 ratify（人間）・03 動画・04 backlog（ナビ非同期化・テーブル・文字コード等）
- 検証ツール: `cargo run -p shell-host --example render_fixture -- <URL> <out.png> [幅] [scale]`（この端末はスクリーン収録権限なし→ screencapture 不可）
- プロジェクト目的の要点: レガシー **OS**（Android 4 機体）サポートが目的。閲覧対象はモダンサイトを含む（user 2026-07-16）
