# roadmap — 未実装・進捗

> 実装 status・Stage 表・未設計テーマ・backlog を置く（[`DEVELOPMENT §2.1`](../DEVELOPMENT.md) routing）。
> **昇格規律**: 実装・検証が済んだテーマは architecture の予約先へ吸収し、roadmap 側の doc/節を撤去する（[`DEVELOPMENT §2.5.1`](../DEVELOPMENT.md) 昇格チェックリスト）。起票時に昇格先を予約すること。

| doc | 状態 | 内容 |
|---|---|---|
| [02_android_port.md](02_android_port.md) | 実装中 | Android 4 移植（Java+JNI・hal-android は実機 KYV43/API25 で検証を重ねている。API19 機体は調達不可＝実機の下限は API25） |
| [03_video.md](03_video.md) | 実2b | 動画のプラットフォームサーフェス合成（第1 closure＝矩形出力＋プレースホルダ実装・ホスト検証・両レビュー APPROVE 済。VideoSurface は shell 層責務＝trait 化しない。残=再生バックエンド〔次段〕・架昇格） |
| [04_backlog.md](04_backlog.md) | 台帳 | 未着手テーマの一覧（着手時に個別起票） |
| [06_http_state.md](06_http_state.md) | 実3 | Cookie＋HTTP キャッシュ（fetchmin・host と Android の両方で実装・実機検証済＝closure `android-http-state`。残=architecture 昇格〔T-14〕） |
| [10_async_fetch.md](10_async_fetch.md) | 実2b | 取得の非同期化（shell-host を worker スレッド化。engine/Net 無改変・Android と同型モデル。実装/ホスト検証済・設計2R＋実装1R 独立レビュー APPROVE。残=手動視覚・架昇格） |
| [20_lazy_resources.md](20_lazy_resources.md) | 設3=実3 | 遅延リソース読込（img/poster を load 時に一括取得せず placeholder＋caption→ユーザークリックで取得・全自動は許可時。DEVELOPMENT §1.2① fetch-minimal の実装・動画 placeholder の一般化。便益＝帯域・前払いメモリ回避〔集約は既存 64MiB cap で有界〕） |
| [21_site_policy.md](21_site_policy.md) | 実3 | 細粒度ポリシー層（cookie/egress/自動取得の per-site ユーザー制御・egress 同意＝redirect gate-and-return。DEVELOPMENT §1.2② の実装・fuchrome T-08/T-11 を塞ぐ。engine 無改変／hal::Net は EgressBlocked 1 variant additive。**設計＋独立設計レビュー APPROVE 済**・§7 の 3 phasing〔autofetch-policy／cookie-policy／egress-consent〕と Android 配線は実装・実機検証済。残＝architecture 昇格〔T-14〕） |
| [22_resource_filter.md](22_resource_filter.md) | 実3＋残 | リソース・フィルタ（per-site の画像モード＋blacklist・manifest 駆動の opt-in 取得・Android の overlay パネル）。P1 `resource-policy`・`loading-panel`・Android の永続とトグルは実装済。**残＝blacklist の作成 UI（T-11）**。実装済の部分の architecture 昇格は T-14 |
| [23_request_spec.md](23_request_spec.md) | 実3＋残 | RequestSpec（送る内容の開示・編集して再送・外部ツールへの書き出し）。`request-spec-core`／`net-inspector`／`request-spec-forward`／`…-enforce` と Android の `about:network` は実装・検証済。残＝任意値の編集 UI・共有インテント・POST／Referer。実装済の部分の architecture 昇格は T-14 |
| [25_conformance.md](25_conformance.md) | 実3 | 標準適合の測り方と現状（WPT・html5lib-tests・WHATWG の表・badssl.com で URL・文字コード・HTML・TLS の一致数を測り、`tools/conformance.sh` に下限を固定。HTTP キャッシュ・Cookie・CSS は T-19・T-20） |
| [19_threat_hardening.md](19_threat_hardening.md) | MIXED | 脅威耐性（サイト側妨害への設計耐性・fuchrome カタログ対応・spec カバレッジ方針・設計哲学〔最小取得/細粒度ポリシー/状態・リソース分離〕。**§5.1 資源バジェット〔tokenizer トークン数/属性数上限〕＝実2b 実装済・両レビュー APPROVE**／§5.2 遅延読込・§5.3 細粒度ポリシー・§7 JS wiring＝設計。no-JS 免疫は JS 導入で復活する前提の前向き設計） |

> 2026-07-17: MVP（旧 01_mvp.md）は完成・検証済で撤去。検証記録は [`implement/09`](../../implement/09_mvp_verification.md)、契約は architecture/00〜02（実3）。
> 2026-07-21: 07 charset・08 inline-style・09 table・05 images・11 禁則・12 URL衛生・13 ページ内リンク(engine 部) を architecture/01 へ昇格し撤去（[`DEVELOPMENT §2.5.1`](../DEVELOPMENT.md) 昇格チェックリスト）。13 の Android 実スクロール UI 等は backlog へ。
> 2026-12-04: 24 内部ページ機構（実3）を architecture へ昇格し撤去＝リンク契約は [`architecture/01 §7`](../architecture/01_engine_pipeline.md)・共有 crate は [`architecture/00 §3.1`](../architecture/00_overview.md)・実測の記録は [`implement/35` 付録 A](../../implement/35_egress_consent_android_plan.md)・残余は [`04_backlog`](04_backlog.md)（[`Task.md`](../../Task.md) T-08）。
