# Android 4 移植 [2026-7-17-android-port]

> 状態: 設2 設計議論中 · 最終更新: 2026-07-17 · SoT: このdoc
> **昇格予約**: 設計確定・実装・検証済で [`architecture/02 §Android 実装`](../architecture/02_hal_contract.md) へ吸収し、本 doc を撤去。
> **確定事項**: 実装層は **Java(Android SDK)+JNI**（C/NDK は却下——[`却下案`](../却下案.md)）。エンジン層・HAL trait は無改変で載せる（鉄律の検証）。
> **対象 OS 下限＝Android 4.4+（API19）に確定**（user ratify 2026-07-17）: NDK r25 の下限が API19 であり、全実測（リンク・シンボル監査・実機）がこの前提。4.0〜4.3 は対象外（ring の getauxval 制約調査も不要になった）。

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

## no_std HTTP クライアント層（設計） [2026-7-17-android-port]

> ureq は std 依存で hal-android に載らないため、**新 core crate `httpmin`**（no_std＋alloc の純粋計算）として
> HTTP/1.1 クライアント実務を実装する。危険・巨大なパーツは vetted no_std crate へ委譲し
> （httparse＝応答ヘッダ/チャンクサイズの parse、miniz_oxide＝gzip 伸長）、
> 自作は「組み立てとステート」（リクエスト直列化・body framing 制御・リダイレクト追従）に限定する。
> 委譲候補は armv7/API19 no_std でビルド・実機動作を**実測済み**（[`implement/12`](../../implement/12_android_net_probe.md) N4）。
> **実装済み**（`crates/httpmin`・単体 26 件・実機 E2E＝implement/12 N5 で letsencrypt.org を CL framing＋gzip 伸長込み取得）。実装 Plan は [`implement/13`](../../implement/13_httpmin_plan.md)。

### 方式選定（既製 no_std クライアントの却下理由）

- **reqwless**（組込み向け no_std HTTP クライアント）: async 前提（embedded-io-async / embedded-nal 結合）で、
  hal-android の同期ブロッキング JNI モデルに載せるには executor を持ち込む必要がある——過剰装備で却下。
- **ureq を no_std 化**: upstream が std 前提（std::net / std::io に癒着）で現実的でない。
- 設計原則「HTTP 実務は委譲」との整合: 完全一体の委譲先が no_std に存在しないため、**parse・伸長という
  「危険部分」を vetted crate に委譲**し、残り（数百行規模の組み立て）のみ自作する——原則の趣旨（危険 or 巨大を
  抱えない）は保たれる。

### 境界（httpmin は OS・socket・TLS・DNS を知らない）

- `StreamError`（httpmin 定義）: `Dns / Connect / Tls / Timeout / Io` の 5 種。発生源は Connector/Stream
  実装側で、httpmin はこれを**機械的に** `hal::NetError` へ写像する（下のエラー写像節）。
- `Stream` trait（httpmin 定義・no_std）: `read(&mut [u8]) -> Result<usize, StreamError>` /
  `write_all(&[u8]) -> Result<(), StreamError>`。**`read` の `Ok(0)` ＝ 対向クローズ（EOF）**——EOF 終端
  framing と途中切断の区別はこの契約に立つ。**タイムアウトの実計時は Stream 実装側の責務**
  （httpmin は no_std で時刻を持たない）——期限超過は `StreamError::Timeout` として返る契約。
- `Connector` trait（httpmin 定義）: `connect(host, port, tls) -> Result<Box<dyn Stream>, StreamError>`
  （no_std＋alloc のため `Box<dyn Stream>` で返す）。リダイレクトがホスト・スキームを跨ぐため
  接続の張り直しは httpmin が指示し、実際の確立は注入側が行う。
- **hal-android 側の実装**: libc socket 直叩き＋`SO_RCVTIMEO`/`SO_SNDTIMEO`（TCP）、rustls unbuffered を
  `Stream` に包んだ TLS 版（駆動パターンは implement/12 実測済み）。DNS は `getaddrinfo`（実行実測は残項目）。
  TLS 版 Stream は **close_notify（`PeerClosed`）のみ `Ok(0)` に写像し、それ以外の切断は `Io`**
  （EOF 終端 framing での truncation 改ざんを検出可能にする。異常切断時の rustls API 面は実装時に要確認）。
  雛形（`experiments/net-probe-api19` の `tls_stream`・実機 E2E 済み）からの本実装時の注意 2 点
  （コードレビュー指摘）: ①encode/encrypt の `InsufficientSize` はバッファ拡張で再試行する（雛形は固定
  16KiB で一律エラー） ②read ループに進捗ゼロ検出を入れる（空ペイロードレコード連発への防御）。
- **hal-host は当面 ureq のまま**（挙動保存・MVP 検証済みの経路を壊さない）。httpmin へ寄せて経路を一本化する
  選択は [`roadmap/04`](04_backlog.md) 行き（起票済み）。

### 公開 API（httpmin → hal::Response の写像）

httpmin の成功戻りは **status・ヘッダ（生値）・body・final_url** を持つ応答型。
**final_url ＝ リダイレクト確定後に最後に fetch した絶対 URL**（urlmin `Url` の文字列表現）——
hal 契約「最終 URL は相対リンク解決の基底」（[`architecture/02`](../architecture/02_hal_contract.md)）の要。
hal-android はこれを `hal::Response` へ写像する: Content-Type は**ヘッダ名の大文字小文字を無視して**取り出し、
値は加工せずそのまま渡す（hal-host が生値を渡すのと同じ——`crates/hal-host/src/net.rs:fetch`）。

### 機能スコープ（hal-host の ureq 経路とパリティ・稼働に効く値は定数明示）

| 項目 | 仕様 |
|---|---|
| メソッド | GET のみ（エンジンの呼び口が fetch のみ。POST はフォーム対応時に拡張） |
| プロトコル | リクエストは HTTP/1.1（Host 必須）＋ `Connection: close`。keep-alive は backlog（起票済み） |
| 応答 parse | httparse（ステータス行＋ヘッダ）。**ヘッダ総量上限 64KiB**（ureq 既定＝hal-host 実効値とパリティ）・ヘッダ本数上限 `MAX_HEADERS = 64`（httparse の固定配列・超過は `Io`） |
| 中間応答・no-body | **1xx（100/103 Early Hints 等）は読み捨てて次のステータス行を再 parse**（ループ・**上限 10 回**、超過は `Io`）。204/304 は body 無しとして扱う（**CL/chunked ヘッダがあっても framing より優先**・body を読まない——実サーバの 304 は元 entity の CL を付けたまま返すのが普通） |
| body framing | ヘッダで決まる（応答の HTTP バージョンでは決めない・RFC 9112 §6.3）: **優先順位 chunked ＞ Content-Length ＞ EOF 終端**。両方出現時は chunked を採用し CL は無視（smuggling 対策）。EOF 終端＝CL も chunked も無い応答（HTTP/1.0 を含む）で `read`=`Ok(0)` まで |
| chunked 詳細 | サイズ行 parse は `httparse::parse_chunk_size` 委譲（`Partial` は追加受信で再試行）。**チャンクデータ後の CRLF・0 チャンク後の trailer は読み捨て**（自作範囲） |
| 圧縮 | **`Accept-Encoding: gzip` のみ**明示送出（ureq 既定とパリティ。deflate は送らない）。伸長は miniz_oxide の raw DEFLATE（`decompress_to_vec_with_limit`）＋ **gzip コンテナ（RFC 1952）の parse は自作**: FLG の optional フィールド（FEXTRA/FNAME/FCOMMENT/FHCRC）を skip、**フッタ CRC32/ISIZE は検証せず読み捨て**（伸長成功＋上限ガードで足りる）。`Content-Encoding` が gzip/identity 以外＝`Io`（ureq は未知 CE を素通しするが、圧縮ゴミの描画より明示エラーを採る——意図的逸脱） |
| リダイレクト | 301/302/303/307/308・**上限 10**（ureq 既定とパリティ・超過は `Io`）・Location は urlmin `resolve` で相対解決（`crates/urlmin/src/lib.rs:resolve`）・http↔https 跨ぎ可。**Location 欠落 or resolve 不能＝その 3xx 応答をそのまま返す**（body 返却）。非 http(s) スキームへの redirect＝`UnsupportedScheme`。注記: urlmin は userinfo・IPv6 ブラケットを扱わない（レガシー閲覧では実害稀・必要になったら urlmin 側に起票） |
| ステータス | 4xx/5xx もボディを返す（hal 契約: コンテンツとして描画） |
| 上限 | `MAX_BODY_BYTES = 32MiB`——**値は hal-host と同値・適用点は強化**: wire バイトに加え**伸長後サイズにも適用**（`_with_limit` 変種で機械的に切る。hal-host の ureq は伸長前のみで gzip 爆弾に無防備——backlog に起票済み） |
| timeout | httpmin は計時しない。hal-android の `SO_RCVTIMEO`/`SO_SNDTIMEO`（15s）が実体。**意味論差に注意**: hal-host の `timeout_global` は全体デッドライン、こちらは syscall 単位のアイドルタイムアウト（slow-drip には切れない）——全体デッドラインは backlog |

### エラー写像（httpmin → hal::NetError）

`StreamError` の `Dns/Connect/Tls/Timeout/Io` は**同名の `NetError` へ機械写像**。httpmin 自身が生むのは:
parse 不能・framing 破綻・上限超過（ヘッダ/body/伸長後）・redirect 上限超過・gzip/identity 以外の
Content-Encoding ＝ いずれも `Io`（redirect 上限超過を `Io` にするのは hal-host の実効挙動とパリティ）、
`http`/`https` 以外＝`UnsupportedScheme`（`file://` の分岐は hal 実装層——hal-host 踏襲）。

### 検証計画

1. httpmin 単体テスト（ホスト std・モック Stream）: framing 3 種と優先順位（CL+chunked 同時）・
   **1xx（103）読み捨て**・204/304・gzip（optional フィールド付きヘッダ含む）・リダイレクト（上限・相対解決・
   Location 欠落・非 http(s) 跨ぎ・ループ）・4xx ボディ返却・上限ガード（伸長後含む）・不正応答の寛容回復・
   `read`=`Ok(0)` の EOF 終端と途中切断の区別。
2. 実機 probe: net-probe に httpmin を組み込み、letsencrypt.org を fetch して hal-host（ureq）の応答と
   スポット一致（status・Content-Type・本文先頭・final_url）。
3. 昇格時は architecture/01（クレート一覧へ httpmin 追加）と architecture/02 §hal-android 実装へ吸収。

## 未設計（Blocker 候補） [2026-7-17-android-port]

- **DNS 解決**: `getaddrinfo`（ネイティブ層）か Java `InetAddress`（JNI）か。socket 経路は libc 直叩きで確定（上の実測節）したため getaddrinfo が第一候補だが、**実行実測が未了**（Wi-Fi 可能な実機/エミュレータ確保待ち。4.x では resolv 経路が propertyベースに変わる点も要確認）。
- **rustls TimeProvider の HAL 配線**: 時刻源そのもの（libc `time()`）は実測 go（上の実測節）。HAL Clock trait とどう共有するかの配線設計のみ残る。
- JNI 境界の型設計（バイト列・エラーの受け渡し・スレッドモデル）。
- **Android アプリのライフサイクル**: onPause/プロセス kill/画面回転で engine 状態・描画バッファをどう扱うか（Surface の生成破棄との関係含む）。
- **Java shell 層の詳細設計**: アドレスバー・戻る/進む・スクロール・タップ→リンク遷移を Android UI でどう構成するか（host 版 shell の再構成）。
- **ログ機構**: デモのデバッグ手段（user 要求 2026-07-17）。no_std core からのログ出力と logcat/ファイルへの配線。
- 実機テスト手段（Android 4.x エミュレータ or 実機の確保）。

## 参考文献

- Rust の Android ターゲットと最小 API: <https://doc.rust-lang.org/rustc/platform-support/android.html>
- Android NDK と JNI: <https://developer.android.com/ndk/guides>
- Let's Encrypt 証明書の互換性（Android 7.1.1 以前は ISRG Root X1 不在）: <https://letsencrypt.org/docs/certificate-compatibility/>
- Let's Encrypt の旧 Android 互換延命の経緯（既に終了）: <https://letsencrypt.org/2020/12/21/extending-android-compatibility>
- rustls 0.23 リリース（no_std 対応）: <https://github.com/rustls/rustls/releases/tag/v/0.23.0>
