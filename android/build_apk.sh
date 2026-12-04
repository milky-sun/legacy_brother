#!/usr/bin/env bash
# legacy_brother デモ APK の hand-roll ビルド（Gradle 不使用）。
#
# ツールチェーン所在は memory/android-build-toolchain.md（NDK r25・JBR javac・SDK build-tools）。
# 実機 install/run は保留（実機タスク）。本スクリプトは APK が組み上がる（コンパイル→dex→パッケージ
# →署名→検証）ことまでを確認する。
#
# 前提: この端末の SDK/JBR/NDK パス。別環境では環境変数で上書き可（下の : "${VAR:=...}"）。
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
REPO="$(cd "$HERE/.." && pwd)"

: "${ANDROID_SDK:=$HOME/Library/Android/sdk}"
: "${JBR_HOME:=/Applications/Android Studio.app/Contents/jbr/Contents/Home}"
# build-tools 34.0.0 の d8 は匿名クラスで NPE を出す既知バグがあるため 35.0.0 を使う。
: "${BUILD_TOOLS:=$ANDROID_SDK/build-tools/35.0.0}"
# android.jar は API 面のコンパイル用（minSdk/targetSdk=19 は下で別に固定）。android-34 は
# 2026-12-04 時点の SDK から消えていた（在るのは 23/33/35/37）ので 35 を既定にする。
: "${ANDROID_JAR:=$ANDROID_SDK/platforms/android-35/android.jar}"
: "${MIN_SDK:=19}"
: "${TARGET_SDK:=19}"

# d8/apksigner は `java` を呼ぶラッパ。この端末の /usr/bin/java はスタブなので JBR を通す。
export JAVA_HOME="$JBR_HOME"
export PATH="$JBR_HOME/bin:$PATH"

JAVAC="$JBR_HOME/bin/javac"
JAR="$JBR_HOME/bin/jar"
KEYTOOL="$JBR_HOME/bin/keytool"
AAPT2="$BUILD_TOOLS/aapt2"
D8="$BUILD_TOOLS/d8"
ZIPALIGN="$BUILD_TOOLS/zipalign"
APKSIGNER="$BUILD_TOOLS/apksigner"

OUT="$HERE/build"
rm -rf "$OUT"
mkdir -p "$OUT/classes" "$OUT/dex" "$OUT/lib/armeabi-v7a"

echo "==> 1) native ライブラリ（liblegacy_brother.so）を armv7/API19 でビルド"
( cd "$REPO" && PATH="$HOME/.cargo/bin:$PATH" \
    cargo build -p hal-android --release --target armv7-linux-androideabi )
cp "$REPO/target/armv7-linux-androideabi/release/liblegacy_brother.so" \
   "$OUT/lib/armeabi-v7a/liblegacy_brother.so"

echo "==> 2) Java をコンパイル（javac --release 8・android.jar は classpath）"
# --release 8 で java.* は JDK の SE8 API（LambdaMetafactory を含む）から解決し、android.* は
# classpath の android.jar から解決する。lambda の invokedynamic は d8 が min-api 19 向けに desugar する
# （android.jar を bootclasspath にすると LambdaMetafactory 不在で lambda がコンパイル不可になるため）。
"$JAVAC" --release 8 -classpath "$ANDROID_JAR" \
    -d "$OUT/classes" \
    $(find "$HERE/src" -name '*.java')

echo "==> 3) dex 化（classes を jar 化して d8・min-api ${MIN_SDK}）"
# d8 には jar 入力を渡す（個別 .class 渡しは一部 build-tools で NPE を誘発するため）。
"$JAR" cf "$OUT/classes.jar" -C "$OUT/classes" .
"$D8" --min-api "$MIN_SDK" --lib "$ANDROID_JAR" --output "$OUT/dex" "$OUT/classes.jar"

echo "==> 4) リソース/マニフェストを link（aapt2・res 無し）"
"$AAPT2" link -o "$OUT/base.apk" -I "$ANDROID_JAR" \
    --manifest "$HERE/AndroidManifest.xml" \
    --min-sdk-version "$MIN_SDK" --target-sdk-version "$TARGET_SDK"

echo "==> 5) classes.dex と .so を APK へ格納"
cp "$OUT/base.apk" "$OUT/unsigned.apk"
( cd "$OUT/dex" && zip -q "$OUT/unsigned.apk" classes.dex )
( cd "$OUT" && zip -q -0 "$OUT/unsigned.apk" lib/armeabi-v7a/liblegacy_brother.so )

echo "==> 6) zipalign"
"$ZIPALIGN" -f 4 "$OUT/unsigned.apk" "$OUT/aligned.apk"

echo "==> 7) debug keystore（無ければ生成）"
KS="$HERE/debug.keystore"
if [ ! -f "$KS" ]; then
    "$KEYTOOL" -genkeypair -keystore "$KS" -storepass android -keypass android \
        -alias androiddebugkey -keyalg RSA -keysize 2048 -validity 10000 \
        -dname "CN=Android Debug,O=Android,C=US"
fi

echo "==> 8) 署名（v1 必須=minSdk<24・v2 も付与）"
"$APKSIGNER" sign --ks "$KS" --ks-pass pass:android \
    --v1-signing-enabled true --v2-signing-enabled true \
    --min-sdk-version "$MIN_SDK" \
    --out "$HERE/legacy_brother.apk" "$OUT/aligned.apk"

echo "==> 完了: $HERE/legacy_brother.apk"
