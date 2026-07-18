# handoff 2026-07-18（続） — レンダリング系 3 closure 完了（文字コード・インラインスタイル・テーブル）→ 次=候補c Android

> **これは何か**: fresh セッション再開用 pointer 集。前回=[`2026-07-18 HTTP 状態層`](2026-07-18_handoff_http_state_design.md)（roadmap/06 ホスト完結・実2b）。環境の非自明ポイントは[`2026-07-17 MVP 完成版`](2026-07-17_handoff_mvp_completion.md) §3 が正準。
> **必読順**: ルート `CLAUDE.md` → [`design/DEVELOPMENT.md`](../design/DEVELOPMENT.md) → [`architecture/00`](../design/architecture/00_overview.md) → 本 doc。
> **user 方針（2026-07-18・継続）**: ①実機（テスト・確保）以外は進んで良い ②次セッションも実機は保留のまま設計と実装を続行（ホスト側は完結まで可・Android 側はビルドまで可）③デモ特例＝独立レビュー APPROVE で人間 ratify 不要（[`DEVELOPMENT §5.1`](../design/DEVELOPMENT.md)）。**user 指示「おすすめ順で候補を全部やる」**（推奨順＝b レンダリング→c Android に a-① 畳む→a-② 非同期→d 動画）。

## 1. このセッションの到達点（候補b レンダリング系・3 closure 完了）

いずれも **設計→独立レビュー APPROVE→実装→ホスト検証（単体＋結合＋視覚描画）** まで一気通貫。純計算 core のためホスト検証＝完全検証。**残＝3 つとも architecture 昇格 ratify（人間）のみ**（images と同扱い）。

1. **文字コード対応**（[`roadmap/07`](../design/roadmap/07_charset.md) 実3・[`implement/15`](../implement/15_charset_plan.md)）: 新 core crate **`charsetmin`**（no_std・依存ゼロ）。charset 検出（BOM→HTTP ヘッダ→`<meta>` prescan 1024B→UTF-8 fallback）＋Shift_JIS(CP932)/EUC-JP デコード。**単一 WHATWG index-jis0208 表 ~22KB**（`tools/gen_jis0208.py` 生成・SJIS/EUC 共有）。配線=`html::parse_document(bytes, content_type)`＋engine の `Charset{Detect/Utf8}` で 3 経路区別（二重デコード回避）。encoding_rs 却下理由=日本語限定 feature 無し＝CJK 全部盛り数百 KB。
2. **インラインスタイル**（[`roadmap/08`](../design/roadmap/08_inline_style.md) 実3・[`implement/16`](../implement/16_inline_style_plan.md)）: `style` 属性を **origin=2（UA=0/author=1 より上）** でカスケード注入。css の `parse_declarations` 公開＋style の `compute_element` 注入のみ（新規プロパティ不要）。inline 群内は order でソース順保証（安定ソート非依存）。
3. **テーブルレイアウト**（[`roadmap/09`](../design/roadmap/09_table_layout.md) 実3・[`implement/17`](../implement/17_table_layout_plan.md)）: layout に **`layout_table`** 新設。行×列格子（thead/tbody flatten・colspan）・**fixed 風列幅**（CSS/inline/width 属性の明示尊重→残り均等）・セルはブロック整形・行高＝セル最大高。presentational hint（`width`/`bgcolor` 属性）＋`style::parse_color` 公開。UA に td/th 等の display:block・padding・th bold。独立レビューで `parse_hex` マルチバイト panic（Blocker）と colspan 列爆発（Major・`MAX_TABLE_COLS=1024`）を回収。

commit 列: charset=e8b1e39→06f0235・inline=5379b1e→0affdec・handoff=db2c864・table=b5aa7c3(増分1)→31c367f(増分2)→80bd959(panic)→2769623(実3)。working tree クリーン。

## 2. 次の一手（候補・推奨順の続き）

1. **hal-android 本実装**（候補c・[`roadmap/02`](../design/roadmap/02_android_port.md)）: 設計済み一式（JNI/ログ機構/fetchmin 配線=roadmap/06 §8）。ここで候補a-①「戻る Document キャッシュ（shell-host 契約差）」＝roadmap/02:206-211 の「戻る＝再フェッチ」逸脱の解消を畳む。ビルドまで解禁・実機スモークのみ保留。**候補b（レンダリング系）は 3 closure 完了済み**。
3. **取得の非同期化**（候補a-②）: shell-host の winit 単スレッド UI フリーズ対策。※Android は engine thread 分離で UI 固まらない設計のため製品価値は相対的に低い（ホスト開発ツールの磨き込み）。
4. **動画**（候補d・[`roadmap/03`](../design/roadmap/03_video.md) 設0）: 最重量・優先度最低。設計から。
5. （待ち・人間）charset(07)・inline-style(08)・画像(05) の architecture 昇格 ratify。実機系（DNS 実測・4.4 実機確保）。

## 3. 検証の型（確立済み）

- ホスト決定的テスト（`cargo test --workspace`。cargo は PATH に無い→`export PATH="$HOME/.cargo/bin:$PATH"`）。
- 視覚検証: `cargo run -p shell-host --example render_fixture -- <URL|file://…> <out.png> [幅] [scale]`（この端末はスクリーン収録権限なし→screencapture 不可。PNG を Read で視認）。file:// で決定的 fixture を描画できる。
- 独立設計レビューは reviewer サブエージェントに投げ、Blocker/Major/Minor＋CONFIRMED/PLAUSIBLE で回す（§5.4）。CONDITIONAL→回収→Round2 APPROVE で確定。

## 4. 候補c（hal-android 本実装）着手手順 — 次セッションの一発起動用

> **状態**: 設計は [`roadmap/02`](../design/roadmap/02_android_port.md) に完備（JNI 型設計・ログ機構・ライフサイクル・Java シェル・APK 条件まで全て確定済み。読むのはこの 1 本で足りる）。実装層 `crates/hal-android` は**未作成**。ビルドまで解禁・**実機スモークのみ保留**（DNS 実測・4.4 実機確保が残・§roadmap/02「未実測」）。
> **再利用資産（実機 E2E 済み・ここから移植する）**: `experiments/net-probe-api19/src/lib.rs`（libc socket 直叩き＋rustls unbuffered `tls_stream`＋httpmin 統合の雛形。本実装時のレビュー注意 2 点＝roadmap/02:59-61）／`experiments/engine-so-api19/src/lib.rs`（no_std cdylib で Engine を dlopen 実行する最小形）／各 `experiments/*/.cargo/config.toml`（NDK r25・API19 clang のリンカ設定＝DT_NEEDED 明示/unwind スタブの流儀）。
> **鉄律の確認点**: core 9 crate・hal trait は**無改変**のまま載せる（唯一の例外＝no_std `log` facade 計装のみ）。hal-android は §DEVELOPMENT §4「unsafe 原則禁止」の明示的例外領域（全 unsafe に `// SAFETY:` 義務）。

推奨する増分の割り方（各増分＝独立レビュー可能な単位・commit を細かく）:

- **増分1: crate 骨格＋ログ機構 — ✅完了（2026-07-18・commit 66e5252→b19321c・記録=[`implement/18`](../implement/18_hal_android_plan.md)）**。`crates/hal-android`（cdylib・`cfg_attr(target_os="android", no_std)`）＋`log` facade＋`__android_log_write` logger＋panic handler(FATAL→abort)＋`JNI_OnLoad`(set_logger/set_max_level(Debug)/JNI_VERSION_1_6)。ルート `.cargo/config.toml` 新設（rustflags を android target スコープ＝host 不干渉・panic=abort・DT_NEEDED 明示・`-llog`）。検証＝ホスト単体 6 件・armv7/API19 で `.so` 生成・nm/readelf でシンボル健全・`cargo test --workspace`=223。独立レビュー APPROVE＋Minor 2 件回収済み。
- **増分2: AndroidNet（hal::Net 実装）— ✅完了（2026-07-18・commit 9837c13→373aaf2・記録=[`implement/18`](../implement/18_hal_android_plan.md) 増分2 節）**。`crates/hal-android/src/net.rs`＝DNS(getaddrinfo)→libc TCP(connect は non-blocking+poll で 15s デッドライン・SO_*TIMEO 15s)→TLS(rustls unbuffered+ring+webpki-roots)→httpmin::fetch→hal::Response。FetchError→NetError・Content-Type は hal-host と同型。レビュー注意2点（InsufficientSize 再試行・進捗ゼロ検出）反映。Cookie/cache(fetchmin) は Storage スロット未実装のため使わず httpmin 直接（roadmap/06 の残）。検証＝ホスト 15 件（mock connector で httpmin E2E＋実 socket で connect パス）・armv7/API19 ビルド＋probe で全 net シンボル bionic 解決・workspace 232。独立レビュー REQUEST_CHANGES→Major(connect timeout)含む全 6 件回収済み。
- **増分3: JNI 境界（Session ハンドル方式）— ✅完了（2026-07-18・commit ca96c8c/5eca873→9f0f394・記録=implement/18 増分3 節）**。NativeEngine 11 native メソッド（create/navigate/rerender/frame*/hitLink/currentTitle/currentUrl/destroy）を jni-sys 0.4(no_std・型/vtable のみ)で実装・静的解決。ロジックは host テスト済み Session に委譲。**完全なエンジン+net 同梱 .so=1.27MB が armv7/API19 でリンク成功**（Java_ 全 11 本+JNI_OnLoad エクスポート・getaddrinfo 等 bionic 解決）。独立レビュー APPROVE→Minor 3 回収済み。〔設計参照〕roadmap/02:141-171（文字列=生 UTF-8 byte[]・cssWidth=round(surfaceWidth/density)/scale=density 換算・単一 engine thread 契約）。
- **増分4: Java シェル層＋APK ビルド — ✅完了（2026-07-18・commit b533981→5e31660・記録=implement/18 増分4 節）**。`android/`＝NativeEngine(11 static native)/EngineThread(engine 専用 HandlerThread=唯一の呼び手・Bitmap blit・scrollY 単一所有・surfaceLock+surfaceValid で detach 非ブロッキング化)/BrowserApp(Application=session/戻るスタック・system フォント読込)/BrowserActivity(EditText+Go+SurfaceView・GestureDetector・回転 rerender・navInFlight ガード)。`android/build_apk.sh`＝Gradle 不使用 hand-roll（cargo→javac --release 8→d8 min-api19/build-tools35→aapt2→zip→zipalign→apksigner）。**署名済みインストール可能 APK=1.3MB（.so 同梱）が組み上がる**まで検証（aapt badging/apksigner v1=true）。独立レビュー NEEDS_DISCUSSION→Major(ANR)含む全 7 件回収。lib 名を liblegacy_brother.so に統一。
- **増分5: 戻る Document キャッシュ契約差の畳み込み — ✅完了（2026-07-18・commit 4a81e48・決定/文書）**。**Android は「戻る＝再フェッチ」を確定契約**（shell-host の全 Document 保持は desktop の RAM 前提・Android 4.x はメモリ制約で back スタック全 Document 保持は OOM リスク＝意図的分岐）。再フェッチ緩和は fetchmin(HTTP キャッシュ)の hal-android 配線(roadmap/06 残)に委ねる・境界付き Document キャッシュは backlog 起票。候補a-① を「決定＋backlog」で畳んだ。

**保留（実機確保後）**: KYV43(7.1.2) スモーク＋logcat 検証・4.4 実 OS の dlopen 実証＋メモリ観測・DNS 実測（roadmap/02:218-231）。これらはデモ特例の対象外（人間・実機）なので**本セッション群では触らない**。**APK ビルドは可能**（ツールチェーン=memory `android-build-toolchain`・`bash android/build_apk.sh`）。

## 5. hal-android 完了後の次候補（推奨順の続き）

候補c（hal-android）は増分1〜5 完了。次は handoff §2 の推奨順に従い: **a-② 取得の非同期化**（shell-host の winit 単スレッド UI フリーズ対策・backlog 起票済み）→ **d 動画**（roadmap/03・設0・最重量）。待ち＝実機スモーク（人間）・fetchmin の hal-android 配線（roadmap/06 残）・charset/inline-style/images/table/android の architecture 昇格 ratify（人間・実機後）。

**起票の型**: 着手時にまず `roadmap/02` を「設2→実装中」へ状態更新し、増分ごとに implement Plan を起こす（charset/table と同じ流儀）。architecture 昇格（[`architecture/02 §Android 実装`](../design/architecture/02_hal_contract.md)）は実機スモーク後——本セッション群では到達しない（＝残タスクとして明示）。
