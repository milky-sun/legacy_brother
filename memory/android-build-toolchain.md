---
name: android-build-toolchain
description: この端末で Android の .so/APK をビルドする際のツールチェーン所在（JBR・build-tools・NDK・Gradle 無し）
metadata: 
  node_type: memory
  type: reference
  originSessionId: d286a8d7-171e-4a06-bb55-22ca9e5a5dd4
---

この端末（darwin）で Android 側をビルドするための道具の所在。実機は保留だが**ビルド検証は可能**。

- **NDK r25**（API19 対応最終世代）: `~/Library/Android/sdk/ndk/25.2.9519653/`。armv7 リンカ/CC=
  `toolchains/llvm/prebuilt/darwin-x86_64/bin/armv7a-linux-androideabi19-clang`、AR=同 `llvm-ar`、
  検査=同 `llvm-nm`/`llvm-readelf`。rust target=`armv7-linux-androideabi`（導入済み）。
  ルート `.cargo/config.toml` に linker＋rustflags(panic=abort/DT_NEEDED/-llog)＋`[env]` の CC_/AR_ を設定済み。
- **JDK は Android Studio 同梱 JBR のみ**（`/usr/bin/javac` はスタブで実行不可＝"Unable to locate a Java Runtime"）:
  `/Applications/Android Studio.app/Contents/jbr/Contents/Home/bin/`（javac/java/keytool・OpenJDK 21）。
  minSdk19 向けは `javac --release 8` でコンパイルする。
- **SDK build-tools**（`~/Library/Android/sdk/build-tools/34.0.0/` 等）: `aapt2`/`aapt`/`d8`/`apksigner`/
  `zipalign` 在庫。**platforms** に `android.jar`（android-34 等・compileSdk 用）。
- **Gradle は未インストール**（`which gradle`=無）。APK は **hand-roll**（javac→d8→aapt2 link→zip に .so/dex 同梱
  →zipalign→apksigner・debug keystore は keytool 生成）で組む。`adb` も PATH 外（`platform-tools/adb` は在る）。

cargo は PATH 外→`export PATH="$HOME/.cargo/bin:$PATH"`。関連: [[MEMORY]] の handoff・implement/18。
