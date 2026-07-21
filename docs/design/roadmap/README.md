# roadmap — 未実装・進捗

> 実装 status・Stage 表・未設計テーマ・backlog を置く（[`DEVELOPMENT §2.1`](../DEVELOPMENT.md) routing）。
> **昇格規律**: 実装・検証が済んだテーマは architecture の予約先へ吸収し、roadmap 側の doc/節を撤去する（[`DEVELOPMENT §2.5.1`](../DEVELOPMENT.md) 昇格チェックリスト）。起票時に昇格先を予約すること。

| doc | 状態 | 内容 |
|---|---|---|
| [02_android_port.md](02_android_port.md) | 設2 | Android 4 移植（Java+JNI。httpmin 実装済・hal-android/シェル設計レビュー済） |
| [03_video.md](03_video.md) | 実2b | 動画のプラットフォームサーフェス合成（第1 closure＝矩形出力＋プレースホルダ実装・ホスト検証・両レビュー APPROVE 済。VideoSurface は shell 層責務＝trait 化しない。残=再生バックエンド〔次段〕・架昇格） |
| [04_backlog.md](04_backlog.md) | 台帳 | 未着手テーマの一覧（着手時に個別起票） |
| [06_http_state.md](06_http_state.md) | 実2b | Cookie＋HTTP キャッシュ（fetchmin 実装済・ホスト検証済。残=hal-android 配線・実機） |
| [10_async_fetch.md](10_async_fetch.md) | 実2b | 取得の非同期化（shell-host を worker スレッド化。engine/Net 無改変・Android と同型モデル。実装/ホスト検証済・設計2R＋実装1R 独立レビュー APPROVE。残=手動視覚・架昇格） |
| [15_error_reload_history.md](15_error_reload_history.md) | 設2 | エラー overlay からの reload の履歴破壊バグ修正（overlay 成功 reload を navigate 扱いに。昇格先=architecture/01 §エラーの契約・closure=nav-shell） |

> 2026-07-17: MVP（旧 01_mvp.md）は完成・検証済で撤去。検証記録は [`implement/09`](../../implement/09_mvp_verification.md)、契約は architecture/00〜02（実3）。
> 2026-07-21: 07 charset・08 inline-style・09 table・05 images・11 禁則・12 URL衛生・13 ページ内リンク(engine 部) を architecture/01 へ昇格し撤去（[`DEVELOPMENT §2.5.1`](../DEVELOPMENT.md) 昇格チェックリスト）。13 の Android 実スクロール UI 等は backlog へ。
