# HAL 契約 — OS 依存の境界 [2026-7-16-index]

> 状態: 実3 検証済 · 最終更新: 2026-12-05 · SoT: このdoc（ホスト実装と HTTP 状態層〔§5・Android 配線を含む〕まで検証済。Android 実装の残りは roadmap/02 で育成中）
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
| `Net` | `fetch(url) -> Result<Response>`。Response ＝ 本文バイト列＋**最終 URL**（リダイレクト後）＋Content-Type。Error 型は DNS/接続/TLS/timeout を区別する | ページ・外部 CSS の取得。最終 URL は相対リンク解決の基底に必須 |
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
- **意味論の変化を 1 点宣言**: timeout が ureq の `timeout_global`（全体デッドライン）から syscall 単位のアイドルタイムアウト（15s）へ変わる——Android 経路と同じ意味論に揃う。slow-drip に切れない問題は既起票の backlog「fetch の全体デッドライン」に一本化する（本 closure では解かない。backlog 行の記述は本 doc 起票時に更新済み）。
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

いずれも「JS 無し・フォーム POST 無し・単一ユーザの閲覧専用ブラウザ」という現段階の攻撃面に対する判断。**フォーム対応（POST）を入れる時が再訪の期限**——その時点で CSRF が現実化する。

- **Public Suffix List 不採用**: PSL は数百 KiB・更新運用が要り、no_std 同梱はコスト過大。リスク＝`co.jp` 等のマルチラベル suffix への Domain 指定（スーパークッキー）を拒否できず、同 suffix 配下サイト間で Cookie が漏れ得る。TLD 直指定拒否（§5.4）で最悪ケースだけ塞ぐ。backlog 起票（PSL の縮約版同梱）。
- **SameSite を判定に使わない**: 正しく判定するには fetch に「first-party サイト」文脈が要り、`Net::fetch(url)` の trait 面変更（＝エンジン改変）が波及する。JS・フォーム無しの現状、cross-site 攻撃面は `<img>` 経由の GET CSRF 程度で、GET で状態変更するサーバ側設計は元々 RFC 違反。属性は保存済みなので、フォーム対応時に判定を追加する（backlog 起票）。
- **third-party Cookie を区別しない**: 同上の理由で fetch に文脈が無く、サブリソース（他ドメインの CSS・画像）応答の Set-Cookie も受理する。実害はトラッキングされ得ること（機能は壊れない）。SameSite 判定と同じ backlog で扱う。
- HttpOnly は JS が無いため実質常時満たされる（属性は保存し将来に備える）。

### 5.6 HTTP キャッシュ設計（RFC 9111 サブセット・私的 UA キャッシュ） [2026-12-5-http-state]

**保存条件**（すべて満たす時のみ）:

- メソッド GET・status 200・**redirect を経ていない**（`final_url == リクエスト URL`）。redirect チェーンの hop 別キャッシュは複雑度に見合わず、原 URL キーで最終応答を持つと「302 の行き先変更」がフレッシュ期間中反映されない誤りを生む——保存しないのが正しさ側の単純化（http→https 恒久 redirect の初回コストは残る。301/308 キャッシュは backlog 起票）。
- `Cache-Control: no-store` が無い（`private` は私的 UA キャッシュなので**保存可**・RFC 9111 §3）。
- `Vary` ヘッダが無いか、値が `Accept-Encoding` のみ（我々の送出ヘッダは固定なので他の Vary は照合不能——`Vary: Cookie` 等を誤共有しないため保存しない）。
- body が `MAX_CACHE_ENTRY_BYTES` 以下。

**freshness**（RFC 9111 §4.2 のサブセット）:

- lifetime＝`Cache-Control: max-age`（`s-maxage` は無視・共有キャッシュ向け）＞ `Expires - Date`（Date 欠落時は保存時刻で代用）＞ heuristic の優先順。
- heuristic（明示が無く `Last-Modified` がある場合）: `(Date - Last-Modified) × 10%`・上限 `HEURISTIC_MAX_SECS = 24h`（慣行値）。**query 付き URL には heuristic を適用しない**（動的リソースの誤キャッシュ防護・明示 freshness のみ）。
- age＝`(now - stored_at) + initial_age`（initial_age＝応答 `Age` ヘッダ値、無ければ 0。中間キャッシュ経由の過大フレッシュ判定を防ぐ）。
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


## 参考文献

- rustls（TLS 実装は Rust・暗号 provider は要選定）: <https://github.com/rustls/rustls>
- softbuffer（CPU フレームバッファの窓表示）: <https://github.com/rust-windowing/softbuffer>
- RFC 6265（HTTP State Management——Cookie の受理・送出・上限）: <https://www.rfc-editor.org/rfc/rfc6265>
- RFC 6265bis draft（Secure 保護・SameSite の原典）: <https://datatracker.ietf.org/doc/draft-ietf-httpbis-rfc6265bis/>
- RFC 9111（HTTP Caching——freshness・検証・Vary）: <https://www.rfc-editor.org/rfc/rfc9111>
- RFC 9110 §8.8（検証子 ETag/Last-Modified）: <https://www.rfc-editor.org/rfc/rfc9110#section-8.8>
- Public Suffix List（不採用の対象）: <https://publicsuffix.org/>
- Netscape cookies.txt 書式（永続化書式の先例）: <https://curl.se/docs/http-cookies.html>
