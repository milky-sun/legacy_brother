---
name: android-build-toolchain
description: この端末で Android の .so/APK をビルドする際のツールチェーン所在（JBR・build-tools・NDK・Gradle 無し）
metadata: 
  node_type: memory
  type: reference
  originSessionId: d286a8d7-171e-4a06-bb55-22ca9e5a5dd4
  modified: 2026-12-12
---

この端末（darwin）で Android 側をビルドするための道具の所在と、実機（KYV43）での確かめ方。

- **NDK r25**（API19 対応最終世代）: `~/Library/Android/sdk/ndk/25.2.9519653/`。armv7 リンカ/CC=
  `toolchains/llvm/prebuilt/darwin-x86_64/bin/armv7a-linux-androideabi19-clang`、AR=同 `llvm-ar`、
  検査=同 `llvm-nm`/`llvm-readelf`。rust target=`armv7-linux-androideabi`（導入済み）。
  ルート `.cargo/config.toml` に linker＋rustflags(panic=abort/DT_NEEDED/-llog)＋`[env]` の CC_/AR_ を設定済み。
- **JDK は Android Studio 同梱 JBR のみ**（`/usr/bin/javac` はスタブで実行不可＝"Unable to locate a Java Runtime"）:
  `/Applications/Android Studio.app/Contents/jbr/Contents/Home/bin/`（javac/java/keytool・OpenJDK 21）。
  minSdk19 向けは `javac --release 8` でコンパイルする。
- **SDK build-tools**（`~/Library/Android/sdk/build-tools/34.0.0/` 等）: `aapt2`/`aapt`/`d8`/`apksigner`/
  `zipalign` 在庫。**platforms** に `android.jar`（compileSdk 用。2026-12-04 時点で在るのは 23/33/35/37・**34 は消えた**ので `build_apk.sh` の既定を 35 にした）。
- **Gradle は未インストール**（`which gradle`=無）。APK は **hand-roll**（javac→d8→aapt2 link→zip に .so/dex 同梱
  →zipalign→apksigner・debug keystore は keytool 生成）で組む。`adb` も PATH 外（`platform-tools/adb` は在る）。

cargo は PATH 外→`export PATH="$HOME/.cargo/bin:$PATH"`。関連: implement/18。

## 実機テストの型（2026-07-21・実機接続後に確立）

- 実機＝**KYV43（京セラ・au）/ Android 7.1.2・API25・arm64-v8a**。abilist に `armeabi-v7a` 有り＝
  我々の armv7/minSdk19 APK はそのまま install/run 可（32bit 互換）。パッケージ=`jp.legacybrother.shell`・
  Activity=`.BrowserActivity`。
- ビルド→配布→検証: `android/build_apk.sh` で `.so`＋Java を再ビルド（現行エンジン込み）→
  `$ADB install -r android/legacy_brother.apk`→`$ADB shell am start -n jp.legacybrother.shell/.BrowserActivity`。
- **画面確認**: `$ADB shell screencap -p /sdcard/x.png`→`$ADB pull` で PNG を取得し Read で視認
  （**ホストの screencapture 権限問題とは無関係・端末側で撮れる**＝実機の視覚検証が自律で回る）。
  ⚠️**縮小した画像の座標を読み違えない**: `sips -Z 540` は 1080×1920 を 304×540 に縮める（倍率 1/3.56）。
  2 倍で読むとタップがずれ、「リンクが効かない」と誤報する（2026-12-12 に実際に起きた）。縮めるなら
  `sips -z 960 540`（ちょうど半分）にし、サブエージェントには倍率を明記して渡す。
- **オフライン描画検証**: `$ADB reverse tcp:8091 tcp:8091`＋ホストで `python3 -m http.server 8091`（`tests/` で起動）。
  端末から `http://127.0.0.1:8091/<fixture>` へ（数値 IP は DNS 不要で AndroidNet が通す）。Wi-Fi on なら実サイトも可。
- **UI 駆動**: `$ADB shell input tap X Y`（URL バー focus・GO=右上・リンク）／`input text '<url>'`／
  `input keyevent 123`(MOVE_END)・`67`(DEL)・`4`(BACK=キーボード隠す/履歴戻る)。座標は screencap の px と一致（1080×1920）。
- ログ: `$ADB logcat -c`→操作→`logcat -d | grep legacy_brother`（`AndroidNet::fetch`・`navigate`・JNI create が出る）。

## API19 エミュレータは本ホスト（Apple Silicon）では起動不可（2026-07-21 確認）

target 下限 Android 4.4/API19 の**エミュレータ検証は、この端末（Apple M2・arm64）では不可能**。理由:
- emulator 36.4（QEMU2/gfxstream）は **32bit ARM ゲスト非対応**（`CPU Architecture 'arm' is not supported ... classic engine is deprecated`）→ `system-images;android-19;...;armeabi-v7a` 起動 FATAL。
- **aarch64 ホストは x86 ゲスト非対応**（`x86 is not supported by the QEMU2 emulator on aarch64 host. System image must match the host architecture`）→ `...;android-19;...;x86` も FATAL。
- **arm64-v8a の API19 イメージは存在しない**（arm64 は API21 から）。∴ arm64 ホストに合致する API19 イメージが無い。
- 導入済みイメージ（armeabi-v7a/x86・各 ~200MB）は `~/Library/Android/sdk/system-images/android-19/` に残置（使えないので削除可）。sdkmanager/avdmanager は JBR 必須（`JAVA_HOME=Android Studio JBR`）。
- **API19 検証の現実的経路＝実機 Android 4.4 端末 or Intel Mac/Linux（x86）ホスト or クラウド device farm**。手元の実機は KYV43=Android 7.1.2/API25 のみ。
- ⚠️ **API19 機体の調達は不可が確定（user 2026-08-29）**: 「Android 4 は用意できなかった。手元の最低は Android 6（API23）」。∴ **API19 実機検証は恒久的に行えない**——下限の担保はビルド（API19 clang）＋bionic シンボル照合のみで、**実機検証は API25 が下限**（Android 6 機体が使える時は minSdk<23 の非抽出型 .so 境界の確認先として価値がある）。正典＝docs/design/roadmap/02 冒頭。

## 実機駆動は VIEW インテントで（2026-08-29・closure android-http-state 以降）

- **アドレスバーへの `input text` は不要になった**（日本語 IME 下の GO はリトライ前提だった）。
  APK に VIEW インテント filter＋`singleTop`/`onNewIntent` を入れたので:
  `$ADB shell am start -a android.intent.action.VIEW -d "<url>" jp.legacybrother.shell/.BrowserActivity`
  で任意 URL へ**確実に**遷移できる（起動中なら同一インスタンスへ）。連続ナビも同じコマンドで。
- **送出ヘッダまで実測したいとき**（cookie/egress のような目に見えない挙動）: `adb reverse` の先に
  **受信内容を本文へ echo する自作サーバ**を置く（`http.server` の静的配信では送出ヘッダが見えない）。
  受信 `Cookie:`・query を HTML に描けば **screencap でも** サーバログでも二重に確認できる。
  cross-site を作るには `127.0.0.1` と `localhost` を使い分ける（`fetchmin::policy` は IP を完全一致のみ
  same-site とするので、この 2 つは cross-site 扱い＝egress strip が発火する）。
- ⚠️ **ポート衝突**: この端末は 8000 番に別サービス（uvicorn）が常駐している。検証ポートは 8347/8348 等の
  空きを `lsof -nP -iTCP:<port> -sTCP:LISTEN` で確認してから使う。
- **状態の初期化**: `$ADB shell pm clear jp.legacybrother.shell`（`<filesDir>/state` ごと消える＝cookie/cache/
  policy をリセット）。`am force-stop` はプロセス kill のみ（永続は残る＝kill 跨ぎ永続の検証に使う）。
- `run-as` は使えない（APK に `android:debuggable` を付けていない＝**browser に debuggable は付けない**判断）。
  ∴ app private dir の中身を直接覗く検証は不可。代替は logcat（`AndroidStorage:`・`net ... disp=...
  egress_strip=N`）と、上記 echo サーバ。

## 接続まわりの落とし穴（2026-12-05・T-09 の実機確認で判明。詳細は Task-Archive の T-09）

- ネットワーク ADB: 2026-12-12 時点で KYV43 は Mac と同じ Wi-Fi にいて `adb connect 192.168.8.201:5555` で繋がる（user 2026-12-12。以前の `10.88.115.107` は時間切れだった）。DHCP なので変わりうる。
  - ⚠️ネットワーク ADB だと `adb reverse` が「more than one device/emulator」で通らない（`-s`・`-t` でも同じ）。端末から **Mac の LAN の IP**（2026-12-12 は `192.168.8.135`）へ直接繋ぐ。`tools/device_verify_server.py` は 0.0.0.0 で待つのでそのまま使える。
  - 繋がらないときは USB で行う。
- 端末に Wi-Fi が無いときは **gnirehtet**（`brew install gnirehtet`・ADB 経由の逆テザリング）で Mac のネットを共有。初回の VPN 許可は**指で**押す（adb の tap は効かない）。検証用サーバだけなら `adb reverse tcp:8099 tcp:8099` で足りる。
- 端末の APK と `android/debug.keystore` の署名が違うと `INSTALL_FAILED_UPDATE_INCOMPATIBLE`。uninstall すると端末内の state が消えるので **user に了承を取ってから**。
- 画面が 15 秒で消灯し、消灯中の tap は黙って落ちる→検証中は `screen_off_timeout` を延ばす。
- `adb shell input text` は日本語 IME（iWnn）が変換してしまう→ URL は VIEW インテント、about: ページは ≡ パネルから開く。
