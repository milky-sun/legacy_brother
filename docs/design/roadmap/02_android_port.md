# Android 4 移植 [2026-7-16-android-port]

> 状態: 設1 理論議論中 · 最終更新: 2026-07-16 · SoT: このdoc
> **昇格予約**: 設計確定・実装・検証済で [`architecture/02 §Android 実装`](../architecture/02_hal_contract.md) へ吸収し、本 doc を撤去。
> **確定事項**: 実装層は **Java(Android SDK)+JNI**（C/NDK は却下——[`却下案`](../却下案.md)）。エンジン層・HAL trait は無改変で載せる（鉄律の検証）。

## 確定している方針 [2026-7-16-android-port]

- 構成: `hal-android`（JNI cdylib・no_std core を含む）＋ Java の shell アプリ。
- HAL の委譲先: Net=`HttpsURLConnection`（system TLS・CA ストア込み）/ Storage=アプリ内部ストレージ / FontProvider=asset フォント（CJK 込み）。
- shell 層: `SurfaceView` へ RGBA を blit、タッチ入力を JNI 経由でナビゲーションへ変換。
- 将来の動画は `MediaPlayer`＋Surface 合成（[`03_video.md`](03_video.md)）。

## 未設計（Blocker 候補） [2026-7-16-android-port]

- **ビルドチェーン**: API 19 で動く `.so` を現行 Rust で作る経路の実証。no_std cdylib は std の API 21 制約を回避できる見込みだが、リンクする libc/リンカフラグ・古い NDK ヘッダとの整合は**実測が要る**（「go/no-go は理屈で・build 規模は実測で」——最小の hello-JNI cdylib を実機/エミュレータで動かす計測を設計確定前に行う）。
- JNI 境界の型設計（バイト列・エラーの受け渡し・スレッドモデル）。
- 実機テスト手段（Android 4.x エミュレータ or 実機の確保）。

## 参考文献

- Rust の Android ターゲットと最小 API: <https://doc.rust-lang.org/rustc/platform-support/android.html>
- Android NDK と JNI: <https://developer.android.com/ndk/guides>
