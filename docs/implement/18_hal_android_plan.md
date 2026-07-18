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
