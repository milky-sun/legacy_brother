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
| [20_lazy_resources.md](20_lazy_resources.md) | 設2 | 遅延リソース読込（img/poster を load 時に一括取得せず placeholder＋caption→ユーザークリックで取得・全自動は許可時。DEVELOPMENT §1.2① fetch-minimal の実装・動画 placeholder の一般化。便益＝帯域・前払いメモリ回避〔集約は既存 64MiB cap で有界〕） |
| [21_site_policy.md](21_site_policy.md) | 設2 | 細粒度ポリシー層（cookie/egress/自動取得の per-site ユーザー制御・egress 同意＝redirect gate-and-return。DEVELOPMENT §1.2② の実装・fuchrome T-08/T-11 を塞ぐ。engine 無改変／hal::Net は EgressBlocked 1 variant additive。**設計＋独立設計レビュー APPROVE 済**・実装は §7 の 3 phasing） |
| [19_threat_hardening.md](19_threat_hardening.md) | MIXED | 脅威耐性（サイト側妨害への設計耐性・fuchrome カタログ対応・spec カバレッジ方針・設計哲学〔最小取得/細粒度ポリシー/状態・リソース分離〕。**§5.1 資源バジェット〔tokenizer トークン数/属性数上限〕＝実2b 実装済・両レビュー APPROVE**／§5.2 遅延読込・§5.3 細粒度ポリシー・§7 JS wiring＝設計。no-JS 免疫は JS 導入で復活する前提の前向き設計） |

> 2026-07-17: MVP（旧 01_mvp.md）は完成・検証済で撤去。検証記録は [`implement/09`](../../implement/09_mvp_verification.md)、契約は architecture/00〜02（実3）。
> 2026-07-21: 07 charset・08 inline-style・09 table・05 images・11 禁則・12 URL衛生・13 ページ内リンク(engine 部) を architecture/01 へ昇格し撤去（[`DEVELOPMENT §2.5.1`](../DEVELOPMENT.md) 昇格チェックリスト）。13 の Android 実スクロール UI 等は backlog へ。
