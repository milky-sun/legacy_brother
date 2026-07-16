# memory index（薄い pointer のみ——教訓の正典は docs/design/DEVELOPMENT.md）

- 開発・文書ルールの正典: `docs/design/DEVELOPMENT.md`（鉄律=移植性最上位・レビュー規約・進め方）
- 設計の入口: `docs/design/architecture/00_overview.md`
- 進捗: MVP Stage 1〜8 全て実装済（2026-07-17）。Stage 1〜6=実3、Stage 7・8=実2b
  （残検証=ウィンドウでの対話操作。`docs/design/roadmap/01_mvp.md` のチェックリスト 3・4・6）
- 検証ツール: `cargo run -p shell-host --example render_fixture -- <URL> <out.png>`（ウィンドウ不要の描画確認。この端末はスクリーン収録権限なし→ screencapture 不可）
- プロジェクト目的の要点: レガシー **OS**（Android 4 機体）サポートが目的。閲覧対象はモダンサイトを含む（user 2026-07-16）
