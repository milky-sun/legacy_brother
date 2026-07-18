# handoff 2026-07-18（続々） — hal-android（Android 移植）増分1〜5 完了 → 次=a-② 非同期化 or 実機準備

> **これは何か**: fresh セッション再開用 pointer 集。前回=[`2026-07-18 レンダリング系3closure→Android着手手順`](2026-07-18_handoff_rendering_charset_inline.md)（候補b 完了＋候補c の増分1〜5 着手手順を §4 に具体化）。本 doc はその候補c を**完遂**した記録と次の一手。
> **必読順**: ルート `CLAUDE.md` → [`design/DEVELOPMENT.md`](../design/DEVELOPMENT.md) → [`architecture/00`](../design/architecture/00_overview.md) → 本 doc。環境の非自明ポイントは[`2026-07-17 MVP 完成版`](2026-07-17_handoff_mvp_completion.md) §3＋memory `android-build-toolchain` が正準。
> **user 方針（継続・2026-07-18）**: ①実機（テスト・確保）以外は進んで良い ②実機は保留のまま設計と実装を続行（ホストは完結まで・Android はビルドまで可）③デモ特例＝独立レビュー APPROVE で人間 ratify 不要（[`DEVELOPMENT §5.1`](../design/DEVELOPMENT.md)）。推奨順＝b レンダリング→**c Android（完了）**→a-② 非同期→d 動画。**次セッションの方針は user 未確定**（下記 §3 の 3 択を提示済み・「黙って続行なら a-②」）。

## 1. このセッションの到達点（候補c hal-android・増分1〜5 完了）

**完全な自作ブラウザエンジン＋net スタックを同梱した、インストール可能な署名済み APK（1.3MB・minSdk19/armv7）が Gradle 無しで組み上がる**ところまで到達。各増分は **設計→実装→検証→独立レビュー→回収** を一貫。実装記録の正典＝[`implement/18`](../implement/18_hal_android_plan.md)、設計正典＝[`roadmap/02`](../design/roadmap/02_android_port.md)（状態＝実装中・増分1〜5 済・残=実機/fetchmin配線/架昇格）。

| # | 増分 | commit | 検証 | レビュー |
|---|---|---|---|---|
| 1 | crate 骨格＋ログ機構（`__android_log_write`・panic→FATAL→abort・`JNI_OnLoad`） | 66e5252→b19321c | host 6・armv7 .so・nm/readelf | APPROVE→Minor2 |
| 2 | AndroidNet（DNS getaddrinfo→libc TCP(connect 15s)→TLS rustls→httpmin→hal::Response） | 9837c13→373aaf2 | host 15（mock connector＋実socket）・probe で bionic 解決 | REQUEST_CHANGES→Major(connect timeout)含6件 |
| 3 | JNI 境界 NativeEngine 11 メソッド（jni-sys 0.4・ハンドル方式） | ca96c8c/5eca873→9f0f394 | .so 1.27MB・Java_ 全11本静的解決 | APPROVE→Minor3 |
| 4 | Java シェル層＋hand-roll APK ビルド | b533981→5e31660 | APK 1.3MB・aapt badging・apksigner v1=true | NEEDS_DISCUSSION→Major(ANR)含7件 |
| 5 | 戻る Document キャッシュ契約差の畳み込み（候補a-①） | 4a81e48→c0d10c7 | 決定/文書 | APPROVE→根拠精度6件 |

- **鉄律の実証**: core 9 crate・hal trait は**完全無改変**（唯一の計装＝no_std `log` facade）。OS 依存は `crates/hal-android`＋`android/`（Java）に閉じ込め。
- **戻る＝再フェッチは Android の確定契約**（増分5・メモリ制約ゆえ shell-host と意図的分岐。fetchmin 配線で緩和・境界付き Document キャッシュは backlog）。
- working tree クリーン・全 banking 済み・`cargo test --workspace`=238 passed。

## 2. 生成物と再現手順

- **native**: `crates/hal-android`（cdylib・`[lib] name="legacy_brother"`→`liblegacy_brother.so`）。`#![cfg_attr(target_os="android", no_std)]`。`src/{lib.rs(logger/JNI_OnLoad/panic/alloc), net.rs(AndroidNet), session.rs(Session・host テスト対象), jni.rs(android 限定・NativeEngine 11)}`。
- **Java シェル**: `android/src/jp/legacybrother/shell/{NativeEngine,EngineThread,BrowserApp,BrowserActivity}.java`＋`AndroidManifest.xml`。
- **APK ビルド**: `bash android/build_apk.sh`（cargo→javac --release 8→d8 min-api19/build-tools35→aapt2 link→zip→zipalign→apksigner v1/v2/v3）。生成物（build/・.apk・.idsig・debug.keystore）は `.gitignore`。
- **ツールチェーン所在**: memory `android-build-toolchain`（NDK r25・JBR javac＝`/Applications/Android Studio.app/Contents/jbr/Contents/Home/bin`・build-tools 35.0.0・Gradle 無し）。ルート `.cargo/config.toml` に armv7 linker＋rustflags(panic=abort/DT_NEEDED/-llog)＋`[env]` CC_/AR_。
- **cargo は PATH 外** → `export PATH="$HOME/.cargo/bin:$PATH"`。

## 3. 次の一手（推奨順の続き・**user 方針確認待ち**）

セッション末に以下 3 択を提示済み（user 応答は「handoff を残せ」＝方針は次セッションで確定）:

1. **a-② 取得の非同期化**（[`04 backlog`](../design/roadmap/04_backlog.md)「取得の非同期化」）: shell-host の winit 単スレッドで navigate 時に同期 fetch（timeout 15s）＝大きなページで UI フリーズ。※ただし **Android は engine thread 分離で UI が固まらない設計ゆえ製品価値は相対的に低い**（ホスト開発ツールの磨き込み）。昇格先=architecture/01 §engine API。
2. **実機スモーク準備側**: Android が完成したので、実機確保後の検証項目・手順（KYV43/4.4 での install→navigate→表示・logcat・回転・戻る・タップ・故意 panic の FATAL）を整備。実行自体は人間・実機。
3. **d 動画**（[`roadmap/03`](../design/roadmap/03_video.md)・設0・最重量・最低優先）: 設計から。

**黙って続行なら 1（a-②）**。ただし低価値と明記されている点に留意。

## 4. 残タスク（本セッション範囲外・明示）

- **実機スモーク**（人間・実機）: KYV43(7.1.2) と Android 4.4 実 OS。dlopen 実証・メモリ観測・DNS(getaddrinfo)実測（roadmap/02:227-231）。JNI の実呼び出し（JVM 引数授受）はホスト検証不能＝実機まで残る。**デモ特例の対象外**（人間・実機）なので本セッション群では触らない。
- **fetchmin の hal-android 配線**（[`roadmap/06`](../design/roadmap/06_http_state.md) 残）: 現状 AndroidNet は httpmin 直接（Cookie/cache 無し）。fetchmin を載せると戻る＝再フェッチがキャッシュヒット化。Storage HAL スロット（AndroidStorage）実装が前提。
- **architecture 昇格 ratify**（人間・実機後）: charset(07)・inline-style(08)・images(05)・table(09)・android(02)。昇格時に architecture/02 へ「戻る＝再フェッチの意図的差」を記録＋architecture/01 の「戻る/進むで再フェッチしない」は保持シェル限定へ（増分5 で予告済み）。

## 5. 検証の型（確立済み・再掲）

- ホスト決定的テスト（`cargo test --workspace`＝238。hal-android は host 21）。
- **hal-android の android ビルド検証**: `cargo build -p hal-android --release --target armv7-linux-androideabi`＋`llvm-nm -D`/`llvm-readelf -d`（`~/Library/Android/sdk/ndk/25.2.9519653/toolchains/llvm/prebuilt/darwin-x86_64/bin/`）でシンボル/DT_NEEDED 確認。net など未到達コードのリンクは**使い捨て probe**（AndroidNet を到達可能にして nm 確認・コミットしない）で先行検証した。
- **APK ビルド検証**: `bash android/build_apk.sh`→`aapt dump badging`（pkg/minSdk/permission/launcher）＋`apksigner verify -v`（v1=true が minSdk<24 必須）＋`unzip -l`（dex/.so 同梱）。
- 独立設計/コードレビューは reviewer サブエージェントへ（Blocker/Major/Minor＋CONFIRMED/PLAUSIBLE・§5.4）。
- 視覚検証（ホスト）: `cargo run -p shell-host --example render_fixture -- <URL|file://…> <out.png> [幅] [scale]`（この端末はスクリーン収録権限なし→PNG を Read で視認）。
