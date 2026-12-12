# Android 4 移植 [2026-7-17-android-port]

> 状態: 実装中（2026-07-18）· **増分1〜4＝実装/検証/独立レビュー回収済**（ログ機構・AndroidNet・JNI 境界(NativeEngine 11)・Java シェル層＋署名済み APK ビルド）· **増分5＝決定/文書（独立レビュー APPROVE→回収済）**（戻る＝再フェッチを確定契約に）。**インストール可能な署名済み APK（1.3MB・完全なエンジン+net 同梱）が armv7/API19 で組み上がる**まで到達（native `.so` は 1.27MB）。**fetchmin（Cookie/HTTP キャッシュ/egress）の hal-android 配線＋`AndroidStorage`（永続層）＋リロード導線＋VIEW インテントも実装・実機検証済**（2026-08-29・closure `android-http-state`＝[`implement/34`](../../implement/34_android_http_state_plan.md)・[`architecture/02 §5.7.1`](../architecture/02_hal_contract.md)）。残=shell 永続（ブックマーク/履歴/policy）の Java 配線＋policy UI＋architecture 昇格 ratify · 設計＝確定済 · SoT: このdoc（実装記録は [`implement/18`](../../implement/18_hal_android_plan.md)）
> **昇格予約**: 設計確定・実装・検証済で [`architecture/02 §Android 実装`](../architecture/02_hal_contract.md) へ吸収し、本 doc を撤去。
> **確定事項**: 実装層は **Java(Android SDK)+JNI**（C/NDK は却下——[`却下案`](../却下案.md)）。エンジン層・HAL trait は **OS 非依存のまま**載せる（鉄律の検証。唯一の変更＝no_std の log facade 計装で、logger 実体は hal-android 側注入＝一方向依存を保つ）。
> **対象 OS 下限＝Android 4.4+（API19）に確定**（user ratify 2026-07-17）: NDK r25 の下限が API19 であり、全実測（リンク・シンボル監査・実機）がこの前提。4.0〜4.3 は対象外（ring の getauxval 制約調査も不要になった）。
> ⚠️ **API19 実機の調達は不可が確定**（user 2026-08-29「Android 4 は用意できなかった。手元の最低は Android 6」）。∴ 下限 API19 の担保は **①API19 clang でのビルド ②未解決シンボルの bionic スタブ照合** に限られ、**実機検証は API25（KYV43/Android 7.1.2）が下限**になる。API19〜24 固有の劣化（bionic 差・非抽出型 .so の読み込み境界〔minSdk<23〕）は実機で裏取りできない残余リスク。Android 6（API23）機体が使える時は、この境界を跨ぐ確認先として価値がある。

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
> **実装済み**（`crates/httpmin`・単体 37 件・実機 E2E＝implement/12 N5 で letsencrypt.org を CL framing＋gzip 伸長込み取得）。実装 Plan は [`implement/13`](../../implement/13_httpmin_plan.md)。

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
| timeout | httpmin は計時しない。hal-android の `SO_RCVTIMEO`/`SO_SNDTIMEO`（15s）が実体。**意味論差に注意**: hal-host の `timeout_global` は全体デッドライン、こちらは syscall 単位のアイドルタイムアウト（slow-drip には切れない）——全体デッドラインは backlog。**→ 2026-12-12 に解いた（T-36）**: 全体の期限 60 秒を TCP の層の recv・send・connect ごとに見る（`httpmin::Deadline`・architecture/02 §6.1） |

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

## hal-android と Android シェル層（設計） [2026-7-17-android-port]

> **3 層構成**: Java シェル（Activity＋SurfaceView＋engine 専用 HandlerThread）／ JNI cdylib **hal-android**
> （no_std core 群＋httpmin＋rustls＋ring を同梱・`Engine` を保持）／ OS 機能（liblog・libc socket・システムフォント）。
> エンジン・HAL trait は **OS 非依存のまま**（唯一の変更＝log facade 計装。下のログ機構節）。通信は実測済み部品の組み立てのみ（socket・TLS・HTTP 層＝上の各節）。
> デモ特例（DEVELOPMENT §5.1）の条件を満たすため**ログ機構を必須要件**として本設計に含める。

### ログ機構（デモのデバッグ手段・必須）

- **facade は vetted 標準の `log` crate**（no_std・default-features 無効）。初期配線は需要ベースで
  **engine（load/render の入口出口・URL・所要 ms・エラー）と hal-android（JNI 境界の全呼び出し・
  fetch 経路・TLS/DNS エラー詳細）**に置く。他 core crate への追加は必要になった箇所から。
- **Android 側 logger**: `__android_log_write`（liblog.so・全 API に存在）を extern 宣言して直叩きする
  `log::Log` 実装を hal-android に置く（タグ `legacy_brother`）。
  レベル写像は素直に `Error→ANDROID_LOG_ERROR`・`Warn→WARN`・`Info→INFO`・`Debug/Trace→DEBUG/VERBOSE`
  （**FATAL は panic handler 専用**——通常ログと役割を分ける）。
  `JNI_OnLoad` で `log::set_logger`＋`set_max_level(Debug)`（デモ設定。将来 release=Info）。
  リンクに `-llog` を追加（DT_NEEDED 明示——implement/10 の教訓と同じ流儀）。
- **panic handler**: panic メッセージ＋location を FATAL で logcat へ書いてから `abort`
  （黙って落ちない——デバッグ可能性の要）。
- Java 側は `android.util.Log` 標準。**JNI からエラーコードを受けたら必ず `Log.e`**（握り潰し禁止）。
- host 側（shell-host）への logger 追加は任意（本設計の必須は Android のみ）。

### JNI 境界の型設計

- **ハンドル方式・グローバル状態なし**: `create` が Session（`Engine`＋`AndroidNet`＋現在の
  `Document`/`Frame`）を heap 化して生ポインタを `long` で返し、全 native メソッドが第一引数に取る。
  `destroy` で解放。static 可変状態を持たない。
- **スレッド契約（最重要）**: Session は Send/Sync でない。**全 JNI 呼び出しは Java 側の単一
  HandlerThread（engine thread）から行う**。Rust 側は同期プリミティブを持たず、Java 側で
  native メソッドを private に隠した `EngineThread` クラスだけが呼ぶ構造にして契約を機械的に守る。
  UI スレッドは Handler post で依頼（fetch が同期でも UI は固まらない。全体の非同期化は backlog 済）。
  JNI 的根拠と不変条件: 下り呼び出しは JVM 管理スレッドから来るため **Attach/Detach 不要**。
  ①hal-android は JNIEnv・jobject を**呼び出しを跨いで保持しない** ②Rust 側でスレッドを生成しない
  ③JNI の上り呼び出し（callback）を持たない——この 3 つでローカル参照も自動解放の範囲に収まる。
- **native メソッド面**（クラス `jp.legacybrother.shell.NativeEngine`）:
  - `long create(byte[] fontTtf)` — フォントは **Java 側で選定・読込**して一度だけ渡す
    （`/system/fonts/` の機種差フォールバック探索は Java の File API が適所。native 直読みは却下）。
  - **文字列は方向を問わず全て生 UTF-8 の `byte[]` で渡す**（`NewStringUTF`/`GetStringUTFChars` は
    Modified UTF-8/CESU-8 のため、非 BMP 文字（絵文字パス等）で VM abort・変換破損が起きる。urlmin は
    percent-encode しないので URL にも非 ASCII が素で載る——title だけの特別扱いにしない）。
    Java 側は `new String(bytes, UTF_8)` / `str.getBytes(UTF_8)` で変換する。
  - `int navigate(long h, byte[] urlUtf8, int cssWidth, float scale)` — load＋render。**エラーでも
    エラーページを内部生成して Frame は常に有効**（hal-host/shell-host と同じ「エラーもコンテンツ」）。
    戻り値はログ・トースト用のエラーコード（下のコード表）。
  - `int rerender(long h, int cssWidth, float scale)` — 再フェッチせず再レイアウト（回転・幅変更）。
  - **cssWidth の定義**: `cssWidth = round(surfaceWidth / density).max(1)`・`scale = density`。
    engine が物理幅を `cssWidth × scale` で復元する（shell-host と同型の換算）。surface の物理幅を
    そのまま渡してはいけない（density 倍のフレームになる）。
  - ページと帯の受け渡し（2026-12-05 に全ページの `framePixels` から帯へ替えた＝[`architecture/01 §6`](../architecture/01_engine_pipeline.md)・記録は [`implement/38`](../../implement/38_viewport_render.md)）:
    `int frameWidth(h)`/`int frameHeight(h)`（全ページの物理 px）/`boolean frameTruncated(h)`（レイアウトの
    高さの上限で切ったか）/`int bandHeight(h, viewH)`/`boolean bandCovers(h, y0, bandH, scroll, viewH)`/
    `int paintBand(h, scroll, viewH, ByteBuffer dst)` — **Java が direct ByteBuffer を確保し native が直接描く**
    （中間の画素バッファを作らない・Bitmap.copyPixelsFromBuffer に直結）。帯の置き方と「覆うか」は
    `shellmin::band_around`/`band_covers` が唯一の定義。契約: 行 stride＝`width×4`（パディング無し）・
    戻り値＝帯の上端のページ座標・dst が direct でない（アドレス取得 NULL）＝-10・容量不足＝-11・
    **無効ハンドル/ページ未保持＝-9（内部状態エラー・実装 [`implement/18`](../../implement/18_hal_android_plan.md)）**。
    **ByteBuffer と Bitmap は帯の寸法が不変なら使い回す**。
  - `byte[] hitLink(long h, int pageX, int pageY)` — `Frame.links` のヒットテスト（ページ座標。
    スクロール加算は Java）。リンク無しは null。
  - `byte[] currentTitleUtf8(long h)`・`byte[] currentUrlUtf8(long h)` — アドレスバー・タイトル表示用。
  - `void destroy(long h)` — Session 解放（以後そのハンドルは無効）。
  - **エラーコード表**（navigate/rerender の戻り値。負値は必ず Java 側で `Log.e`）:
    0=成功／-1 Dns／-2 Connect／-3 Tls／-4 Timeout／-5 Io／-6 UnsupportedScheme／
    -7 UnsupportedContent／-8 InvalidUrl／-9 内部状態エラー（rerender で Document 未保持等）／
    **-10 egress gate 停止＝同意ページ表示中**（`navigate` だけでなく **`rerender` もこの状態では返す**
    ——Java が code から状態を導出できるように。closure `egress-consent-android`）／
    **-12 egress 同意「やめる」**（画面は同意ページのまま。Java が gate 前ページを push 無しで再取得する）。
    ⚠️ `paintBand` の戻り値は**別コード空間**で -10=非 direct／-11=容量不足を使う（上記と無関係）。
    `create` の失敗（フォント parse 不能等）はハンドル 0 を返す。
  - シンボルは JNI 命名規約の静的解決（`Java_jp_legacybrother_shell_NativeEngine_create` 形式・
    RegisterNatives 不使用）。`JNI_OnLoad` は `JNI_VERSION_1_6` を返す（API19 で可）。Java 側は
    `System.loadLibrary("legacy_brother")`。
  - 例外（ThrowNew）は使わない——エラーコード＋ログで運ぶ（no_std cdylib から例外クラス解決を持ち込まない）。
- **unsafe の扱い**: JNI・libc 呼び出しは unsafe 必須のため、**hal-android を DEVELOPMENT §4
  「unsafe 原則禁止」の明示的例外領域**とし（core 群は不変）、全箇所 `// SAFETY:` を義務付ける。
- **AndroidNet（hal::Net 実装）**: DNS＝`getaddrinfo`（実行実測は残・下の未実測節）→ libc TCP
  （`SO_RCVTIMEO`/`SO_SNDTIMEO` 15s）→ TLS は rustls 版 Stream（実測済み雛形＋レビュー注意 2 点を反映）
  → httpmin::fetch → `hal::Response` 組み立て。`FetchError`→`NetError` は機械写像。`file://` は
  Android では非対応（`UnsupportedScheme`。about: 系は engine.parse_html 経由なので Net を通らない）。
- **rustls TimeProvider は hal-android 内で libc `time()` を直接使う**（HAL `Clock` は shell 向け契約。
  hal-android は OS adapter そのものなので OS 直依存は逆流でない——これで残設計 1 件を閉じる）。

### Android アプリのライフサイクル

- **engine thread と Session は Application スコープのシングルトン**が保持——Activity 再生成（回転）で
  破棄されない。回転時は `surfaceChanged` の新しい幅で `rerender` を post するだけ。
- Surface: `surfaceCreated/Changed` → 幅確定・再描画。`surfaceDestroyed` → blit 停止フラグに加え
  **`lockCanvas` の null 戻りを必ずガード**し、destroyed 側は engine thread への post（握手）で
  in-flight blit の完了を待ってから戻る（非 UI スレッドからの `lockCanvas` 自体は SurfaceView の正当な使い方）。
- 描画経路: engine thread が `paintBand` → 帯の `Bitmap`（ARGB_8888・`copyPixelsFromBuffer`。実機の
  メモリバイト順は R,G,B,A で engine の RGBA 出力と直結する。**engine 出力は不透明（A=0xFF）が契約**——
  `setHasAlpha(false)` を設定し、将来の半透明対応時は premultiplied 変換を再設計）→
  `SurfaceHolder.lockCanvas` → `drawBitmap(0, bandY0 - scrollY)` → unlock。**帯（画面の 3 倍）の Bitmap を保持**して
  スクロールは Java の scrollY 変更＋再 blit のみ。見える範囲が帯からはみ出したときだけ帯を描き直す（shell-host と同型）。
- **メモリ試算（帯 1 枚）**: 幅 720・画面 1,280px なら帯 3,840px で約 11MiB（Bitmap と direct ByteBuffer の 2 か所で約 22MiB）。
  2026-12-05 までは全ページ（上限 8,192px）を Rust の `Frame.pixels`・ByteBuffer・Bitmap の 3 か所に持ち、幅 720 で約 71MiB だった。
  API19〜7.x は Bitmap ピクセルが **Java heap** に置かれる（native 移行は 8.0 から）ため、
  `android:largeHeap="true"` は残し、**実機スモークへメモリ観測を含める**。
- タッチ: GestureDetector——onScroll=scrollY 更新＋blit／onSingleTapUp=`pageY = y + scrollY` で
  `hitLink` → 非 null なら navigate を post。
- プロセス kill: 最後の URL を SharedPreferences へ保存し再起動時に navigate（デモ十分）。
  アプリ終了時の destroy はプロセス終了に任せる（Android が回収）。

### Java shell 層の詳細（デモ範囲）

- 単一 Activity: 上部バー（`EditText`＝URL 入力・IME は OS 標準が使えるため host 版の ASCII 制約は無い・
  Go ボタン）＋ `SurfaceView`。`cssWidth`/`scale` の換算は JNI 境界節の定義に従う（設計ロジックは一箇所）。
- 戻る: Java 側 history スタック。**リンク遷移・Go の直前に「遷移前の現在 URL」を push** し、
  BACK は pop した URL へ **push しない navigate** で移動（「成功時に現在 URL を push」だと top が
  自ページになり戻るが再読込に化ける——off-by-one 注意）。戻り先の再フェッチが失敗した場合は
  エラーページ表示のみでスタックはそれ以上触らない。
  **戻る＝再フェッチは Android の確定契約**（候補a-① を畳んだ決定・2026-07-18）。shell-host は履歴に
  全 Document を保持し再フェッチしないが、これは **desktop の潤沢な RAM を前提**とする。
  メモリの内訳を分けて見る: フルページ Bitmap/Frame は 23〜34MiB（§ライフサイクルのメモリ試算・`largeHeap`
  必須）だが、これは **常に 1 枚ぶん（現在表示中・両シェル共通・back 深さに依存しない baseline）＝ヘッドルームの
  狭さ**を示す量。back 保持で**線形に増える**のは各履歴 Entry の `Document`＝DOM＋sheets＋**デコード済み画像
  （`Vec<imagedec::RgbaImage>`・生 RGBA）**で、画像の多いページを何枚も抱えると狭いヘッドルームを食い潰し OOM に
  至る。——**対象デバイスのメモリ制約ゆえ、両シェルは意図的に分岐する**（鉄律に反しない＝OS 依存の shell 層の
  正当な差。engine=core は Document を生む純計算で保持戦略を持たず、分岐は shell 層のみ）。
  再フェッチの**ネットワーク**コストは **fetchmin（HTTP キャッシュ層）の hal-android 配線**
  （[`architecture/02 §5`](../architecture/02_hal_contract.md) 残）でキャッシュヒット化して縮む（Document を RAM に抱えずに back を軽くする正筋）。
  **ただし** `no-store`・`Vary: Cookie` 等・（将来の）POST 結果・redirect を経た応答は fetchmin が原理的に
  キャッシュしない（[`architecture/02 §5.6`](../architecture/02_hal_contract.md)）ため、配線後も back でフルネットワーク再フェッチが残る
  ——モダンサイトは no-store/private を常用するのでこの層は無視できない。また fetchmin が縮めるのは**ネットワークのみ**で、
  back のたびの再パース→再レイアウト→**画像再デコード**の CPU コスト（レガシー機は CPU も遅い）は残る。
  内容鮮度の意味論差も生じる: desktop は**スナップショット再表示**・Android は**再 load**——ただし
  **hal-android 配線後（2026-08-29・[`architecture/02 §5.7.1`](../architecture/02_hal_contract.md)）は fresh なキャッシュエントリがあれば wire へ出ない**
  ため「常にライブ再取得」ではない（RFC 9111 の freshness に従って必ず失効する私的 UA キャッシュ経由）。
  古いエントリを掴んだ場合の回復導線が**リロード（⟳）**。
  境界付き Document キャッシュ（last-N／メモリ上限付き）は、これら（キャッシュ不可クラス・CPU コスト）が
  なお重い場合の **backlog**（[`04`](04_backlog.md) 起票済み・主対象はこの層）。
  この分岐は architecture 昇格時に [`architecture/02`](../architecture/02_hal_contract.md) へ「意図的差」として記録する
  （併せて [`architecture/01`](../architecture/01_engine_pipeline.md) の「戻る/進むで再フェッチしない」を
  「Document を保持するシェルでは」へスコープ限定する）。
- デモ範囲外（明示）: ブックマーク・履歴の永続化（Storage 配線ごと後続）・タブ・ズーム。
- APK: `minSdkVersion 19`・`INTERNET` permission・`android:largeHeap="true"`・`abiFilters armeabi-v7a`。
  `.so` は cargo ビルド→ `jniLibs/` 配置（Gradle は現行版で可）。**4.4 で動く条件を明示宣言**:
  ①v1(JAR) 署名を有効（minSdk<24 の必須。AGP 既定でも明示する） ②native lib は抽出型パッケージング
  （`extractNativeLibs=true`／`jniLibs.useLegacyPackaging=true`——minSdk<23 は非抽出型を読めない）。

### 検証計画（hal-android/シェル）

1. 実機（KYV43・7.1.2）スモーク: example.com／letsencrypt.org／Wikipedia の表示・スクロール・
   リンクタップ遷移・回転（rerender）・戻る。**logcat に navigate/fetch/render のログが出ること・
   故意の panic が FATAL ログを残すこと**（ログ機構の検証＝デモ特例の条件確認）。
2. Android 4.4 実機/エミュレータ入手後: 同スモーク＋dlopen 実証（既存残項目の回収）＋**メモリ観測**
   （フルページ Bitmap の Java heap 消費——ライフサイクル節の試算の実証）。
3. 昇格先: [`architecture/02 §Android 実装`](../architecture/02_hal_contract.md)（doc 冒頭の予約どおり）。

## 未実測・未確定（残） [2026-7-17-android-port]

- **DNS 解決の実行実測**: 方式は `getaddrinfo`（ネイティブ層）で設計確定。Wi-Fi 可能な実機/エミュレータ
  確保待ち（4.x 系は resolv 経路が property ベースに変わる点も確認する）。
- **Android 4.4 実機（or エミュレータ）の確保**: API19 実 OS での dlopen・スモーク実証。

## 参考文献

- Rust の Android ターゲットと最小 API: <https://doc.rust-lang.org/rustc/platform-support/android.html>
- Android NDK と JNI: <https://developer.android.com/ndk/guides>
- Let's Encrypt 証明書の互換性（Android 7.1.1 以前は ISRG Root X1 不在）: <https://letsencrypt.org/docs/certificate-compatibility/>
- Let's Encrypt の旧 Android 互換延命の経緯（既に終了）: <https://letsencrypt.org/2020/12/21/extending-android-compatibility>
- rustls 0.23 リリース（no_std 対応）: <https://github.com/rustls/rustls/releases/tag/v/0.23.0>
