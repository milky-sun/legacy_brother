# HAL 契約 — OS 依存の境界 [2026-7-16-index]

> 状態: 実3 検証済 · 最終更新: 2026-12-12 · SoT: このdoc（ホスト実装・HTTP 状態層〔§5〕・サイトごとのポリシーと送出の制御〔§6〕まで検証済〔Android 配線を含む〕。Android 実装の残りは roadmap/02 で育成中）
> **核心**: エンジンと shell が借りる OS 機能を trait に**列挙**し（＝「厳選 syscall」の実体）、実装をプラットフォームごとに差し替える。借り手は trait の向こうを一切知らない。
> 全体像は [`00_overview.md`](00_overview.md)。呼び手（エンジン側）の契約は [`01 §engine API`](01_engine_pipeline.md)。

## 1. 二層の区別 — HAL trait と shell プラットフォーム層 [2026-7-16-hal-boundary]

OS 依存は 2 種類あり、混ぜない:

- **HAL trait（crates/hal）**: エンジンと shell が**共有する** OS 機能の境界。**Net / Storage / Clock / FontProvider** の 4 つ（＋将来 VideoSurface のスロット）。呼び手は分かれる——**エンジンが借りるのは Net と FontProvider**（ページを作る計算に必要な入力）、**Storage と Clock の呼び手は shell と Net 実装**（shell はブックマーク・履歴の永続化とタイムスタンプ、Net 実装は Cookie とキャッシュの永続と鮮度の計算＝§5.7）。Net 実装は HAL 実装層そのものなので、その内側で Storage と時刻を使うのは逆流ではない。
- **shell プラットフォーム層**: ウィンドウ生成・ピクセルの blit・入力イベント配送。これは trait にしない——エンジンは画面を知らずピクセルバッファを**返すだけ**であり、blit と入力はプラットフォームごとの shell 実装（ホスト=winit+softbuffer、Android=Java の SurfaceView）がそれぞれの流儀で行う。エンジン出力は RGBA が正準で、表示先形式（softbuffer は 0RGB の u32）への変換は blit 時に shell が行う。

この区別により「HAL trait を増やさない圧力」が働く。trait に載るのは **OS からしか得られない機能**だけ。

## 2. trait 契約 [2026-7-16-hal-boundary]

| trait | 契約 | 用途 |
|---|---|---|
| `Net` | `fetch(url) -> Result<Response>`。Response ＝ 本文バイト列＋**最終 URL**（リダイレクト後）＋Content-Type＋`post_result`（最後の hop が POST）。Error 型は DNS/接続/TLS/timeout を区別し、egress 同意で止めたことを `EgressBlocked` で伝える（§6.3）。**`fetch_request(&Request)`**（2026-12-12・§6.6）＝要求の文脈（`initiator`＝要求を起こした文書・`top_level`・POST の body）つき。既定の実装は GET を `fetch_from` に渡し、POST は送らない（`Io`）＝対応していない実装はフォームを送らない側に倒れる。`fetch_from(url, referrer)` はトップレベルの GET の近道 | ページ・外部 CSS・画像の取得とフォームの送信。最終 URL は相対リンク解決の基底に必須 |
| `Storage` | key-value の `get(key) -> Option<Bytes>` / `put(key, bytes)` / `remove(key)` | ブックマーク・履歴の永続化（値は shell が書式化）・Cookie とキャッシュの永続（§5。`remove` はキャッシュの eviction 用） |
| `Clock` | `unix_millis() -> u64` | 履歴のタイムスタンプ |
| `FontProvider` | `sans_font() -> &[u8]`（TTF/OTF バイト列） | テキスト描画。**CJK グリフを含むことが契約**（[`01 §テキストとフォント`](01_engine_pipeline.md)） |

- 追加時の規律: trait にメソッドを足したら**全実装と呼び手を同時に配線**する（writer-only skew の回避。[`DEVELOPMENT §4`](../DEVELOPMENT.md)）。
- `VideoSurface` は将来スロットとして予約（中身は需要ベース実装。設計は [`roadmap/03`](../roadmap/03_video.md) で育成し、確定時に本表へ 1 行追加する）。

## 3. ホスト実装 hal-host [2026-7-16-hal-boundary][2026-7-21-hal-boundary][2026-12-4-conformance]

- **Net**: `httpmin`（no_std の HTTP/1.1 クライアント・Android と共通）＋`fetchmin`（Cookie・キャッシュ・egress）＋`rustls`（暗号 provider は ring・CA は `webpki-roots` の Mozilla 束を同梱・メジャーバージョンを pin）。`file://` はこの層で `std::fs` に振り分ける（ローカル HTML のテスト経路）。timeout 等の稼働に効く値は定数で明示宣言。
  - **証明書の失効確認（OCSP/CRL）はしない**（決定 2026-12-04・[`roadmap/25 §3`](../roadmap/25_conformance.md)）: 接続ごとに CA へ問い合わせると、遅延が増え、閲覧先が CA に漏れ、到達できないときは通す（soft-fail）しかなく防御として効かない。主要ブラウザもオンラインの OCSP を常用しない。期限切れ・host 名不一致・未知のルート・弱い暗号・TLS 1.0/1.1 は拒否することを badssl.com で確かめた（負例 24/25・失効だけ接続）。
- **Storage**: `std::fs` のファイル（プロファイルディレクトリ配下・1 キー 1 ファイル）。キー字種・atomic 置換・temp 残骸の GC は共有 crate `storemin` が持ち、hal-host は byte I/O（`RawFs`）だけを実装する（§5.7.1）。`put` は temp ファイルへ書き切ってから同一 dir 内で rename する（atomic 置換）——プロセス中断で本体が部分書きにならないことを保証する。電源断 durability（fsync）はスコープ外。初期化時に temp 残骸（クラッシュで残る `.tmp.` 中間ファイル）を掃除する（構文判定・best-effort）。
- **Clock**: `std::time::SystemTime`。
- **FontProvider**: CJK グリフを含むフォント（Noto Sans CJK JP 等）を同梱またはシステムから読込。

## 4. Android 実装（予約スロット） [2026-7-16-android-port]

🔗依存: android-port（SoT は roadmap 側）

**HTTP 状態層の Android 配線（`AndroidStorage`・`AndroidNet`・egress は top-level が対話 gate／サブリソースは silent strip）は実装・実機検証済で §5.7.1 にある。** それ以外について本節は予約スロットに徹する（未 ratify の設計を契約 doc に焼き込まない——[`DEVELOPMENT §2.1`](../DEVELOPMENT.md)）。方式の決定事項（Java+JNI・rustls＋CA ストア同梱・システムフォント読込第一候補）と未設計項目の**正準は [`roadmap/02_android_port.md`](../roadmap/02_android_port.md)**。設計確定・実装・検証を経た時点で、昇格チェックリストに従い本節へ吸収する。

## 5. HTTP 状態層（Cookie・キャッシュ） [2026-12-5-http-state][2026-12-5-android-http-state]

> 昇格 2026-12-05（旧 roadmap/06・T-14）。実装記録はホストが [`implement/14`](../../implement/14_http_state_plan.md)、Android が [`implement/34`](../../implement/34_android_http_state_plan.md)。旧 roadmap/06 の §k は本節の §5.(k−1)。

### 5.0 背景と要求 [2026-12-5-http-state]

- **Cookie**: 現状ゼロ実装。モダンサイトはログイン・同意バナー・地域設定を Cookie で運ぶため、無いと「毎ページ同意画面」「ログイン不能」になる（プロジェクト目的＝モダンサイトを含む実用閲覧、[`architecture/00 §背景`](00_overview.md)）。JS 無しブラウザでも **HTTP レベルの Set-Cookie/Cookie だけでログインセッションは成立する**（フォーム POST は将来拡張だが、Cookie 基盤はその前提条件）。
- **HTTP キャッシュ**: 現状毎回フル取得。ターゲットのレガシー機は回線・CPU とも遅く、再訪・「戻る」（Android シェルは戻る＝再フェッチの設計——[`roadmap/02 §Java shell 層`](../roadmap/02_android_port.md)）で同じバイト列を何度も引き直すコストが体感を支配する。私的 UA キャッシュ（RFC 9111）のサブセットで再訪を軽くする。
- 両者は fetch パイプラインの同じ位置（リクエスト直前・応答直後）に挟まり、どちらも **Storage 永続化と現在時刻**を要する——同時に設計するのが効率的（backlog 起票時の判断どおり）。

### 5.1 置き場所の決定 [2026-12-5-http-state]

🔗依存: hal-boundary（`Net`/`Storage`/`Clock` の契約）; android-port（httpmin・AndroidNet の設計）

**決定: エンジン外・`hal::Net` 実装（hal-host / hal-android）の内側。`Net::fetch(url) -> Response` の trait 面は変えない。**

- エンジンは純粋計算でナビ状態を持たない契約（[`architecture/01 §engine API`](01_engine_pipeline.md)）。Cookie jar・キャッシュは「セッションを跨ぐ可変状態＋OS 永続化」であり、エンジンに入れると鉄律（OS 非依存の純粋計算）が壊れる。
- shell に置く案も却下: fetch はエンジンが（ページ・外部 CSS・画像で）直接呼ぶため、shell を経由しない。fetch の通り道である Net 実装内が唯一の自然な挟み込み点。
- trait 面を変えないことで**エンジン・shell・HAL trait は無改変**のまま両プラットフォームに状態層が入る（唯一の HAL 変更は `Storage::remove` 追加——§5.7）。

```mermaid
flowchart LR
    EG["engine（無改変）"] -->|"fetch(url)"| NI["Net 実装（hal-host / AndroidNet）"]
    NI --> FM["fetchmin: キャッシュ判定 → Cookie 付与"]
    FM -->|"fetch_with"| HM["httpmin（redirect 内で jar hook）"]
    HM --> CN["Connector（std TcpStream+rustls / libc+rustls）"]
    FM -.->|"jar/キャッシュの blob"| ST["hal::Storage"]
```

### 5.2 前提: HTTP 経路の一本化（hal-host を httpmin へ） [2026-12-5-http-state]

Cookie を ureq 側（cookies feature）と httpmin 側（自前）で二重に実装すると、設計ロジック一箇所の原則（[`DEVELOPMENT §2.4`](../DEVELOPMENT.md)）に反し、永続化書式・受理規則・上限のパリティ維持が恒常コストになる。**backlog 起票済みの「HTTP 経路の一本化」を本 closure の前提スコープに取り込み、hal-host の http(s) を httpmin 経路へ置き換える**:

- **HostConnector**（hal-host 内・std）: DNS＝`std::net::ToSocketAddrs`・TCP＝`std::net::TcpStream`（`connect` timeout＋`set_read_timeout`/`set_write_timeout` 各 15s）・TLS＝rustls の std 標準 API（`StreamOwned`）＋webpki-roots。rustls＋webpki-roots は Android 経路と同一部品（[`roadmap/02 §実測済み`](../roadmap/02_android_port.md)）で、ホストは unbuffered API すら不要。
- `file://` 分岐（`crates/hal-host/src/net.rs:fetch_file`）は現状のまま Net 実装層に残す。
- ureq 依存は hal-host から除去する。
- **副次効果**: backlog の「hal-host の伸長後ガード」（ureq は gzip 爆弾に無防備）が httpmin の伸長後上限で自動解消。redirect 上限・ヘッダ上限・UA 等は httpmin が ureq パリティで設計済み（[`roadmap/02 §機能スコープ`](../roadmap/02_android_port.md)）。
- **意味論の変化を 1 点宣言**: timeout が ureq の `timeout_global`（全体デッドライン）から syscall 単位のアイドルタイムアウト（15s）へ変わる——Android 経路と同じ意味論に揃う。slow-drip に切れない問題は既起票の backlog「fetch の全体デッドライン」に一本化する（本 closure では解かない。backlog 行の記述は本 doc 起票時に更新済み）。**→ 2026-12-12 に解いた（T-36）**: 1 回の取得（redirect の連鎖を含む）に全体の期限 `httpmin::FETCH_DEADLINE_MS`（60 秒）を課す。期限（`httpmin::Deadline`＝時計と終わりの時刻）は OS の Connector が持ち、**TLS の下の TCP の層**の 1 回ごとの recv・send・connect の timeout を「15 秒と残りの短い方」に縮め、過ぎていれば `Timeout`（TLS の上で包むと、1 回の read が record 1 個〔16KB〕を揃えるまで戻らず handshake も期限の外になる＝最初の版の誤り・レビュー Major-1）。時計は単調（host は `Instant`・Android は `clock_gettime(CLOCK_MONOTONIC)`＝API19 の libc にある）。**期限に入らないもの**: DNS（OS 任せ）。60 秒は遅い回線で数 MB の画像を切りうる（04_backlog「fetch の全体デッドライン」の残り）。
- リスクは挙動差の見落とし。緩和＝実サイト回帰（[`implement/14` 付録 A.1](../../implement/14_http_state_plan.md)）。MVP 検証済み経路を置き換えるため、一本化単独で commit を区切り、回帰を先に通してから状態層を載せる。

### 5.3 crate 構成 — fetchmin と httpmin の拡張 [2026-12-5-http-state]

**新 core crate `fetchmin`**（no_std＋alloc・依存＝httpmin と urlmin のみ・hal 非依存）。httpmin が「ワイヤ実務（1 回の GET）」なのに対し、fetchmin は「fetch を跨ぐ状態（Cookie・キャッシュ）と合成」を持つ:

- module `cookie`: Set-Cookie の parse・jar・domain/path マッチ・失効・直列化（§5.4）。
- module `cache`: freshness 計算・エントリ書式・index と eviction 判定（§5.6）。
- crate 直下: 合成 fetch——`fetch(stores, connector, now_unix, url, mode) -> FetchResponse`。キャッシュ lookup → 条件付きヘッダ組み立て → Cookie 付き `httpmin::fetch_with` → 304 マージ／保存判定、まで一箇所で行う。`mode` は `Normal`／`ForceRevalidate`（リロード用・§5.6）。
- 時刻は **unix 秒の引数注入**（no_std で時計を持たない——httpmin がタイムアウトを Stream 側に置いたのと同じ流儀）。永続化は「blob の読み書き面」を fetchmin 定義の最小 trait（`StateStore`: get/put/remove）で注入し、hal 実装が `hal::Storage` を adapter する（httpmin が hal 非依存を貫いたのとパリティ）。

**httpmin の拡張**（既存 `fetch` は挙動保存のまま、`fetch_with(connector, url, opts)` を追加）:

- `opts.jar: Option<&mut dyn CookieJar>` —— httpmin 定義の trait。契約は 2 メソッド: `cookie_header(&Url) -> Option<String>`（この URL へ送る `Cookie:` 値）と `store(&Url, set_cookie_value)`（応答の `Set-Cookie` 1 本ぶんの受理判定ごと呼ぶ）。**redirect の hop ごとに送出・回収の両方を行う**——ログイン後 302 の `Set-Cookie` 取りこぼしと、redirect 先ホストへの誤送出（hop ごとに送出先 URL で jar を引き直す）は、この hook 位置でしか正しく扱えない。これが Cookie を httpmin の外側だけで済ませられない理由。時刻は httpmin を通さない: **fetchmin が `fetch_with` の前に jar インスタンスへ now_unix を注入**する（失効フィルタ・Max-Age→絶対時刻変換・last_access 更新に使う。単一 fetch 内は全 hop 同一 now でよい）。
- `opts.first_hop_headers: &[(name, value)]` —— 条件付き GET（`If-None-Match`/`If-Modified-Since`）用。**最初の hop のみに付与**する契約（redirect 先は別リソースであり、キャッシュの検証子を持ち回ると誤 304 を招く）。
- `Set-Cookie` はヘッダ結合（comma-fold）禁止の特例ヘッダのため、httparse が返す複数ヘッダを 1 本ずつ `store` に渡す（結合しない）。

fetchmin を分離せず httpmin に統合する案は却下: httpmin は「OS も状態も知らない 1 回の GET」という小さく検証しやすい契約で APPROVE 済みであり、状態を混ぜると境界が崩れる。逆に fetchmin をさらに cookie/cache の 2 crate に割る案も却下: 両者は合成 fetch を共有し、単体テストは module 単位で独立に書けるため、crate を増やす便益がない（doc 数・crate 数最小化）。

### 5.4 Cookie 設計（RFC 6265 サブセット） [2026-12-5-http-state]

**受理（Set-Cookie の parse・RFC 6265 §5.2〜5.3 のサブセット）**:

- 解釈する属性: `Expires`（IMF-fixdate を必須対応、旧 2 形式は寛容 parse）・`Max-Age`（Expires より優先）・`Domain`・`Path`・`Secure`・`HttpOnly`。`SameSite` は**保存のみ**（判定に使わない——§5.5）。未知属性は無視（寛容）。
- `Domain` 属性: リクエストホストと domain-match しない値は**その Cookie ごと拒否**（RFC どおり）。加えてドットを含まない値（`Domain=com` 等の TLD 直指定）を拒否する最小ガード。属性ありは host_only=false（サブドメインへ送出可）、無しは host_only=true。IP アドレスホストは完全一致のみ。
- `Path` 属性が無い場合の default-path はリクエスト URL から RFC §5.1.4 で算出。
- `Secure` 属性付き Cookie は **https 応答からのみ受理**（平文からの上書き・注入を防ぐ。RFC 6265bis の secure 保護のサブセット）。
- 失効: `Max-Age<=0`／過去の `Expires` は即削除指示として扱う（同名 Cookie の削除）。属性なしは session cookie（永続化しない・§5.4 永続化）。
- name/value の合計が `MAX_COOKIE_BYTES` 超・name 空・値に制御文字は拒否。

**送出（Cookie ヘッダの組み立て・RFC 6265 §5.4）**:

- 対象＝domain-match（host_only は完全一致）∧ path-match ∧（Secure なら https のみ）∧ 未失効。
- 並び順: path 長の降順 → 作成時刻の昇順（RFC どおり。サーバ実装が先頭を優先する慣行への配慮）。
- 送出時に last_access を更新（eviction の LRU 根拠）。

**上限と eviction**（メモリ・ストレージ保護。[`DEVELOPMENT §4.1`](../DEVELOPMENT.md) の精神）:

- 1 Cookie `MAX_COOKIE_BYTES = 4096`（RFC 6265 §6.1 の下限要求値）・1 domain `MAX_COOKIES_PER_DOMAIN = 50`・全体 `MAX_COOKIES_TOTAL = 600`（最悪 600×4KiB≒2.4MiB——Android の Java heap 試算（[`roadmap/02 §ライフサイクル`](../roadmap/02_android_port.md)）に影響しない規模に絞る。RFC 推奨 3000 からの意図的縮小）。
- 超過時: 失効 Cookie の purge → それでも超過なら last_access 最古から削除。

**永続化**:

- session cookie（Expires/Max-Age なし）は**永続化しない**（プロセス終了で消えるのが正しい挙動。Android のプロセス kill でも同じ）。
- 永続 Cookie は jar 全体を 1 blob（`StateStore` キー `cookies`）で保存。書式＝1 行目にバージョン `v1`、以降 1 行 1 Cookie の TAB 区切り（domain・host_only・path・secure・http_only・same_site・expiry_unix・created_unix・last_access_unix・name・value）。same_site を含めるのは §5.5「保存のみ」を永続 Cookie の再起動復元でも成立させるため。TAB/改行/`%` は percent-encode。JSON を避けるのは no_std で writer/parser を持ち込まないため（実績ある Netscape cookies.txt と同型の行指向）。
- 書き出し契機: `Set-Cookie` を 1 本でも受理した fetch の完了時に 1 回 put（dirty フラグ。外部 CSS 含め 1 ナビゲーション数 fetch なので頻度は十分低い）。読み込みは Net 実装の構築時に 1 回、parse 不能行は捨てて継続（破損で起動不能にしない）。

### 5.5 意図的逸脱とセキュリティ境界 [2026-12-5-http-state]

いずれも「JS 無し・単一ユーザのブラウザ」という攻撃面に対する判断。フォームの POST を入れた 2026-12-12 に再訪し、SameSite と third-party の 2 つは判定を入れた（§6.6）。

- **Public Suffix List 不採用**: PSL は数百 KiB・更新運用が要り、no_std 同梱はコスト過大。リスク＝`co.jp` 等のマルチラベル suffix への Domain 指定（スーパークッキー）を拒否できず、同 suffix 配下サイト間で Cookie が漏れ得る。TLD 直指定拒否（§5.4）で最悪ケースだけ塞ぐ。backlog 起票（PSL の縮約版同梱）。
- **SameSite は RFC 6265bis どおりに判定する**（2026-12-12・§6.6）: 要求の文脈（`hal::Request` の `initiator`・`top_level`・method）を Net に渡すようにしたので、別サイトの要求に Strict を送らず、Lax と属性無しは安全な method のトップレベルの移動にだけ送る。別サイトのサブリソースの応答の `SameSite=None` 以外の Set-Cookie は受け取らない（third-party の Cookie の設定を絞る）。`SameSite=None` の Cookie は別サイトのサブリソースにも送る（標準どおり。追跡の面は残る＝§6.2 のサイトごとの可否で絞る）。
- HttpOnly は JS が無いため実質常時満たされる（属性は保存し将来に備える）。

### 5.6 HTTP キャッシュ設計（RFC 9111 サブセット・私的 UA キャッシュ） [2026-12-5-http-state]

**保存条件**（すべて満たす時のみ）:

- メソッド GET・status 200・**redirect を経ていない**（`final_url == リクエスト URL`）。redirect チェーンの hop 別キャッシュは複雑度に見合わず、原 URL キーで最終応答を持つと「302 の行き先変更」がフレッシュ期間中反映されない誤りを生む——保存しないのが正しさ側の単純化（http→https 恒久 redirect の初回コストは残る。301/308 キャッシュは backlog 起票）。
- `Cache-Control: no-store` が無い（`private` は私的 UA キャッシュなので**保存可**・RFC 9111 §3）。
- `Vary` ヘッダが無いか、値が `Accept-Encoding` のみ（我々の送出ヘッダは固定なので他の Vary は照合不能——`Vary: Cookie` 等を誤共有しないため保存しない）。
- body が `MAX_CACHE_ENTRY_BYTES` 以下。

**freshness**（RFC 9111 §4.2 のサブセット）:

- lifetime＝`Cache-Control: max-age`（`s-maxage` は無視・共有キャッシュ向け）＞ `Expires - Date`（Date 欠落時は保存時刻で代用）＞ heuristic の優先順。日付は RFC 9110 §5.6.7 の 3 形式（IMF-fixdate・rfc850・asctime）だけを受け、名前の大小文字だけは区別しない。不正な `Expires` は過去として扱う（RFC 9111 §5.3。Cookie の日付の寛容な解析は使わない）。`max-age` などの delta-seconds は数字だけを受け、桁あふれは 2^31 に丸める（§1.2.2・T-19）。
- heuristic（明示が無く `Last-Modified` がある場合）: `(Date - Last-Modified) × 10%`・上限 `HEURISTIC_MAX_SECS = 24h`（慣行値）。**query 付き URL には heuristic を適用しない**（動的リソースの誤キャッシュ防護・明示 freshness のみ）。
- age＝`(now - stored_at) + initial_age`（initial_age＝max(受け取った時刻 − `Date`, `Age`)＝RFC 9111 §4.2.3 の corrected_initial_age。`Age` がリストなら先頭、不正なら無視。中間キャッシュ経由や古い `Date` の応答を過大に新鮮と見ない・T-19）。
- `no-cache`／`max-age=0` は保存するが**常に検証してから使う**。`must-revalidate` は stale 時の検証必須（検証がネットエラーなら stale を出さずエラー——stale-if-error は実装しない。キャッシュは「速くする」だけで結果を変えない）。注: 現実装は**全エントリ**がこの挙動（stale＝必ず検証・エラー時 stale 不使用）のため must-revalidate は恒等＝予約フィールド。stale-if-error を導入する時に判定へ配線する。

**lookup と検証**:

- fresh → ネットに出ずヒット応答を返す（hal::Response の `content_type`・`final_url` はエントリから復元）。
- stale ∧ 検証子あり → `If-None-Match`（ETag 優先）／`If-Modified-Since` を `first_hop_headers` で付与。**304** → 保存 body を使い、stored_at と freshness 関連ヘッダを 304 の値で更新。**200** → エントリ差し替え。redirect が起きたら（final≠request）条件は無意味化するのでエントリを削除し新応答をそのまま返す。
- stale ∧ 検証子なし → 通常 GET で差し替え。
- `ForceRevalidate` モード（リロード操作）: fresh でも検証を強制（`Cache-Control: no-cache` 相当の UA 挙動）。shell からの伝達は Net 実装固有の setter で行い trait は変えない（リロードはナビゲーション UI の概念で、エンジンは関知しない）。**モードの寿命はナビゲーション単位**: shell がリロードの navigate 直前に立て、navigate 完了（Frame 確定）時に shell が解除する——1 ナビゲーションはページ＋サブリソースの複数 fetch から成るため、one-shot ではサブリソースに効かない（解除もフラグ管理も navigate 境界を知る shell の責務）。

**格納（StateStore 上のレイアウト）**:

- entry: キー `cache_<url の FNV-1a 64bit hex>`（区切りに `/` を使わないのは hal-host Storage のキー字種制限 `[A-Za-z0-9_-]`＝パストラバーサル防止に合わせるため——`crates/hal-host/src/storage.rs:path_for`）。ハッシュは**既定ポート（http:80／https:443）を剥がした正規化 URL** に対して取る（urlmin は明示 `:80` を保持して表示するため、正規化しないと同一リソースが重複エントリになる）。値＝テキストヘッダ部（書式バージョン・完全 URL（hash 衝突照合用。不一致なら miss 扱いで上書き）・stored_at・initial_age・status・content_type・etag・last_modified・計算済み lifetime）＋空行＋body バイト列。
- index: キー `cache_index`。1 行 1 エントリ（hash・サイズ・last_access）。eviction 判定（合計 > `MAX_CACHE_TOTAL_BYTES` で last_access 最古から `remove`）と起動時の全容把握に使う。index と entry の不整合（片方欠落・parse 不能）は該当エントリ破棄で自己修復（キャッシュは失っても正しさに影響しない）。
- put の頻度: エントリ保存時に entry＋index を各 1 put。ヒット時の last_access 更新も index を 1 put（blob は数十 KiB 上限で軽量）。

### 5.7 HAL への波及 [2026-12-5-http-state]

🔗依存: hal-boundary（trait 契約の変更を伴う）

- **`Storage::remove(&mut self, key)` を追加**（キャッシュ eviction に必須）。writer/reader 同時配線の規律（[`DEVELOPMENT §4`](../DEVELOPMENT.md)）に従い、hal-host 実装（fs の unlink）と呼び手（fetchmin adapter）を同 commit で配線する。契約表は §2。
- **Storage・Clock の呼び手が「shell のみ」から「shell＋Net 実装」に広がる**——§1 の記述はこれを反映済み（Net 実装は HAL 実装層そのものなので、hal-host 内で std::fs / SystemTime を直接使うのは従来どおり逆流でない。rustls TimeProvider の先例＝[`roadmap/02 §JNI 境界`](../roadmap/02_android_port.md)）。
- **Net 実装は内部可変性を持つ**: `Net::fetch(&self)` の面を変えないため、jar・キャッシュ index・dirty フラグは `core::cell::RefCell` で包む。ホストは単一イベントループ・Android は単一 engine thread の契約（[`roadmap/02 §JNI 境界`](../roadmap/02_android_port.md)）で、並行アクセスは構造的に無い。
- **hal-host の構築時注入**: `HostNet` は構築時に StateStore（プロファイルディレクトリ由来の `hal::Storage` adapter）を受け取る——現行の引数なしコンストラクタ（`crates/hal-host/src/net.rs`）からのシグネチャ変更で、shell-host が起動時に渡す（Android 側の `create` 引数追加と対称）。
- **hal-android への波及**（正準は [`roadmap/02`](../roadmap/02_android_port.md)）: ①AndroidNet の fetch が `fetchmin::fetch` 経由になる ②Storage 実装（アプリ内部ストレージのファイル・libc open/read/write/unlink）が前倒しで必要になり、`create` にプロファイルディレクトリパス（UTF-8 byte[]・Java の `getFilesDir()` から）を渡す引数が増える ③jar 最悪 2.4MiB＋キャッシュは読み時 1 エントリぶんのみで、メモリ試算への影響は軽微。

#### 5.7.1 as-built（closure `android-http-state`・2026-08-29・実機検証済） [2026-12-5-android-http-state]

実装記録は [`implement/34`](../../implement/34_android_http_state_plan.md)。**当初 follow-up 名 `policy-store-android` が想定した
「Java(SharedPreferences) 永続層＋per-site マッチングの Java 移植」は採らなかった**——cookie 受理規則・cache
freshness・egress 分類はすべて既に no_std 純粋計算（fetchmin）で存在し、移植すべきは byte 読み書きだけだから
（鉄律の実践。Java は UI だけを持つ）。

- **永続化の共有機構＝新 core crate `storemin`**（no_std・依存ゼロ）: キー字種契約・atomic 置換
  （temp write→rename）・起動時 temp GC の述語・temp 名採番を**一箇所**に置き、`RawFs` trait（read/
  write_file/rename/unlink/list）だけを OS 実装（hal-host=`std::fs` / hal-android=libc）に残す。
  §4.1-4 のバグ族は「壊れ方が OS に依らない」ため、実装ごとに書くと必ず分岐・退行する。
- **durability の宣言（3 段）**: `RawFs::write_file` の契約に **fsync 相当**を含める（遅延割り当て下で
  rename 後に本体が 0 長＝cookie jar 全損を防ぐ）。crash consistency は rename atomicity・**親 dir の
  fsync は非目標**（rename が失われても「旧完全」で保証を破らない）。**再生成可能なデータ
  （キャッシュ本体と index）は fsync しない**（`StateStore::put_volatile`／`KeyStore::put_fast`＝
  いずれも既定は安全側へ委譲）——cache の put は 1 ナビゲーションでサブリソースぶん走り、
  blit も担う単一 engine スレッドを直列に塞ぐため。∴ fsync は **cookie/policy 変更時のみ**。
- **`AndroidStorage`**（`crates/hal-android/src/storage.rs`）: libc で `RawFs` を実装し
  `hal::Storage`＋`fetchmin::StateStore` の 2 面を提供。state は `<filesDir>/state`。
  `new` は mkdir 後に **書き込みプローブ**（`KeyStore::probe`＝write→read→unlink・temp 名で行う）を
  行う——mkdir 成功でも書けなければ cookie/cache が silently ineffective になるため。失敗の扱いは
  errno で分ける: **資源枯渇（ENOSPC/EDQUOT）は継続**（永続なしで閲覧は可・空きが戻れば復帰）・
  設定/権限起因は `None` で fail-fast（ブラウザが起動しない方が重い故障になるケースを避ける）。
  libc は macOS/Linux でも同一 API ゆえ**全ターゲットでコンパイルし、ホストで実ファイル I/O を単体テスト**する。
- **`AndroidNet`**: 状態層（jar・cache・egress policy・force_revalidate）を内包し `fetchmin::fetch` 経由。
  永続先は構築時注入（`create(fontTtf, filesDirUtf8)`・不正は fail-fast でハンドル 0）。
- **Android の egress**: 本 closure 時点では常時 `interactive=false`（同意 UI 不在）だったが、
  **closure `egress-consent-android`（2026-08-29）で top-level は対話 gate になった**
  （`Session` が `arm_egress_gate` で top-level URL をアンカーし、cross-site 追跡 redirect で停止して
  同意ページを出す）。サブリソースは従来どおり非対話 silent strip。silent strip は観測点が無いと
  enforce の有無を確認できないため、`EgressGuard` に **strip カウンタ＋`take_stripped`** を additive に
  足し logcat `egress_strip=N` に出す。
- **リロード導線（⟳）を同 closure に含めた**: キャッシュを入れてリロードが無いと、fresh な誤エントリを
  掴んだときアプリのデータ削除しか回復手段が無い。JNI `reload` はフラグの寿命を native 1 コールに閉じる
  （`Session::navigate_reload`）＝Java に setter を出さないので「戻し忘れで以後ずっと no-cache」が起きない。
- **net ログは保持せず logcat 1 行**（Network タブ＝reader は後続 closure ゆえ writer-only skew を作らない）。
- 実機（KYV43/API25）で cookie 送出・`disp=cache-hit`（wire 不発）・条件付き GET・`egress_strip=1` かつ
  cross-site 先で cookie/`utm_source` 消失・**プロセス kill 跨ぎの cookie 永続**を実測（[`implement/34 §5.1`](../../implement/34_android_http_state_plan.md)）。

### 5.8 稼働に効く値（定数・一元宣言） [2026-12-5-http-state]

| 定数 | 値 | 根拠 |
|---|---|---|
| `MAX_COOKIE_BYTES` | 4096 | RFC 6265 §6.1 の下限要求 |
| `MAX_COOKIES_PER_DOMAIN` | 50 | RFC 6265 §6.1 |
| `MAX_COOKIES_TOTAL` | 600 | 最悪 2.4MiB＝レガシー機 heap への配慮（RFC 推奨 3000 から意図的縮小） |
| `MAX_CACHE_ENTRY_BYTES` | 4MiB | 巨大 body でストレージを食い潰さない（超過は保存しないだけ） |
| `MAX_CACHE_TOTAL_BYTES` | 16MiB | レガシー機の内部ストレージ配慮 |
| `HEURISTIC_FRACTION` | 10% | RFC 9111 §4.2.2 の例示値・業界慣行 |
| `HEURISTIC_MAX_SECS` | 86400（24h） | 慣行値（無制限 heuristic の防止） |


## 6. サイトごとのポリシーと送出リクエストの制御 [2026-12-5-site-policy][2026-12-5-request-spec][2026-12-5-forms-referer]

> 昇格 2026-12-05（旧 roadmap/21・23 の実装済み部分・T-14）。設計時の案の比較と議論の全文は commit `64ef39c` 時点の `docs/design/roadmap/21_site_policy.md`・`23_request_spec.md`。実装記録は [`implement/25`](../../implement/25_autofetch_policy_plan.md)（自動取得）・[`29`](../../implement/29_net_inspector_plan.md)（通信ログ）・[`30`](../../implement/30_egress_consent_plan.md)（egress 同意）・[`31`](../../implement/31_cookie_policy_plan.md)（cookie ポリシー）・[`32`](../../implement/32_request_spec_forward_plan.md)・[`33`](../../implement/33_request_spec_forward_enforce_plan.md)（編集して再送）・[`35`](../../implement/35_egress_consent_android_plan.md)・[`36`](../../implement/36_android_diagnostics_plan.md)（Android）。未実装の残りは [`roadmap/04_backlog`](../roadmap/04_backlog.md) の「サイトごとの制御の残り」行。

[`DEVELOPMENT §1.2②`](../DEVELOPMENT.md)「制御はユーザー・細粒度」の実装。cookie・redirect・送出リクエストの扱いを、サイトごとにユーザーが決められるようにする。

### 6.1 置き場所 — trait を広げずに文脈を持ち込む [2026-12-5-site-policy]

- `hal::Net::fetch(url)` は URL 以外の文脈を持たない。first-party 文脈（top-level か・どのページからか）を trait に入れると engine の改変が波及する（§5.5 が SameSite を保留したのと同じ理由）。∴ **ポリシーの評価は no_std の純ロジック（`fetchmin::policy`）、状態・永続・UI は shell と Net 実装**に置き、engine は変えない。
- shell が Net 実装を具象型で持ち、**inherent メソッドで内状態を駆動する**（`set_force_revalidate` と同じ型）: `set_cookie_policy`・`set_egress_policy`・`set_egress_once`・`arm_egress_gate`・`take_pending_request`・`fetch_spec`・`request_log`。両 Net 実装はこれらを `fetchmin::NetState` へ委譲するだけ（[`00 §3.1`](00_overview.md)）。
- **trait 面の変更は `NetError::EgressBlocked` の 1 variant だけ**（Copy・payload なし）。engine はこれを `LoadError::Net` として素通しする。2026-12-12 にフォームと Referer のため `Net::fetch_from`・`fetch_request`（既定の実装つき）を足した（§6.6・user が T-28-3 で事後承認）。

### 6.2 cookie のサイトごとの可否 [2026-12-5-site-policy]

- `CookiePolicy` は `Allow`（既定・従来どおり）／`Deny`／`SessionOnly`。キーは **request host の完全一致**。
- enforce 点は `fetchmin::Jar` の送出（`cookie_header`）と受理（`store_from`）の前段。`Deny` は送らず受け取らない。`SessionOnly` は将来の期限を持つ cookie を session cookie に落とす（削除の指示は従う）。
- 永続は fetchmin の `StateStore`（`COOKIE_POLICY_KEY`）。操作 UI は内部ページ `about:cookies`（両 shell 共通・`pagemin`）。

- **送る Cookie を 1 つずつ選ぶ**（2026-12-12・T-38・user の裁定）: `about:cookies` の保管中の Cookie に「送らない」「送る」（`about:cookie/withhold|send/<domain>/<name>`）。送らない Cookie は `Jar` がどの要求にも付けない（リンク・redirect・meta refresh・サブリソース）。about:network の再送（`fetch_spec`）も、記録した時点の写しから、通常の取得でも送らない Cookie（送らないにした Cookie・Deny の host への Cookie）を外して送る（同じ名前・値で送らないにしていない Cookie は残す。利用者が書いた header は触らない）。鍵は Cookie の (domain, name)＝Jar の照合と同じ鍵で、同じ domain・名前の Cookie は path によらずまとめて選ぶ。保管と Set-Cookie による更新は続け、戻せば次の要求から付く。今は保管していない Cookie の選択（session の Cookie が再起動で消えた、など）も一覧に出して戻せる。永続は policy の blob の `\t!withhold\t<domain>\t<name>` 行（行の頭は tab＝host で始まる policy の行と混ざらない。古い版は trim して未知の token として読み飛ばすが、古い版で policy を変えると blob を書き直し、送らない選択は消える）。既定（何も選ばない）は普通のブラウザと同じ

### 6.3 egress 同意 — cross-site へ追跡データを運ぶ redirect を止める [2026-12-5-site-policy]

- **分類**（`fetchmin::policy::classify`・純関数）: redirect の各 hop を **Auto**（同じサイト内で、cookie を別ホストへ運ばず、追跡 param も無い）／**Strip**（追跡 param を外し cross-site の cookie を抑えて追う）／**Gate**（cross-site で、cookie か追跡 param を運ぶか、egress の連鎖が `EGRESS_CHAIN_MAX`＝5 を超える）に分ける。追跡 param は組み込みの固定リスト（`utm_*`・`gclid`・`fbclid` など）。
- **PSL は使わない**（§5.5）。同じサイトの判定は host の完全一致か dotted-suffix 一致で近似し、**誤りは必ず Gate 側に倒す**（`co.jp` のような複数ラベルの suffix は「余計に尋ねる」だけで、黙って通すことはない）。
- **止め方は gate-and-return**: shell が top-level ナビの直前に、`engine.load` に渡すのと **byte 同一の URL** で `arm_egress_gate` する（寿命は 1 ナビ）。その URL から始まる fetch の hop が Gate なら、httpmin の `EgressHook` が hop を止めて、送ろうとしていた `RequestSpec` を Net 実装へ預け、`NetError::EgressBlocked` が返る。shell は `take_pending_request` で回収し、同意ページを出す。
  - 却下した案: redirect ループから UI へ同期で問い合わせる（engine スレッドが UI の応答を待つ＝Android で ANR・no_std の httpmin が UI を知る）／事前のポリシーだけで対話しない（初回に「データを外して行く」を選べない）。
  - fetch の順序（本体の前に何かを取る、など）が変わっても fail-open しないよう、arm は「最初の fetch」でなく URL で結ぶ。
- **同意ページ**は内部生成の HTML と `about:egress/*` リンクの傍受（両 shell 共通・`pagemin`・Java の UI は無い）。選択肢は 5 つ: 今回だけ許可／今回だけ外して行く／常に許可／常に外して行く／やめる。「常に」は `EgressPolicy`（`Prompt` 既定・`AlwaysAllow`・`AlwaysStrip`）を宛先ごとに永続する。決定の後は**中断したナビの記録可否（履歴に積むか）を引き継いで**再ナビする。「やめる」は Android では Java が gate 前のページを再取得する（Document を保持しない＝[`01 §8`](01_engine_pipeline.md)）。
- **サブリソースは尋ねない**: 画像・CSS の redirect が Gate なら黙って Strip する。件数は `take_stripped` で数えて観測できる。
- **meta refresh の hop**（2026-12-12・T-37。[`01 §8`](01_engine_pipeline.md)）: engine は refresh の行き先を `hal::Request.redirected_from`＝中継の文書の URL つきで取りに行き、httpmin は hop 0 からそれを `prev` として分類に掛ける（新しい取得の hop 0 として素通りさせない）。分類は、refresh から始まる連鎖（行き先と、その後の redirect の全部。`EgressGuard` が取得の間だけ立てる印）を**中継の文書のリンクを押した後の移動として緩く扱う**: tracking param は外す（cross-site）が、同意ページは出さず、Cookie は SameSite の規則に任せて落とさない（宛先が `AlwaysStrip` なら従来どおり cross-site の Cookie を落とす）。代価: 302 の bounce は同意で止まるが、refresh に替えれば同意を経ない（user の裁定 2026-12-12（T-37 の節））。URL を書き換えたら、その hop にはキャッシュの検証子（ETag など）を付けない。egress の連鎖の長さの上限（`EGRESS_CHAIN_MAX`）は、緩い扱いでは同意にも Cookie の除去にもならない＝refresh の連鎖には効かない（redirect の総数の上限と、refresh の hop の数の上限 `MAX_REFRESH_HOPS`＝3 は効く）。
  - 却下した案: 302 と同じく arm した移動の中で対話にして同意ページを出す（DuckDuckGo の結果を押すたびにログイン中のサイトで同意を求める・同意の後の再ナビで `once` が refresh の hop に届かない）／非対話の Strip で Cookie を落とす（中継から入ったサイトが黙ってログアウトして見える）。裁定は user の裁定 2026-12-12（T-37 の節）

### 6.4 RequestSpec — 送るリクエストを見せて、編集して、送り直す [2026-12-5-request-spec]

- `httpmin::spec` の no_std のデータ型。1 回の送出を method（今は GET だけ）・URL・query・headers で表し、各項目に**由来**（`Intrinsic`・`Cookie`・`QueryParam`・`Conditional`・`UserEdited`。`Referer` は将来の枠）を付ける。由来があるので、UI は「親ページが焼き込んだ param」「jar 由来の cookie」を分けて見せられる。
- **wire への直列化は `build_spec` → `to_wire` の 1 か所**。未編集なら生の query をそのまま載せ（分解して組み直すと byte が変わり得る）、編集されたときだけ組み直す。**CR/LF などの wire 注入の検査は `to_wire` で毎回かける**（`UserEdited` は信頼できない入力）。非 ASCII の path・query はここでだけ percent-encode する（[`01 §7`](01_engine_pipeline.md)）。
- 操作は純関数: `strip`（egress の「外して行く」）・`apply_edit`（今の UI が使うのは `DropParamAt` と cookie の除去）・`to_curl`（外部ツールへ渡す書き出し）。
- **再送**は Net 実装の `fetch_spec(spec)`。最初の hop は spec を verbatim に送る。redirect で cross-site へ出たときは、ユーザーが外した param を付け直さない。**cookie を外した再送**（`strip`・`Edit::DropHeader("Cookie")` が `RequestSpec::omit_credentials` を立てる）は Fetch の credentials mode "omit" に当たり、same-site を含む**連鎖の全 hop で** jar の cookie を付けず、応答の Set-Cookie も jar に入れない（2026-12-12・T-27。以前は same-site の hop で jar から付け直っていた）。
- **通信ログ**: fetch ごとに `RequestRecord`（最初の hop の spec・redirect の 2 hop 目以降に実際に送った spec〔egress の strip 後・jar から付けた cookie 込み＝wire と一致〕・status・サイズ・キャッシュの別・redirect の印）を `fetchmin::NetState` に残す（上限件数は Net 実装の構築時に決め、古いものから捨てる）。内部ページ `about:network` が一覧と再送のリンク（そのまま／cookie 無しで／param を外して）を出す。

### 6.5 画像の取得のサイトごとのポリシー [2026-12-5-site-policy][2026-12-5-resource-filter]

> 旧 roadmap/21 §6（自動取得の記憶）と roadmap/22 の実装済み部分（P1 `resource-policy`・P2 のパネルと blacklist の作成 UI）。iframe・CSS・JS への拡張は未実装で [`roadmap/22`](../roadmap/22_resource_filter.md) に残る。

- **データモデル**（`shellmin::resource`・no_std の純ロジック）: サイト（host）ごとに画像モード `ImageMode`（`Placeholder` 既定／`Always`）と URL の blacklist（`Pattern` = `Exact`／`HostSuffix`／`PathPrefix`）を持つ。同じ host・path 接頭辞の `Exact` が `PROMOTE_THRESHOLD`（3）件たまると wildcard への昇格を提案する（`promotion_suggestions`）。
- **取得**: engine は画像の候補を取得せずに列挙する（`Engine::image_manifest`＝[`01 §8`](01_engine_pipeline.md)）。`Always` のサイトでは、着地したら shell が blacklist に当たらない候補だけを取得する。ユーザーが明示した「全取得」（host の Cmd+I・Android のパネル）も blacklist を守る（`shellmin::load_all_explicit`・`load_images_explicit`）。blacklist を覆すのは 1 枚ずつのタップ取得だけ（両 shell 同じ。2026-12-12・T-11）。
- **永続**: shell の `hal::Storage`、キー `resource_policy_v1`、行指向のテキスト（`v1` 見出し＋1 行 1 事実）。旧 `autofetch_sites`・`resource_policy`（JSON）は host shell が読み戻してから移す。cookie・egress のポリシー（fetchmin の `StateStore`）とは別の store。
- **UI**: host はキー操作、Android は ≡ ボタンで開く重ね表示のパネル（画像の候補一覧・「全取得」・「常に画像取得」の切り替え・通信ログ／cookie 設定／ブックマーク／履歴への入口）。「常に画像取得」は決定リンクでなく JNI の操作 2 つ（`imageAlwaysState`・`toggleImageAlways`）で出す（決定リンクだと押した瞬間にページを離れるため）。
- **blacklist の作成**（T-11・2026-12-05）: 内部ページ `about:blocklist`（`pagemin::blocklist`＝両 shell 同じページ）。開いた時点のページを対象（`BlockSubject`＝host と画像候補の URL）として shell が控え、決定リンク `about:block/<add|remove|promote>/<idx>` の後も一覧へ戻るときは控えを使い回す（遷移で「今のページ」は一覧に替わるため）。候補をブロック（`Exact`）・一覧から外す（`remove_blacklist_at`）・昇格提案を適用（`apply_promotion`＝覆われる `Exact` を消す）。入口は host が Cmd+J、Android がパネルの「ブロック」。

### 6.6 送る要求の文脈 — Referer・Origin・SameSite・POST [2026-12-5-forms-referer]

> 昇格 2026-12-12（旧 roadmap/27 の `referer`・`forms-post`・T-28・user が T-28-3・T-28-4 の A を承認）。調査の原文・レビューの経過の全文は commit `2ef7767` 時点の `docs/design/roadmap/27_forms_referer.md` と [`docs/Task.md`](../../Task.md) T-28。フォームの engine 側は [`01 §10`](01_engine_pipeline.md)。

user 指示（2026-12-12）「ブラウザーの標準を守る。セキュリティ面は既存のブラウザ（Chromium・Ladybird）を参考にしてよい。軽量かつセキュリティ機能を備えたブラウザに」。

**要求の文脈**: `hal::Request{url, initiator, top_level, post, redirected_from}`（`redirected_from`＝文書が起こした自動の移動の元＝meta refresh の中継の文書。§6.3）。`initiator` は要求を起こした文書の最終 URL（ページの中のリンク・フォームの移動、文書の CSS・画像）。アドレスバー・ブックマーク・履歴・戻る・再読み込み・egress 同意の後の再開は `None`（文書の無い移動）。shell は押したときの文書（`Document.serial`）が今も表示中のときだけ `initiator` を付け、エラーページ・同意ページの上からは付けない。CSS・画像は `top_level=false`。httpmin は `FetchOptions` の `method`・`body`・`initiator`・`top_level`・`referer` で受け、redirect の**各 hop で**判定し直す。

**Referer**（`fetchmin::RefererPolicy`）: 一般のブラウザの既定（`strict-origin-when-cross-origin`・W3C Referrer Policy §3）より常に少なく送る。ページの `Referrer-Policy`・`<meta name=referrer>` は読まない（読むなら「より絞る」向きだけ）。値は `Source::Referer` の見出しとして spec に載る（`about:network` に見える）。

| 要求の宛先（その hop の URL） | 送るもの |
|---|---|
| 同じ origin | 参照元の URL（fragment・userinfo を除く） |
| 同じサイトの別 origin | 参照元の origin だけ |
| 別サイト | 送らない |
| 参照元が https で宛先が http | 送らない |

**POST・Origin・SameSite**（調べた標準と実装は 2026-12-12 時点の原文）:

| 項目 | 標準・実装 | この browser の形 |
|---|---|---|
| 送る形 | HTML §4.10.22.3: http(s)×POST は "Submit as entity body"、urlencoded は UTF-8・MIME は `application/x-www-form-urlencoded`（charset なし） | 同じ。multipart・text/plain・ファイルは送らない（[`01 §10`](01_engine_pipeline.md)） |
| redirect | Fetch §4.5 step 12: 301/302 の POST・303 の GET/HEAD 以外は GET にし body を null・request-body-header を外す。307/308 は保つ | 同じ（Content-Length も外れる） |
| Origin | Fetch §3.2: GET/HEAD 以外の各 hop に付ける。referrer policy が strict-origin-when-cross-origin なら https→非 https で `null`。redirect-tainted origin（ある URL の origin が直前と違い、要求の origin も直前と違う）なら `null` | 同じ。文書が無い・http(s) でないときも `null` |
| SameSite の受け取り | RFC 6265bis-22 §5.7 step 17: 属性が無い・未知は "Default"（Lax 相当）。step 19: `None` は Secure でなければ捨てる。step 20: 別サイトの要求で、トップレベルの移動でない応答の `None` 以外は受け取らない | 同じ |
| SameSite の送出 | RFC 6265bis §5.8.3: 別サイトの要求に Strict は送らない。Lax・Default は安全な method かつトップレベルの移動のときだけ。Ladybird の `cookie_matches_url`（LibHTTP/Cookie/Cookie.cpp）も同じ形 | 同じ（`fetchmin::Jar::header_for_ctx`） |
| 同じサイトの判定 | RFC 6265bis §5.2・HTML「same site」（scheme を含む）。Fetch §3.1.3: 移動を起こした文書が別サイトなら別サイト・redirect の途中で別サイトを通ったら以後も別サイト | `initiator` と各 hop の URL を scheme つきで比べ、一度別サイトを通ったら以後も別サイト。文書の無い移動は同じサイト扱い。PSL を持たない近似（`urlmin::same_site`）で、兄弟のサブドメインは別サイト＝サブドメインをまたぐログインのフォームに Lax・Strict の Cookie が付かない（安全側の誤り）。egress・Referer の同じサイトは scheme を見ない |
| Lax+POST | Chromium の 2 分以内の Cookie を別サイトの POST に送る緩和は、RFC 6265bis §8.8.6 が一時措置とする | **入れない** |
| https→http | 一般のブラウザは https の文書から http へ送るフォームを警告する（mixed form） | 確認の UI が無いので、https の文書から http への POST は送らない。POST のまま https から非 https への redirect も止める（`Io`）。GET の送信は送る |
| キャッシュ | RFC 9111 §4.4: 安全でない method の成功応答は、その URL の保存を無効にする | POST はキャッシュを引かず・保存せず、成功（2xx・3xx）でその URL の項目を消す |
| 戻る・再読み込み | HTML §7.4.5: 再送は allowPOST のときだけ・確認の UI は規定しない | POST の結果（`post_result`）へ戻る・再読み込みするときは再送せず、黙った GET もせず、「フォームの送信の結果」を出す。host は Document を履歴に保持するので戻るは描き直すだけ・再読み込みの知らせは overlay（戻ると結果の本文）。Android は文書の印を Java の戻るの履歴が 1 件ごとに持ち（`BrowserApp.BackEntry`）、戻る・⟳・同意の取り消しの復帰で `showPostNotice`（表示を置き換える） |
| 残さない | — | body は `RequestSpec`・通信ログ（`about:network` は method と Content-Length だけ・再送のリンクを出さない・curl は `-X POST` で body なし）・logcat・キャッシュに残さない。POST の spec の再送（`fetch_spec`）は断る。Android は body を Session の中だけに置き、Java へ渡さない（ほかの移動の入口と `dropPendingPost` で捨てる） |
| egress 同意 | §6.3 | POST では gate を arm しない（同意からの再ナビは GET になり body を失う）。redirect の別サイトの hop は非対話の Strip 側（Cookie を落とす・追跡パラメータを外す） |

## 参考文献

- rustls（TLS 実装は Rust・暗号 provider は要選定）: <https://github.com/rustls/rustls>
- softbuffer（CPU フレームバッファの窓表示）: <https://github.com/rust-windowing/softbuffer>
- RFC 6265（HTTP State Management——Cookie の受理・送出・上限）: <https://www.rfc-editor.org/rfc/rfc6265>
- RFC 6265bis draft（Secure 保護・SameSite の原典）: <https://datatracker.ietf.org/doc/draft-ietf-httpbis-rfc6265bis/>
- RFC 9111（HTTP Caching——freshness・検証・Vary）: <https://www.rfc-editor.org/rfc/rfc9111>
- RFC 9110 §8.8（検証子 ETag/Last-Modified）: <https://www.rfc-editor.org/rfc/rfc9110#section-8.8>
- Public Suffix List（不採用の対象）: <https://publicsuffix.org/>
- Netscape cookies.txt 書式（永続化書式の先例）: <https://curl.se/docs/http-cookies.html>
- devtools の先例（Copy as cURL・Edit and Resend）と uBlock Origin（<https://github.com/gorhill/uBlock>・版は [`docs/reference/README.md`](../../reference/README.md)＝ユーザーの参照素材・フィルタとブロックの意匠。§6.4 と [`roadmap/22`](../roadmap/22_resource_filter.md) の参考）
