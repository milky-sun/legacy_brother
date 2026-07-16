# architecture — 確定した設計契約

> ratify 済みの設計・contract のみを置く（[`DEVELOPMENT §2.1`](../DEVELOPMENT.md) routing）。
> 実装 status・未設計テーマは [roadmap/](../roadmap/README.md) へ。

| doc | 内容 |
|---|---|
| [00_overview.md](00_overview.md) | 鉄律・三層構造・クレート構成・自作/委譲の線引き・移植戦略 |
| [01_engine_pipeline.md](01_engine_pipeline.md) | レンダリングパイプライン契約（HTML→DOM→スタイル→レイアウト→描画→RGBA） |
| [02_hal_contract.md](02_hal_contract.md) | HAL trait 契約と shell プラットフォーム層の責務分担 |
