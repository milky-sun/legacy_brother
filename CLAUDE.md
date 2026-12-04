# legacy_brother — 軽量ブラウザ

SeaMonkey 風の簡易ブラウザを Rust でゼロから作る（レンダリングエンジン自作）。最終ターゲットは Android 4.x。

> **鉄律**: 移植性が最上位。エンジン本体（パース〜スタイル〜レイアウト〜描画）は `#![no_std]` の純粋計算として
> OS から切り離し、OS 依存は薄い HAL の向こうに厳選して閉じ込める。

- 開発・文書ルールの正典: [docs/design/DEVELOPMENT.md](docs/design/DEVELOPMENT.md)（**必読**）
- 設計の入口: [docs/design/README.md](docs/design/README.md) → [architecture/00_overview.md](docs/design/architecture/00_overview.md)
- **タスク台帳（状態・おすすめ順の正本）**: [docs/Task.md](docs/Task.md)（掃いた分は [docs/Task-Archive.md](docs/Task-Archive.md)）
- 用語・closure 台帳: [docs/design/GLOSSARY.md](docs/design/GLOSSARY.md)
- commit は日本語・細かく・`git add -A` 禁止（詳細は DEVELOPMENT §5.5）
