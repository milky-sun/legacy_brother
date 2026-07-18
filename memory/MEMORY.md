# memory index（薄い pointer のみ——教訓の正典は docs/design/DEVELOPMENT.md）

- [デモ段階の ratify 特例](demo-phase-ratify-waiver.md) — レビュー APPROVE＋ログ機構で人間 ratify 不要（正典=DEVELOPMENT §5.1）。対象 OS 下限は Android 4.4+/API19 に user 確定（2026-07-17）

- [Android ビルドツールチェーン](android-build-toolchain.md) — NDK r25/JBR(javac)/build-tools の所在。Gradle 無し→APK は hand-roll。実機保留でもビルド検証可

- **セッション再開はまず handoff**: `docs/sessions/2026-07-18_handoff_rendering_charset_inline.md`（最新: **候補b レンダリング系 3 closure 完了**＝文字コード=charsetmin・インラインスタイル=inline-style・テーブル=table-layout をいずれも設計→独立レビュー APPROVE→実装→ホスト検証まで（実3・残=架昇格 ratify）。**候補c hal-android 進行中**＝handoff §4 の増分1〜5（crate骨格+ログ→AndroidNet→JNI境界→Javaシェル→戻るキャッシュ畳み込み）。**増分1（ログ機構）・増分2（AndroidNet=hal::Net）・増分3（JNI 境界=NativeEngine 11 メソッド）はいずれも実装/ホスト検証/独立レビュー→回収まで完了（2026-07-18・実装記録=implement/18）**。増分3 で完全なエンジン+net 同梱 .so=1.27MB が armv7/API19 でリンク成功（Java_ 全 11 本+JNI_OnLoad・getaddrinfo 等 bionic 解決）。**次=増分4 Java シェル層**（Activity/SurfaceView/engine thread/Bitmap blit/戻るスタック/APK・handoff §4 増分4）。再利用資産=experiments/net-probe-api19・engine-so-api19。前回 handoff=`2026-07-18_handoff_http_state_design.md`（roadmap/06 実2b）。**user 方針=実機以外解禁・実機保留のまま続行・「おすすめ順で候補を全部」**）→ 環境の非自明ポイントは `docs/sessions/2026-07-17_handoff_mvp_completion.md` §3

- 開発・文書ルールの正典: `docs/design/DEVELOPMENT.md`（鉄律=移植性最上位・レビュー規約・進め方）
- 設計の入口: `docs/design/architecture/00_overview.md`（**実3＝MVP 完成・検証済 2026-07-17**）
- MVP 検証記録: `docs/implement/09_mvp_verification.md`（全 11 項目・人間検証含む）
- 次の候補: `docs/design/roadmap/` — **07 文字コード・08 インラインスタイル・09 テーブル＝実装/ホスト検証済（実3・残=架昇格 ratify）で候補b 完了**・次=02 Android 移植（hal-android＋Java シェル本実装。ここで戻る Document キャッシュ契約差を畳む。ビルドまで解禁・実機保留）・06 HTTP 状態層は残=hal-android 配線・05 画像の実3 昇格 ratify（人間）・03 動画・04 backlog（ナビ非同期化等）
- 検証ツール: `cargo run -p shell-host --example render_fixture -- <URL> <out.png> [幅] [scale]`（この端末はスクリーン収録権限なし→ screencapture 不可）
- プロジェクト目的の要点: レガシー **OS**（Android 4 機体）サポートが目的。閲覧対象はモダンサイトを含む（user 2026-07-16）
