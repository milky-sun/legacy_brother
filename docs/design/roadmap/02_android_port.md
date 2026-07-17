# Android 4 移植 [2026-7-17-android-port]

> 状態: 設1 理論議論中 · 最終更新: 2026-07-17 · SoT: このdoc
> **昇格予約**: 設計確定・実装・検証済で [`architecture/02 §Android 実装`](../architecture/02_hal_contract.md) へ吸収し、本 doc を撤去。
> **確定事項**: 実装層は **Java(Android SDK)+JNI**（C/NDK は却下——[`却下案`](../却下案.md)）。エンジン層・HAL trait は無改変で載せる（鉄律の検証）。

## 確定している方針 [2026-7-16-android-port]

- 構成: `hal-android`（JNI cdylib・no_std core を含む）＋ Java の shell アプリ。
- **Net: system TLS（`HttpsURLConnection`）は不採用**（2026-07-16 修正）。Android 7.1.1 以前は ISRG Root X1 を信頼ストアに持たず Let's Encrypt 系サイトの証明書検証が全滅、かつ 4.x は TLS 1.2 が既定無効で、OS の暗号スタックでは現代 Web に届かない。**rustls（0.23 で no_std 対応・unbuffered API）＋ CA ストア（webpki-roots）をネイティブ層に同梱**し、OS から独立する。
- Storage=アプリ内部ストレージ / FontProvider=**システムフォント読込**（`/system/fonts/` の CJK フォールバック。DroidSansFallback 等）第一候補・asset 同梱は fallback（APK サイズ＝レガシー機のストレージ配慮）。注意: DroidSansFallback は Han 統合により**中国語寄りの字形**になり得る（日本語字形の DroidSansJapanese.ttf は一部機種のみ）——実機での字形・カバレッジ確認を検証項目に含める。
- shell 層: `SurfaceView` へ RGBA を blit、タッチ入力を JNI 経由でナビゲーションへ変換。
- 将来の動画は `MediaPlayer`＋Surface 合成（[`03_video.md`](03_video.md)）。

## 実測済み（旧 Blocker・2026-07-17 計測） [2026-7-17-android-port]

計測の実施記録・生データ・再現手順は [`implement/10`](../../implement/10_android_blocker_probe.md)（ビルドチェーン・暗号 provider）と [`implement/12`](../../implement/12_android_net_probe.md)（socket 経路・rustls no_std 統合）。

- **ビルドチェーン: go**。Rust 1.95 stable＋**NDK r25**（API19 対応の最終世代。r26 以降は非対応）の API19 clang で、no_std cdylib の `.so` 生成に成功。未解決シンボルは API19 の bionic に全て存在（スタブ照合・未解決ゼロ）。エンジン 9 クレートも armv7 で**無改変**ビルド。実機（Android 7.1.2・ARM32 互換モード）で dlopen・HTML パース実行まで確認。**残**: 4.x 実 OS での dlopen 実証（実機確保待ち）。
  - 設計に効く教訓: ①DT_NEEDED の明示（`--no-as-needed -lc -ldl`。Android 7+ の namespace 制約で必須）②unwind スタブ（`rust_eh_personality`/`_Unwind_Resume`）の供給 ③アロケータは bionic `memalign`/`free` 委譲で動作確認済み。
- **暗号 provider: go（両者ビルド可）**。**ring 0.17** は API19 クロスビルド成功＋**実機で SHA-256 が期待値一致**。aws-lc-rs もSDK 同梱 cmake＋NDK toolchain file でビルド成功。no_std（rustls no_std 統合）前提なら ring が本命。**注意**: ring は `getauxval`（API18＝Android 4.3 以降）を要求——**4.0〜4.2 対応まで下げる場合は追加調査**。
- **socket 経路: go（libc 直叩き採用・2026-07-17 実測）**。dlopen された no_std `.so` から libc `socket/connect/send/recv` 直叩きで TCP 通信成立（実施記録＝[`implement/12`](../../implement/12_android_net_probe.md)）。**ネイティブ層 libc socket を正式採用**とし、Java `Socket` 経由の JNI 案は捨てる（アプリ実行時は manifest の `INTERNET` permission が前提）。**残**: DNS 解決（`getaddrinfo`）の実行実測——実機が Wi-Fi 不能で計測不可（シンボル解決は静的担保済み）。
- **rustls no_std 統合: go（2026-07-17 実測）**。rustls 0.23 no_std（unbuffered API）＋ring＋webpki-roots＋**libc `time()` を包む自前 TimeProvider** の統合形が armv7/API19 ビルドを通り、**実機で letsencrypt.org と本物の証明書チェーン検証込みハンドシェイク成立**（HTTPS GET で平文 91KB 受信）。反証テスト（検証名不一致→ `InvalidCertificate` で拒否）で検証が有効なことも確認。ring の乱数は `syscall`＋`/dev/urandom` fallback で構成され **API28 の `getrandom` シンボル非依存**（旧 OS で自足）。unbuffered 状態機械の駆動パターン・`.so` 実測サイズ（903KB）は implement/12 参照。

## 未設計（Blocker 候補） [2026-7-17-android-port]

- **no_std HTTP クライアント層**: ureq は std 依存で hal-android に載らない。ステータス行・ヘッダ・チャンク転送・gzip・リダイレクト追従を自作するか、no_std で使える委譲先を調査する。
- **DNS 解決**: `getaddrinfo`（ネイティブ層）か Java `InetAddress`（JNI）か。socket 経路は libc 直叩きで確定（上の実測節）したため getaddrinfo が第一候補だが、**実行実測が未了**（Wi-Fi 可能な実機/エミュレータ確保待ち。4.x では resolv 経路が propertyベースに変わる点も要確認）。
- **rustls TimeProvider の HAL 配線**: 時刻源そのもの（libc `time()`）は実測 go（上の実測節）。HAL Clock trait とどう共有するかの配線設計のみ残る。
- JNI 境界の型設計（バイト列・エラーの受け渡し・スレッドモデル）。
- 実機テスト手段（Android 4.x エミュレータ or 実機の確保）。

## 参考文献

- Rust の Android ターゲットと最小 API: <https://doc.rust-lang.org/rustc/platform-support/android.html>
- Android NDK と JNI: <https://developer.android.com/ndk/guides>
- Let's Encrypt 証明書の互換性（Android 7.1.1 以前は ISRG Root X1 不在）: <https://letsencrypt.org/docs/certificate-compatibility/>
- Let's Encrypt の旧 Android 互換延命の経緯（既に終了）: <https://letsencrypt.org/2020/12/21/extending-android-compatibility>
- rustls 0.23 リリース（no_std 対応）: <https://github.com/rustls/rustls/releases/tag/v/0.23.0>
