# implement/18 — hal-android 実装記録（Android 移植・候補c）

> 設計正典: [`roadmap/02_android_port.md`](../design/roadmap/02_android_port.md)（Android 4 移植）。
> 本 doc は実装のコードアンカー・配線・検証記録（[`DEVELOPMENT §2.1`](../design/DEVELOPMENT.md) routing）。
> **増分の割り方は handoff（`docs/sessions/2026-07-18_handoff_rendering_charset_inline.md`）§4** に従う。
> 実機スモーク（KYV43・4.4）は本セッション群では触らない残項目（人間・実機）。

## 増分1 — crate 骨格＋ログ機構（2026-07-18・実装/ホスト検証済）

### 到達点

`crates/hal-android` を workspace member として新設（`crate-type=["cdylib"]`）。armv7/API19 で `.so`
を生成でき、`JNI_OnLoad` で `log` facade に Android logger（`__android_log_write` 直叩き）を注入する
骨格が通った。**ログ機構はデモ特例（DEVELOPMENT §5.1）の必須要件**（roadmap/02 §ログ機構）。
Net(hal::Net)・JNI 境界・Java シェルは後続増分（handoff §4 の増分2〜5）。

### 構造の要点（コードアンカー）

- **ターゲット分岐**（`crates/hal-android/src/lib.rs`）: `#![cfg_attr(target_os = "android", no_std)]`。
  no_std 機構（bionic 委譲アロケータ・`#[panic_handler]`・`__android_log_write` FFI・`JNI_OnLoad`・
  unwind スタブ）は `#[cfg(target_os = "android")]` で隔離し、**純粋ロジック（`android_priority`
  レベル写像・`format_message` 整形）は全ターゲット共通**でコンパイルしてホスト `cargo test` に乗せる。
  ホストビルドの `write_log_raw` は no-op（liblog 不在）。`hal` crate の `cfg_attr(not(test))` 流儀より
  android/host の対称性が明確なため target 分岐を採用。
- **logger 実体** `AndroidLogger: log::Log`: `log()`＝`android_priority`（VERBOSE=2..ERROR=6・FATAL=7 は
  panic 専用）＋`format_message`（`"<target>: <message>"`・内部 NUL は空白置換・末尾 NUL 付与）→
  `write_log_raw`。タグは `legacy_brother`。`enabled` は常に true（絞りは `set_max_level` に委任）。
- **`JNI_OnLoad`**（android のみ・`#[no_mangle] extern "C"`）: `init_logger`（`set_logger`＋
  `set_max_level(Debug)`——デモ設定・将来 release=Info）→`JNI_VERSION_1_6`(0x00010006) を返す。
  `set_logger` の多重呼び出し `Err` は無視（二重ロードで panic させない）。
- **bionic 委譲アロケータ** `android_alloc::BionicAlloc`: `memalign`/`free`（API19 に存在）。
  engine-so-api19 と同一流儀。
- **panic handler**（android のみ）: `"FATAL panic: {info}"` を **FATAL(7)** で logcat へ書いてから
  bionic `abort`（黙って落ちない・デバッグ可能性の要）。
- **unwind スタブ** `rust_eh_personality`/`_Unwind_Resume`: panic=abort で到達不能だが precompiled
  core/alloc の landing pad 参照解決用に定義供給（engine-so-api19 と同じ）。

### ビルド設定（workspace 統合の要点）

- **workspace member 追加**: `Cargo.toml` members に `crates/hal-android`。依存は `log`
  （default-features 無効・no_std）1 本のみ（増分1 時点）。
- **ルート `.cargo/config.toml` 新設**（従来無し）: `[target.armv7-linux-androideabi]` に NDK r25 の
  API19 clang linker と rustflags。**rustflags は `[build]` でなく target スコープ**——experiments は
  standalone（android 専用ビルド）ゆえ `[build]` 一律だが、workspace では host（`cargo test
  --workspace` 等）まで壊すため android target 限定にする。
  - `-C panic=abort`: no_std cdylib は unwind を持ち込めない。member crate は `[profile.*]` を持てない
    （ルート一括になり host を巻き込む・cargo が警告）ため、target 限定でここに置く。
  - `-Wl,--no-as-needed -lc -ldl`（DT_NEEDED 明示・implement/10 教訓①）＋**`-llog`**（liblog.so を
    DT_NEEDED 明示・`__android_log_write` 解決）。

### 検証記録（ホスト決定的＋クロスビルド）

1. **ホスト単体テスト 5 件**（`cargo test -p hal-android`・全 green）: priority 写像 5 レベル・タグ NUL
   終端・`format_message`（target+本文・末尾 NUL）・内部 NUL の空白置換・`Log::log` の no-op 無 panic。
2. **armv7/API19 リリースビルド**: `cargo build -p hal-android --release --target
   armv7-linux-androideabi` 成功→`libhal_android.so`（17.7KB）生成。
3. **シンボル静的解決**（`llvm-nm -D`/`llvm-readelf -d`）:
   - エクスポート（`T`）: `JNI_OnLoad`・`rust_eh_personality`・`_Unwind_Resume`。
   - 未定義（`U`・実行時 bionic/liblog 解決）: `__android_log_write`・`abort@LIBC`・`memalign@LIBC`。
   - DT_NEEDED: `libc.so`・`libdl.so`・**`liblog.so`**（`-llog` が効いた）。
4. **ワークスペース無傷**: `cargo test --workspace` = **222 passed**（従来 217 ＋ hal-android 5）。
   ルート config.toml の target スコープが host ビルドに波及しないことを実証。

### 独立レビュー（reviewer サブエージェント・APPROVE）

コミット 66e5252 を独立レビューに付し **APPROVE**（Blocker/Major 0・Minor 3・nit 1）。重点観点
（正しさ・unsafe 健全性・移植性鉄律・ビルド設定）は正典と整合を CONFIRMED。回収:

- **NUL サニタイズの二重実装**（Minor・CONFIRMED）→ `to_cstring_bytes(&str)` 共通ヘルパへ集約し
  `format_message`・panic handler の双方から呼ぶ。ホスト単体テスト 1 件追加（計 6 件）。
- **`_Unwind_Resume` の busy-hang**（Minor・PLAUSIBLE）→ `loop {}` を `abort_process()` へ変更し
  「黙って落ちない」方針と一貫させた（panic handler も同じ abort 経路へ集約）。
- **NDK リンカの絶対パスがマシン依存**（Minor・CONFIRMED）→ 機能ブロックしないため committed 値は
  残しつつ、`.cargo/config.toml` に環境変数 `CARGO_TARGET_ARMV7_LINUX_ANDROIDEABI_LINKER` での
  上書き手段を明記（単独 demo 環境前提・experiments/* と同流儀）。
- nit（logcat 4KB トランケーション）は記録のみ（正しさ影響なし・据え置き）。

回収後再検証: ホスト 6 件緑・armv7/API19 ビルド成功・`JNI_OnLoad`/`_Unwind_Resume`/`abort` シンボル健全。

### 残（増分1 の範囲外・後続）

- **実機スモーク**（KYV43・7.1.2 での dlopen・logcat に `JNI_OnLoad` ログ・故意 panic の FATAL 確認）と
  4.4 実 OS 実証は人間・実機タスク（roadmap/02 §検証計画・本セッション群では触らない）。
- 増分2＝AndroidNet（hal::Net・net-probe-api19 移植）／増分3＝JNI 境界／増分4＝Java シェル／
  増分5＝戻る Document キャッシュ契約差の畳み込み（handoff §4）。

## 増分2 — AndroidNet（hal::Net 実装）（2026-07-18・実装/検証済）

### 到達点

`crates/hal-android/src/net.rs` に **`AndroidNet`（`hal::Net` 実装）** を新設。経路は
DNS(`getaddrinfo`)→ libc TCP(`SO_RCVTIMEO`/`SO_SNDTIMEO` 15s)→ TLS(rustls unbuffered＋ring＋
webpki-roots)→ `httpmin::fetch` → `hal::Response`。net-probe-api19 の socket/tls_stream/
TimeProvider 雛形（実機 E2E 済み）から移植し、コードレビュー注意 2 点を反映。armv7/API19 で
ring の C/asm 込みビルド成功＋全 net シンボルの bionic 解決を確認、ホストは mock connector で
httpmin 統合を決定的にテスト。

### 実装の要点（コードアンカー）

- **`AndroidNet`**: `tls_config: Arc<ClientConfig>` を `new()` で 1 度構築（Session 生成時想定）。
  `fetch(&self, url)` は `AndroidConnector` を作り `fetch_via(connector, url)` へ委譲（ログ計装付き）。
- **`fetch_via(&mut dyn Connector, url)`**（分離の要点）: `httpmin::fetch`→`map_err`→`to_hal_response`。
  connector を引数で受けるためホストは mock connector で決定的に E2E 検証できる。
- **写像**: `map_err`（`FetchError`→`NetError` 機械写像・hal-host と同一）・`to_hal_response`
  （Content-Type は大小無視・生値。hal-host `crates/hal-host/src/net.rs` と同型）。
- **DNS＋TCP** `resolve_and_connect`: `getaddrinfo`（node=host・service=ポート 10 進文字列で
  sockaddr にポートを載せ family 手動パッチを回避・`AF_UNSPEC`/`SOCK_STREAM`）→ 返アドレスを順に
  `try_connect`（`socket`→`set_socket_timeouts`→`connect`・失敗は次へ）→ `freeaddrinfo`。全アドレス
  失敗で `Connect`、getaddrinfo 失敗で `Dns`。`c_char` 符号差（macos=i8/android arm=u8）は
  `as *const libc::c_char` で吸収。
- **timeout 写像** `classify_socket_error`＋`os_errno`（cfg 分岐: android=`__errno`・darwin=`__error`・
  linux=`__errno_location`）: recv/send の非正値のうち `EAGAIN`/`EWOULDBLOCK`（SO_*TIMEO 起因）は
  `Timeout`、他は `Io`（設計の syscall 単位アイドルタイムアウトを honor。雛形は一律 Io だった）。
- **`TcpStream`**（libc 直叩き・`Drop` で close）／**`TlsStream`**（rustls unbuffered を `httpmin::Stream`
  に包む・close_notify のみ `Ok(0)`・他切断は `Io`＝truncation 検出）。
- **レビュー注意 2 点の反映**（roadmap/02:59-61）:
  - ① `EncodeError::InsufficientSize`/`EncryptError::InsufficientSize` を `required_size` へ resize して
    再試行（雛形は固定 16KiB で一律 `Tls` エラー）。`drive` の EncodeTlsData と `write_all` の encrypt 両方。
  - ② `TlsStream::read` に進捗ゼロ検出（`MAX_EMPTY_DRIVES=64`）——空ペイロードレコード連発で
    無限ループしないよう上限で `Io`。
- **無改変**: hal trait・core 群・増分1 のログ機構。`lib.rs` は `mod net; pub use net::AndroidNet;` のみ追加。

### スコープ外（意図的・後続）

- **Cookie/キャッシュ（fetchmin）は使わず httpmin::fetch を直接**呼ぶ（roadmap/02:174-177 通り）。
  fetchmin 配線は Storage HAL スロット（AndroidStorage）未実装のため後続——architecture/02 §5 の
  「hal-android 配線」残。hal-host は `fetchmin::fetch` 経由だが Android は増分2 では素の httpmin。
- `file://` は非対応（httpmin が `UnsupportedScheme`。about: 系は Net を通らない）。

### ビルド設定の追加（ring クロスビルド）

- `Cargo.toml` に依存追加: `hal`・`httpmin`（path）・`libc`(default-features 無効)・
  `rustls`0.23(default-features 無効・`["ring","tls12"]`・tls12 は 4.x 実サイト到達で hal-host パリティ)・
  `webpki-roots`0.26。
- ルート `.cargo/config.toml` に `[env]` 追加: `CC_armv7_linux_androideabi`（API19 clang）＋
  `AR_armv7_linux_androideabi`（NDK llvm-ar）——ring の cc-rs が C/asm ビルドに要求
  （未設定だと `arm-linux-androideabi-clang`/`-ar` を探して失敗・implement/12 の実測どおり）。
  これもマシン依存絶対パス（env で各自上書き可）。`CC_*`/`AR_*` は android target の cc-rs のみが読むため host 無害。

### 検証記録

1. **ホスト単体 6 件**（`cargo test -p hal-android`・計 12 件緑）: `map_err` 全 6 種・`to_hal_response`
   （Content-Type 大小無視・欠落時 None）・`to_cstring` 内部 NUL 拒否・**mock connector で httpmin 統合
   E2E**（CL 明示 200 応答の body/Content-Type/final_url・非 http(s) の UnsupportedScheme）。
2. **armv7/API19 リリースビルド成功**（ring の C/asm 込み・13.9s）。警告ゼロ。これにより libc
   `getaddrinfo`/`socket`/`setsockopt`/`__errno`・rustls unbuffered・ring・`c_char` 移植性が
   **android 向けにコンパイル解決**することを実証（`libc::__errno` が android で有効＝符号/シンボル正）。
3. **net スタックのリンク到達性を使い捨て probe で先行実証**（コミットせず）: `AndroidNet` を到達可能に
   した `.so` に `getaddrinfo@LIBC`/`freeaddrinfo`/`socket`/`connect`/`setsockopt`/`recv`/`send`/
   `__errno@LIBC`/`time@LIBC` が未定義（bionic 解決）で載り、`.so` は 925KB（net-probe の 903KB と
   整合）。増分3 で JNI が呼び手を配線した時点でリンクすることを de-risk。
4. **ワークスペース無傷**: `cargo test --workspace` = **229 passed**（増分1 の 223 から net の +6）。

### 独立レビュー（reviewer サブエージェント・REQUEST_CHANGES→回収）

コミット 9837c13 を独立レビュー。unsafe 健全性・リソース漏れ（freeaddrinfo/fd）・契約整合
（Ok(0)=EOF・close_notify・timeout 写像）・レビュー注意 2 点はいずれも CONFIRMED で合格。
指摘（Major 1・Minor 5）を全件回収:

- **【Major・CONFIRMED】connect が 15s に縛られない**（`SO_*TIMEO` は recv/send のみ）→ 到達不能ホストで
  OS 既定（数十秒〜数分）ハング・hal-host の `connect_timeout(15s)` と非パリティ。→ `connect_with_timeout`
  を実装（O_NONBLOCK→connect→`EINPROGRESS`→`poll(POLLOUT, 15s)`→`SO_ERROR` 確認→blocking 復元）。
  期限超過は `Timeout`、拒否は `Connect`（分類も hal-host と一致）。**Minor（connect 分類の非対称）も同時解消**。
- **【Minor・PLAUSIBLE】send==0 で stale errno 誤分類** → `n<0` のみ errno 参照・`n==0` は無条件 `Io`。
- **【Minor・CONFIRMED】EncodeTlsData ごとの 16KiB 再確保** → `outgoing` を drive ループ外で 1 本確保し
  Encode 腕で resize（縮小しない）再利用。
- **【Minor・PLAUSIBLE】URL クエリの logcat 漏れ**（token 等）→ `redact_query`（`?`/`#` 以降を落とす）を
  fetch の debug ログに適用。
- **【Minor・CONFIRMED】os_errno の未対応ターゲット・`all()` 冗長** → `all()` 除去＋
  `#[cfg(not(any(...)))] compile_error!` で明示失敗。

回収後の追加検証: ホスト単体 +3 件（`redact_query`・**実 socket で `resolve_and_connect` の成功
（127.0.0.1 数値解決＋non-blocking connect＋poll）と拒否ポート Err**）。armv7/API19 ビルド警告ゼロ、
使い捨て probe で `poll`/`fcntl`/`getsockopt`/`getaddrinfo`/`connect` の bionic 解決を再確認。
`cargo test --workspace` = **232 passed**。

### 残（増分2 の範囲外）

- 実行時の DNS/socket/TLS スモークは実機タスク（getaddrinfo 実測は roadmap/02 の既存残・実機/Wi-Fi 待ち）。
- 増分3＝JNI 境界（`AndroidNet` を Session に載せて create/navigate から呼ぶ）で net が実リンクする。

## 増分3 — JNI 境界（Session ハンドル方式）（2026-07-18・実装/検証済）

### 到達点

`jp.legacybrother.shell.NativeEngine` の native メソッド 11 本を実装。**完全なブラウザエンジン＋net
スタックを同梱した JNI cdylib が armv7/API19 でリンク成功**（`.so` 1.27MB・`Java_..._*` 全シンボル
静的解決・`getaddrinfo`/`__android_log_write` 等 bionic 解決）。ロジックは host テスト済みの `Session`
に委譲し、JNI 層は薄い glue に留める。**ここで増分2 の net が create/navigate 経由で実リンクした**。

### 構造（3a=Session・3b=JNI）

- **3a `session.rs`（全ターゲット・host テスト対象・commit ca96c8c）**: `Session`＝`Engine`＋
  `Box<dyn Net>`＋`Option<Document>`＋`Option<Frame>`。
  - `new(font_ttf, net)`: `ensure_font`（fontdue が bytes 所有→TTF は後で破棄可）。parse 不能は `Err`
    →JNI は create でハンドル 0。
  - `navigate(url, css_width, scale)`: `engine.load`→`render`。**失敗でもエラーページを内部生成して
    render＝Frame は常に有効**（hal-host/shell-host と同契約）。戻り＝エラーコード。
  - `rerender(css_width, scale)`: Document 保持時は再レイアウト（`doc.take()`→render→戻す。回転/幅変更）。
    未保持は `CODE_INTERNAL(-9)`。
  - `hit_link`（`frame.links` のヒットテスト・ページ座標）／`current_title`／`current_url`。
  - エラーコード表 `CODE_*`（0/-1〜-9・roadmap/02:164-167）＝`load_error_code`（`LoadError`→i32）。
    `error_page_html`（`engine::escape_html`・shell-host と同型）。
- **3b `jni.rs`（android 限定・`#[cfg(target_os="android")]`・jni-sys 使用）**: 11 native メソッド
  （`create`/`navigate`/`rerender`/`frameWidth`/`frameHeight`/`frameTruncated`/`framePixels`/
  `hitLink`/`currentTitleUtf8`/`currentUrlUtf8`/`destroy`）。
  - ハンドル方式: `create` が `Box::into_raw(Session)` を `long` で返し、全メソッドが第一引数で受け
    `destroy` で `Box::from_raw`。static 可変状態なし。
  - 文字列は方向問わず生 UTF-8 `byte[]`（`read_byte_array`＝`GetArrayLength`+`GetByteArrayRegion`／
    `new_byte_array`＝`NewByteArray`+`SetByteArrayRegion`。Modified UTF-8 の `NewStringUTF` 回避）。
  - `framePixels`: `GetDirectBufferAddress`/`Capacity`（jni-sys の `v1_4`）→ `copy_nonoverlapping`。
    dst 非 direct=-10・容量不足=-11・行 stride=width×4（Frame.pixels そのまま）。
  - jni-sys 0.4（no_std・fn ポインタは Option 非包で直呼び `(**env).v1_1.GetArrayLength(...)`・
    GetDirectBuffer* は `v1_4`）を型・vtable にのみ使用。エクスポートは静的解決（RegisterNatives 不使用）。
  - スレッド契約: 単一 engine thread 前提で Rust 側は排他プリミティブ無し（`session_mut` は `as_mut`）。

### 検証記録

1. **ホスト単体 6 件**（session・計 21 件緑）: `load_error_code` 全表・`error_page_html` エスケープ・
   **mock net＋実フォントで navigate 成功（Frame/pixels 長/title/url）・navigate エラー（コード返却＋
   エラーページ Frame 有効）・rerender（未保持 -9／幅変更成功）・bad font 拒否**。JNI 層は JVM 前提の
   ため host テスト対象外（薄い glue・ロジックは Session 側で網羅）。
2. **armv7/API19 リリースビルド成功**（警告ゼロ・`.so` 1.27MB）。`llvm-nm -D`: **`Java_jp_legacybrother_
   shell_NativeEngine_*` 全 11 本＋`JNI_OnLoad` エクスポート**（静的解決）、`getaddrinfo`/
   `__android_log_write`/`memalign` 等が bionic 未定義解決。DT_NEEDED=libc/libdl/liblog。
   増分2 の net が create/navigate 経由で実リンクしたことをここで確認（使い捨て probe 不要に）。
3. **ワークスペース無傷**: `cargo test --workspace` = **238 passed**。

### 独立レビュー（reviewer サブエージェント・APPROVE→回収）

コミット ca96c8c/5eca873 を独立レビュー。**ハンドル・ライフサイクル安全性（Box round-trip・32-bit
jlong 復元・二重 destroy 防止・null デリファレンス無し）・JNI 契約・エラーコード表一致・shell-host
整合・鉄律（core/hal/engine 無改変）**をいずれも CONFIRMED で合格＝**APPROVE**（Blocker/Major 0・
Minor 3・nit 2）。回収:

- **【Minor・PLAUSIBLE】`NewByteArray` OOM 失敗で pending 例外が残り null 契約と衝突**（hitLink の
  「ヒット無し」null と OOM が区別不能）→ 失敗時 `ExceptionClear` で例外を消して純粋 null を返す。
- **【Minor・PLAUSIBLE】読み取りアクセサが `&mut Session`** → `session_ref(&Session)` を追加し
  frameWidth/Height/Truncated/framePixels/hitLink/currentTitle/currentUrl を読み取り参照に変更
  （`&mut` 生成面を navigate/rerender に限定＝aliasing サーフェス縮小）。
- **【Minor・CONFIRMED】framePixels の -9 が roadmap/02 に未記載** → 正典 framePixels 契約に
  「無効ハンドル/Frame 未保持＝-9」を追記（doc drift 予防）。
- **【nit】host 非テストビルドの `TAG` dead_code 警告** → `#[cfg_attr(not(android), allow(dead_code))]`。

回収後: host 警告ゼロ・21 件緑・armv7/API19 ビルド警告ゼロ・`Java_..._*` 全 11 本維持・
workspace 238 passed。

### 残（増分3 の範囲外・後続）

- **実機スモーク**（KYV43/4.4 で create→navigate→framePixels→表示・logcat ログ・故意 panic FATAL）は
  人間・実機タスク。JNI の実呼び出し（JVM からの引数授受）はホストで検証不能＝実機まで残る。
- 増分4＝Java シェル層（Activity・SurfaceView・engine thread・Bitmap blit・戻るスタック）／
  増分5＝戻る Document キャッシュ契約差の畳み込み（handoff §4）。

## 増分4 — Java シェル層＋APK ビルド（2026-07-18・実装/ビルド検証済）

### 到達点

`android/` に Java シェル一式＋hand-roll ビルドスクリプトを新設し、**署名済み・インストール可能な APK
（1.3MB・native エンジン .so 同梱）が組み上がることを検証**（Gradle 不使用）。実機 install/run は保留
（実機タスク）。lib 出力名を `liblegacy_brother.so` に変更し `System.loadLibrary("legacy_brother")` と整合。

### Java 構成（`android/src/jp/legacybrother/shell/`）

- **`NativeEngine`**（package-private）: 11 static native 宣言＋`System.loadLibrary("legacy_brother")`。
  呼び手を EngineThread に限定して単一スレッド契約を機械的に守る。文字列は生 UTF-8 `byte[]`。
- **`EngineThread`**: エンジン専用 HandlerThread＝NativeEngine の唯一の呼び手。Session ハンドル・
  フルページ Bitmap(ARGB_8888・`setHasAlpha(false)`)・direct ByteBuffer・SurfaceHolder・scrollY を
  engine thread 上でのみ保持。navigate/rerender→`framePixels`→Bitmap 更新→`lockCanvas`(null ガード)→
  `drawBitmap(0,-scrollY)`→unlock。scroll は `scrollBy(dy)`＋再 blit のみ（scrollY の唯一の所有者＝
  engine thread。UI と二重管理しない）。`hitLink(viewX,viewY)` は engine 側で scrollY を足してページ座標へ。
  `detachSurface()` は `runSync`（CountDownLatch）で in-flight blit を待ってから holder をクリア（握手）。
  結果は mainHandler 経由で Listener へ。
- **`BrowserApp`**（Application）: engine thread・Session・**戻るスタック**を Application スコープで保持
  （回転で破棄されない）。`/system/fonts/` の CJK フォント候補を探索して `createSession` に一度渡す。
  戻る＝「新規ナビゲーション直前に現在 URL を push、BACK は pop へ push しない navigate」（off-by-one 回避・
  roadmap/02:206-211。**戻る＝再フェッチは Android の確定契約**——増分5 で「決定＋backlog」により畳み済み・根拠は §増分5）。
- **`BrowserActivity`**: 単一 Activity・プログラム的 UI（EditText＋Go＋SurfaceView・res 無し）。
  GestureDetector（onScroll→`scrollBy`・onSingleTapUp→`hitLink`）。SurfaceHolder.Callback で
  surfaceChanged 時 `cssWidth=round(width/density)`・`scale=density`（roadmap/02:152）→ 初回 navigate/
  以降 rerender。surfaceDestroyed→`detachSurface`。onBackPressed→戻るスタック。onNavigated で
  アドレスバー・タイトル更新。

### AndroidManifest / APK 条件（roadmap/02:213-216）

`minSdkVersion 19`・`targetSdkVersion 19`・`INTERNET`・`largeHeap="true"`・`extractNativeLibs="true"`
（minSdk<23 は非抽出型 .so を読めない）・`BrowserApp`/`BrowserActivity`（LAUNCHER）。abiFilter=armeabi-v7a
（.so を lib/armeabi-v7a/ に格納）・**v1(JAR) 署名有効**（minSdk<24 必須・apksigner）。

### hand-roll ビルド（`android/build_apk.sh`・Gradle 不使用）

ツールチェーンは [[android-build-toolchain]] memory 準拠。手順: ①cargo で liblegacy_brother.so
（armv7/API19）②`javac --release 8`（android.jar は classpath・lambda は d8 が desugar）③`jar`→
`d8 --min-api 19`（build-tools 35.0.0＝34.0.0 の d8 は匿名クラスで NPE の既知バグ）④`aapt2 link`
（res 無し・manifest のみ）⑤classes.dex と .so を APK へ zip 格納（.so は `-0` 無圧縮）⑥`zipalign 4`
⑦keytool で debug keystore 生成⑧`apksigner`（v1/v2/v3）。生成物は `.gitignore`。

### 検証記録

1. **APK ビルド成功**（`bash android/build_apk.sh`）: javac 警告のみ（`-source 8` obsolete・onBackPressed
   deprecation）でエラーゼロ→署名済み `legacy_brother.apk`（約 1.3MB）。
2. **`aapt dump badging`**: package=`jp.legacybrother.shell`・`sdkVersion:'19'`・`targetSdkVersion:'19'`・
   `uses-permission INTERNET`・`launchable-activity BrowserActivity`。
3. **APK 内容**: `classes.dex`（18.9KB）・`lib/armeabi-v7a/liblegacy_brother.so`（1.27MB）・
   `AndroidManifest.xml`・`META-INF/*.SF/.RSA`（v1 署名）。
4. **`apksigner verify`**: **v1(JAR)=true**（minSdk<24 必須）・v2=true・v3=true。
5. **ワークスペース無傷**: lib 名変更後も `cargo test -p hal-android`=21 件緑・Java_ 全 11 本エクスポート維持。

### 独立レビュー（reviewer サブエージェント・NEEDS_DISCUSSION→回収）

コミット b533981 を独立レビュー。**JNI 契約一致・単一 engine thread 契約・戻るスタックの off-by-one・
APK ビルド手順**はいずれも CONFIRMED 健全。Major 1・Minor 6 を全件回収:

- **【Major・CONFIRMED】detachSurface の同期握手が in-flight navigate の裏で UI をブロック（ANR）** →
  engine thread は単一 FIFO でブロッキング navigate（最大 15s）も実行するため、`surfaceDestroyed` の
  `latch.await()` が navigate 完了まで UI を待たせ得た。→ **握手を task キューから外し `surfaceLock`＋
  `surfaceValid` フラグで surface アクセスのみをガード**（blit も同ロック下で lockCanvas）。surfaceDestroyed は
  in-flight blit（短時間）だけ待ち、navigate を巻き込まない。以後の blit は surfaceValid=false でスキップ。
  `runSync`/CountDownLatch は撤去。
- **【Minor・CONFIRMED】create 失敗（handle=0）で白画面のまま**（コメントの「Activity がエラー表示」未実装）→
  `notifyEngineUnavailable` で listener にエラー通知（タイトルに「エンジン初期化に失敗しました」）。
- **【Minor・CONFIRMED】未使用 `MAX_PAGE_HEIGHT_PX`/`isReady`** → 削除。
- **【Minor・CONFIRMED】onNavigated が truncated/contentHeight を握り潰し**→ contentHeight を Listener から
  削除、truncated 時はタイトルに「（一部のみ表示）」を付与。
- **【Minor・PLAUSIBLE】async currentUrl × sync push の二重ナビゲーション**（連続 Go/surfaceChanged 再入で
  重複 push・二重初回ロード）→ `navInFlight` フラグ（発行〜onNavigated）で二重発行を抑止。onBackPressed は
  navInFlight 中は back スタックを消費せず無視。
- **【Minor・PLAUSIBLE】listener を破棄時に未クリア** → `onDestroy` で `clearListenerIf(this)`。
- **【Minor・PLAUSIBLE】runSync の無タイムアウト await** → Major 回収で runSync 撤去に伴い解消。

回収後: APK 再ビルド成功・`apksigner verify` v1=true・minSdk19/INTERNET/dex+.so 健全・
`cargo test -p hal-android` 21 件緑。

### 残（増分4 の範囲外）

- **実機での install/起動/描画・logcat・回転・戻る・リンクタップの動作確認**は人間・実機タスク
  （KYV43/4.4・roadmap/02 §検証計画）。本セッションは APK が組み上がるまで。

## 増分5 — 戻る Document キャッシュ契約差の畳み込み（候補a-①）（2026-07-18・決定/文書）

### 決定

戻る時の Document 保持に関する **shell-host と hal-android の契約差を、根拠付きの明示的決定で畳んだ**
（コード変更なし・設計判断＋文書更新の増分）。

- **shell-host**: history に全 Document（DOM+sheets+images）を保持し、back/forward は再フェッチせず
  キャッシュ Document を再 render（`crates/shell-host/src/main.rs` の `Vec<Entry{doc}>`）。desktop の
  潤沢な RAM が前提。
- **hal-android（確定）**: **戻る＝再フェッチ**（Java 側 back スタックは URL のみ保持）。理由＝レガシー
  Android 4.x はフルページ Bitmap だけで Java heap 23〜34MiB（roadmap/02 §ライフサイクル試算・`largeHeap`
  必須）を消費し、back スタック全体の Document を RAM に抱えると OOM に至る。**対象デバイスのメモリ制約
  ゆえ両シェルは意図的に分岐する**（OS 依存の shell 層の正当な差＝鉄律に反しない）。

### 畳み方（「同一化」ではなく「決定＋backlog」）

roadmap/02 の設計が許容した二択（「Android にも Document キャッシュを入れる」or「backlog 起票で明文化」）の
うち**後者を選択**。根拠: ①メモリ制約 ②再フェッチのコストは fetchmin（HTTP キャッシュ層）の hal-android
配線（architecture/02 §5 残）で**キャッシュヒット化**して縮む＝Document を RAM に抱えずに back を軽くする正筋。
境界付き Document キャッシュ（last-N／メモリ上限付き）は HTTP キャッシュ後もなお遅い場合の backlog。

### 反映

- `roadmap/02` §Java shell 層 戻る節を「確定契約＋メモリ根拠＋fetchmin で緩和＋境界付きキャッシュは backlog」に更新。
- `roadmap/04_backlog.md` に「戻るの境界付き Document キャッシュ（Android）」を起票（昇格先＝architecture/02 §Android 実装）。
- architecture 昇格時に architecture/02 へ「意図的差」として記録する（実機後・本セッション範囲外）。
  併せて architecture/01 の「戻る/進むで再フェッチしない」を「Document を保持するシェルでは」へスコープ限定済み。

### 独立レビュー（reviewer サブエージェント・APPROVE→回収）

決定コミット 4a81e48 を独立レビュー。**決定の芯（メモリ予算差ゆえ shell 層のみで意図的分岐・engine=core は
不分岐）は鉄律と整合＝APPROVE**（Blocker 0・Major 2・Minor 4＝いずれも根拠精度/文書 drift の指摘で決定は覆さず）。
全件回収:

- **【Major①・PLAUSIBLE】メモリ根拠が baseline を引いていた** → Bitmap 23〜34MiB は「常に 1 枚ぶん・back 深さ
  非依存の baseline（ヘッドルームの狭さ）」と役割を明記し、back で線形増加するのは Document の DOM+sheets+
  **デコード済み画像（RgbaImage）**であることを追記。
- **【Major②・CONFIRMED】fetchmin 緩和がキャッシュ不可ページで効かない点が未記載** → `no-store`/`Vary:Cookie`/
  POST/redirect は fetchmin 配線後も back でフルネットワーク再フェッチが残る（モダンサイトは no-store 常用）ことを追記。
- **【Minor①・CONFIRMED】implement/18 内 drift** → 増分4 残節の「増分5 で畳む（＝解消）」を「確定契約・畳み済み」へ更新。
- **【Minor②】fetchmin はネットワークのみ縮める** → 再パース/再レイアウト/再デコードの CPU コストは残ることを明記。
- **【Minor③】状態行の先走り/スコープ混入** → roadmap/02 状態行を「増分1〜4=実装/検証/レビュー・増分5=決定/文書
  （レビュー別途）」に精密化し `.so`(1.27MB)と APK(1.3MB)を区別。
- **【Minor④】architecture/01 の near-universal 記述** → 「Document を保持するシェルでは再フェッチしない」へスコープ限定。
- 補足（POST back 意味論差）→ backlog 行に「POST 対応時の再訪意味論差（desktop=結果再表示／Android=GET 再フェッチ）」を追記。

## まとめ（増分1〜5・hal-android のセッション到達点）

crate 骨格＋ログ機構（1）→ AndroidNet(hal::Net)（2）→ JNI 境界 NativeEngine 11 メソッド（3）→
Java シェル層＋署名済み APK ビルド（4）→ 戻るキャッシュ契約差の畳み込み（5）。**インストール可能な APK
（1.3MB・完全なエンジン＋net 同梱）が armv7/API19 で組み上がるまで到達**。各増分は独立レビュー→回収済み。
core 9 crate・hal trait は無改変（唯一の計装＝no_std log facade）＝**移植性の鉄律を実証**。
残＝**実機スモーク**（人間・実機）＋ fetchmin の hal-android 配線（architecture/02 §5 残）＋ architecture 昇格 ratify。
