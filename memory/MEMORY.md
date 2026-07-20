# memory index（薄い pointer のみ——教訓の正典は docs/design/DEVELOPMENT.md）

<!-- 注: reviewer 汎用教訓は ~/.claude/agent-memory/reviewer/ 側にも記録あり（degrade-path-needs-failed-resource 等） -->


- [デモ段階の ratify 特例](demo-phase-ratify-waiver.md) — レビュー APPROVE＋ログ機構で人間 ratify 不要（正典=DEVELOPMENT §5.1）。対象 OS 下限は Android 4.4+/API19 に user 確定（2026-07-17）

- [Android ビルドツールチェーン](android-build-toolchain.md) — NDK r25/JBR(javac)/build-tools の所在。Gradle 無し→APK は hand-roll。実機保留でもビルド検証可

- **セッション再開はまず handoff**: `docs/sessions/2026-07-21_handoff_video.md`（**現在の入口**・**d 動画 第 1 closure＝`<video>` 矩形出力＋プレースホルダを設計→独立設計レビュー APPROVE→実装→ホスト検証→独立コードレビュー APPROVE まで完遂・実2b**。核心判断＝**VideoSurface は HAL trait でなく shell 層責務**〔engine は復号せず `Frame.videos` に矩形を出すだけ・再生はシェル・可搬 Rust 呼び手が無い＝blit を trait 化しない [[architecture/02 §1]] と同論理〕。layout `VideoBox`・engine `collect_videos`＋poster 再利用・paint プレースホルダ／engine API 二段・hal/hal-host・shell-host 無改変＝鉄律実証。設計=roadmap/03・Plan=implement/20・commit 9ab9ef9/3fa1956/141064d/e7a08ee。**残＝再生バックエンド〔次段・Android MediaPlayer=実機・ホスト=選定〕・スクロール追従の実配線・架昇格**。**user が実機接続済→Android 再生/実機スモークが現実的**。前=`docs/sessions/2026-07-19_handoff_next_video.md`（a-② 完了確認＋d 動画 kickoff）。前々=`docs/sessions/2026-07-18_handoff_async_fetch.md`（**a-② 取得の非同期化＝設計2R＋実装1R 独立レビュー APPROVE→実装→ホスト検証まで完遂・実2b**。shell-host を worker スレッド化〔engine/hal/hal-host 無改変＝鉄律実証・hal-android と同型〕。実装レビュー=commit 7694732・self-audit 裏取り確認。**残＝手動視覚〔人間・要ディスプレイ〕・架昇格**。設計=roadmap/10・実装 Plan=implement/19・実装=d93b8c9）。前々=`docs/sessions/2026-07-18_handoff_hal_android_complete.md`（**候補c hal-android 増分1〜5 完了＝インストール可能 APK まで到達**）。さらに前=`docs/sessions/2026-07-18_handoff_rendering_charset_inline.md`（**候補b レンダリング系 3 closure 完了**＝文字コード=charsetmin・インラインスタイル=inline-style・テーブル=table-layout をいずれも設計→独立レビュー APPROVE→実装→ホスト検証まで（実3・残=架昇格 ratify）。**候補c hal-android＝増分1〜5 全完了（2026-07-18・実装記録=implement/18・各増分 独立レビュー→回収済み）**: ①ログ機構 ②AndroidNet(hal::Net) ③JNI 境界(NativeEngine 11 メソッド) ④Java シェル層＋hand-roll APK ビルド ⑤戻る Document キャッシュ契約差の畳み込み（Android は「戻る＝再フェッチ」確定・メモリ制約ゆえ意図的分岐・境界付きキャッシュは backlog）。**インストール可能な署名済み APK=1.3MB（完全なエンジン+net 同梱）が armv7/API19 で組み上がるまで到達**。core 9 crate・hal trait 無改変＝移植性の鉄律を実証。**残＝実機スモーク（人間）・fetchmin の hal-android 配線（roadmap/06 残）・architecture 昇格 ratify**。次候補＝a-② 取得の非同期化→d 動画（handoff §5）。再利用資産=experiments/net-probe-api19・engine-so-api19。APK ビルドは [[android-build-toolchain]] 参照。前回 handoff=`2026-07-18_handoff_http_state_design.md`（roadmap/06 実2b）。**user 方針=実機以外解禁・実機保留のまま続行・「おすすめ順で候補を全部」**）→ 環境の非自明ポイントは `docs/sessions/2026-07-17_handoff_mvp_completion.md` §3

- 開発・文書ルールの正典: `docs/design/DEVELOPMENT.md`（鉄律=移植性最上位・レビュー規約・進め方）
- 設計の入口: `docs/design/architecture/00_overview.md`（**実3＝MVP 完成・検証済 2026-07-17**）
- MVP 検証記録: `docs/implement/09_mvp_verification.md`（全 11 項目・人間検証含む）
- 次の候補: `docs/design/roadmap/` — 候補b（07 文字コード・08 インラインスタイル・09 テーブル）＝実装/ホスト検証済・**候補c（02 Android 移植＝hal-android 増分1〜5）＝実装/ビルド検証/レビュー回収済（APK まで組み上がる・実機保留）**。**a-②（10 取得の非同期化）＝実装/ホスト検証済・実装レビュー APPROVE・実2b（残=手動視覚・架昇格）**。**d 動画（03）第 1 closure＝矩形出力＋プレースホルダ＝設計/実装/ホスト検証/両レビュー APPROVE 済・実2b（残=再生バックエンド〔次段〕・架昇格）**。次=**d 動画 第 2 closure＝再生バックエンド（Android MediaPlayer＝実機接続済で現実的）or 実機スモーク**。残=06 HTTP 状態層の hal-android 配線・05 画像/07/08/09/02/10/03 の architecture 昇格 ratify（人間・実機後）
- 検証ツール: `cargo run -p shell-host --example render_fixture -- <URL> <out.png> [幅] [scale]`（この端末はスクリーン収録権限なし→ screencapture 不可）
- プロジェクト目的の要点: レガシー **OS**（Android 4 機体）サポートが目的。閲覧対象はモダンサイトを含む（user 2026-07-16）
