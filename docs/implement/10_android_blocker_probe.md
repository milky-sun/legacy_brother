# Android blocker 実測（hello-JNI API19・暗号 provider） [2026-7-17-android-port]

> 状態: 実3 検証済 · 最終更新: 2026-07-17 · SoT: [`roadmap/02`](../design/roadmap/02_android_port.md)（本 doc は計測の実施記録）
> **目的**: [`roadmap/02`](../design/roadmap/02_android_port.md) の Blocker「ビルドチェーン」「暗号 provider」を**実測**で go/no-go 判定する（設計確定前の計測。「go/no-go は理屈で・build 規模は実測で」）。
> 探索目的の最小実装＝`実2a` 相当。結果は roadmap/02 の実測結果節へ正典化し、本 doc は手順と生データを保持する。

## 1. 計測項目

| # | 問い | 方法 | 判定 |
|---|---|---|---|
| P1 | 現行 Rust（1.95）で API19 向け armv7 `.so` を作れるか | NDK r25（API19 対応最終世代）の `armv7a-linux-androideabi19-clang` をリンカに、`#![no_std]` cdylib（hello-JNI）をビルド | `.so` 生成＋ELF 検査通過 |
| P2 | 生成 `.so` が API19 の bionic で解決できるか | `llvm-readelf --needed-libs --dyn-syms` で要求ライブラリ・未定義シンボルを列挙し、NDK r25 の android-19 スタブ libc.so/libdl.so に対して全て存在するか照合 | 未解決シンボル 0 |
| P3 | 暗号 provider が armv7/API19 でクロスビルドできるか | ring / aws-lc-rs を依存に持つ probe crate を同 toolchain でビルド（`CC_armv7_linux_androideabi` に API19 clang を指定） | ビルド成否と失敗理由 |
| P4 | エンジンクレート群が armv7-linux-androideabi でビルドできるか | 既存 core 群を `cargo build --target armv7-linux-androideabi` | 全クレート成功 |

**スコープ外（実機/エミュレータでの実行）**: この端末のエミュレータは Apple Silicon 用で armeabi-v7a（API19）システムイメージを起動できない見込み。実行実証は実機（Android 4.x 端末）待ちとし、P2 のシンボル監査を静的な代替とする。

## 2. 環境（この端末で判明した事実）

- NDK r27/r28 は導入済みだが **minSdkVersion 21 未満を落としており API19 に使えない** → NDK **r25.2.9519653**（API19 対応の最終世代）を追加導入。
- `sdkmanager` は Java が必要で、この端末に JRE は無い → **Android Studio 同梱 JBR** を `JAVA_HOME="/Applications/Android Studio.app/Contents/jbr/Contents/Home"` で指定すると動く（指定しないと exit 0 のまま何もしないので注意）。
- Rust target `armv7-linux-androideabi`（Tier 2）を rustup で追加。no_std cdylib のため std の「最小 API 21」制約は理屈上回避できる——それを P1/P2 で実証する。

## 3. probe の構成

- 置き場所: `experiments/hello-jni-api19/`（**main workspace の外**。`[workspace]` 空テーブルで独立させ、check.sh・Cargo.lock を汚さない）。
- `src/lib.rs`: `#![no_std]` cdylib。JNI 命名規約の `extern "C"` 関数（`Java_jp_legacybrother_hello_NativeLib_add`）と panic handler のみ。JNI ヘルパ crate は使わない（依存ゼロで純粋にビルドチェーンを測る）。
- `.cargo/config.toml`: `[target.armv7-linux-androideabi] linker = <NDK r25 の armv7a-linux-androideabi19-clang 絶対パス>`。
- `profile.release`: `panic = "abort"`（no_std で unwind 経路を作らない）。
- P3 は同ディレクトリに `crypto-probe/`（ring 依存・aws-lc-rs 依存を feature で切替）を置いて計測する。

## 4. 実施記録（2026-07-17・全項目クリア）

| # | 結果 | 詳細 |
|---|---|---|
| P1 | ✅ go | `libhello_jni_api19.so`（3.4KB・ELF32 ARM DYN）生成。Rust 1.95 stable＋NDK r25 の API19 clang でリンク成功 |
| P2 | ✅ go | 未解決シンボル＝`__cxa_atexit`/`__cxa_finalize` のみ→ API19 スタブ libc に存在。**エンジン同梱版**（P2b: html+dom＋bionic memalign 委譲アロケータ、39KB）も未解決 5 種すべて API19 libc に存在 |
| P3 | ✅ go | **ring 0.17.14**: `CC_armv7_linux_androideabi` に API19 clang 指定でクロスビルド成功（C/asm 込み 42s）。**aws-lc-rs 1.x（aws-lc-sys 0.42）**: SDK 同梱 cmake 3.22＋NDK toolchain file でビルド成功（30s）。両者 go |
| P4 | ✅ go | エンジン 9 クレート（dom/html/css/style/layout/paint/urlmin/hal/engine）が `--target armv7-linux-androideabi` で**無改変**ビルド成功 |

**実機実行（KYV43・Android 7.1.2・arm64-v8a 機の armeabi-v7a 互換モード）**:
dlopen ローダ（`experiments/loader/loader.c`・API19 clang ビルド）で 3 つの .so を実行し、
`add(20,22)=42`・`sum(0..10)=45`・**`parseCount()=9`（エンジンの HTML パースが実機で動作）**・
**`sha256 first4 = 0a0a6f63`（ring の SHA-256 がホスト計算の期待値と一致）** を確認。

### 判明した注意点（設計へ反映すべき事実）

1. **DT_NEEDED を明示すること**: lld の as-needed により NEEDED 空の .so が生成され、Android 7 以降の
   namespace 制約下で `cannot locate symbol "__cxa_finalize"` で dlopen 失敗。
   `rustflags = ["-C","link-arg=-Wl,--no-as-needed","-C","link-arg=-lc","-C","link-arg=-ldl"]` で解決
   （`experiments/*/.cargo/config.toml`）。旧 4.x リンカはグローバル解決のため影響しないが、新旧両対応の必須設定。
2. **unwind スタブが要る**: panic=abort でも precompiled core/alloc が `rust_eh_personality`・`_Unwind_Resume`
   への参照を残す（bionic に無い）。到達不能なスタブを `#[no_mangle]` で供給して解決（`experiments/engine-so-api19/src/lib.rs:rust_eh_personality`）。
3. **ring は `getauxval` を要求**（ARM CPU 機能検出）→ bionic では **API18（Android 4.3）以降**。
   API19 ターゲットは問題ないが、**4.0〜4.2（API14〜17）まで下げる場合は追加調査**が要る。
4. **本計測の限界**: 実機は Android 7.1.2 であり、**API19 実 OS での dlopen は未実施**（4.x 実機の確保が残項目）。
   API19 適合はシンボル監査（NDK r25 の android-19 スタブとの照合・未解決ゼロ）による静的担保。
5. 環境: NDK r26 以降は API19 サポートを削除済み→ **r25.2.9519653 が API19 対応の最終世代**。
   `sdkmanager` は `JAVA_HOME="/Applications/Android Studio.app/Contents/jbr/Contents/Home"` 指定で動く
   （JRE 不在時は exit 0 のまま何もしない罠）。

### probe 資産の場所

- `experiments/hello-jni-api19/` — 依存ゼロ no_std cdylib（P1/P2）
- `experiments/engine-so-api19/` — エンジン同梱 cdylib＋bionic アロケータ（P2b）
- `experiments/crypto-probe/` — ring / aws-lc-rs の rlib ビルド probe（P3・feature 切替）
- `experiments/crypto-so-api19/` — ring digest 同梱 cdylib（P3b・実機実行済）
- `experiments/loader/` — 実機 dlopen ローダ（C・API19 clang）
