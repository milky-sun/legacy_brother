# Android 4 移植 [2026-7-16-android-port]

> 状態: 設1 理論議論中 · 最終更新: 2026-07-16 · SoT: このdoc
> **昇格予約**: 設計確定・実装・検証済で [`architecture/02 §Android 実装`](../architecture/02_hal_contract.md) へ吸収し、本 doc を撤去。
> **確定事項**: 実装層は **Java(Android SDK)+JNI**（C/NDK は却下——[`却下案`](../却下案.md)）。エンジン層・HAL trait は無改変で載せる（鉄律の検証）。

## 確定している方針 [2026-7-16-android-port]

- 構成: `hal-android`（JNI cdylib・no_std core を含む）＋ Java の shell アプリ。
- **Net: system TLS（`HttpsURLConnection`）は不採用**（2026-07-16 修正）。Android 7.1.1 以前は ISRG Root X1 を信頼ストアに持たず Let's Encrypt 系サイトの証明書検証が全滅、かつ 4.x は TLS 1.2 が既定無効で、OS の暗号スタックでは現代 Web に届かない。**rustls（0.23 で no_std 対応・unbuffered API）＋ CA ストア（webpki-roots）をネイティブ層に同梱**し、OS から独立する。
- Storage=アプリ内部ストレージ / FontProvider=**システムフォント読込**（`/system/fonts/` の CJK フォールバック。DroidSansFallback 等）第一候補・asset 同梱は fallback（APK サイズ＝レガシー機のストレージ配慮）。注意: DroidSansFallback は Han 統合により**中国語寄りの字形**になり得る（日本語字形の DroidSansJapanese.ttf は一部機種のみ）——実機での字形・カバレッジ確認を検証項目に含める。
- shell 層: `SurfaceView` へ RGBA を blit、タッチ入力を JNI 経由でナビゲーションへ変換。
- 将来の動画は `MediaPlayer`＋Surface 合成（[`03_video.md`](03_video.md)）。

## 未設計（Blocker 候補） [2026-7-16-android-port]

- **ビルドチェーン**: API 19 で動く `.so` を現行 Rust で作る経路の実証。no_std cdylib は std の API 21 制約を回避できる見込みだが、リンクする libc/リンカフラグ・古い NDK ヘッダとの整合は**実測が要る**（「go/no-go は理屈で・build 規模は実測で」——最小の hello-JNI cdylib を実機/エミュレータで動かす計測を設計確定前に行う）。
- **socket 経路**: rustls に生バイトを流す TCP の実装先——libc socket 直叩き（ネイティブ層）か Java `Socket` 経由（JNI）か。DNS 解決（getaddrinfo か Java `InetAddress` か）も同時に決める。
- **暗号 provider の選定**: rustls の既定 provider aws-lc-rs は C（cmake 必須）、代替の ring も C＋asm を含む。**armv7/API19 クロスビルドの最大リスク**であり、hello-JNI 実証と同時に provider のビルド実証を行う（純 Rust provider は実験段階）。
- **rustls TimeProvider**: no_std では証明書検証の時刻源を自前供給する必要がある——HAL Clock との配線を設計する。
- **no_std HTTP クライアント層**: ureq は std 依存で hal-android に載らない。ステータス行・ヘッダ・チャンク転送・gzip・リダイレクト追従を自作するか、no_std で使える委譲先を調査する。
- rustls no_std（unbuffered API）と hal-android の統合形。
- JNI 境界の型設計（バイト列・エラーの受け渡し・スレッドモデル）。
- 実機テスト手段（Android 4.x エミュレータ or 実機の確保）。

## 参考文献

- Rust の Android ターゲットと最小 API: <https://doc.rust-lang.org/rustc/platform-support/android.html>
- Android NDK と JNI: <https://developer.android.com/ndk/guides>
- Let's Encrypt 証明書の互換性（Android 7.1.1 以前は ISRG Root X1 不在）: <https://letsencrypt.org/docs/certificate-compatibility/>
- Let's Encrypt の旧 Android 互換延命の経緯（既に終了）: <https://letsencrypt.org/2020/12/21/extending-android-compatibility>
- rustls 0.23 リリース（no_std 対応）: <https://github.com/rustls/rustls/releases/tag/v/0.23.0>
