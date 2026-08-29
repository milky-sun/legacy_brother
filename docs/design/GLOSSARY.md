# 用語・closure 台帳

> **これは何か**: 設計の「closure（設計スレッドの単位）」名と主要用語の**正準台帳**。設計日タグ（[`DEVELOPMENT §2.5.1`](DEVELOPMENT.md)）の closure 名はここを唯一の正とする。
> **何をする**: closure 名の一覧・出自・意味を固定し、表記ゆれを防ぐ。命名規約を定める。
> **何をしない**: 設計内容そのものは持たない（各 doc が正）。ここは名前と対応の索引に徹する。
> 台帳は index 扱い＝状態行・設計日タグの対象外。

## 1. closure 台帳（正準）

closure＝「独立して収束させたい設計のまとまり」。名は意味を持つ kebab-case。

| closure | 出自 / 主な在処 | 一言 |
|---|---|---|
| `render-pipeline` | [`architecture/01`](architecture/01_engine_pipeline.md)・crates/{dom,html,css,style,layout,paint,engine} | HTML→RGBA の自作パイプライン（パース〜スタイル〜レイアウト〜描画） |
| `hal-boundary` | [`architecture/02`](architecture/02_hal_contract.md)・crates/{hal,hal-host} | OS 依存を閉じ込める trait 境界（Net/Storage/Clock/FontProvider） |
| `url-resolution` | [`architecture/01 §URL 解決`](architecture/01_engine_pipeline.md)・crates/urlmin | no_std の最小 URL 型・相対→絶対解決 |
| `cjk-text` | [`architecture/01 §テキストとフォント`](architecture/01_engine_pipeline.md) | CJK（中日）一級市民（HAL の CJK フォント注入・CJK 文字単位折り返し。韓国語/地域別字形は精緻化＝正典 [`DEVELOPMENT §1.2`](DEVELOPMENT.md)） |
| `nav-shell` | crates/shell-host・[`implement/07`](../implement/07_stage7_engine_shell.md)〜[`09`](../implement/09_mvp_verification.md)・[`architecture/01 §engine API`](architecture/01_engine_pipeline.md)（overlay reload の履歴契約） | ウィンドウ・ナビゲーション・ブックマーク/履歴・スクロール（実3） |
| `android-port` | [`roadmap/02`](roadmap/02_android_port.md) | Android 4 移植（Java+JNI・rustls 同梱・Surface） |
| `video-overlay` | [`roadmap/03`](roadmap/03_video.md) | 動画のプラットフォームサーフェス合成 |
| `images` | [`architecture/01 §レイアウト/§描画/§engine API`](architecture/01_engine_pipeline.md)・crates/imagedec | `<img>` 表示（load 段取得・zune 委譲デコード・置換インライン） |
| `http-state` | [`roadmap/06`](roadmap/06_http_state.md)・crates/{fetchmin,storemin} | Cookie＋HTTP キャッシュの状態層（fetchmin・hal-host の httpmin 一本化を含む）。永続の共有機構＝`storemin`・Android 配線は closure `android-http-state` |
| `charset-decode` | [`architecture/01 §HTML パース契約`](architecture/01_engine_pipeline.md)・crates/charsetmin | 入力バイト列の charset 検出（BOM/ヘッダ/meta）と Shift_JIS/EUC-JP・BOM 付き UTF-16→UTF-8 デコード |
| `inline-style` | [`architecture/01 §CSS とスタイル解決`](architecture/01_engine_pipeline.md)・crates/{css,style} | `style` 属性を author 最優先（origin=2）でカスケードに注入 |
| `table-layout` | [`architecture/01 §レイアウト`](architecture/01_engine_pipeline.md)・crates/layout | `<table>` の格子配置（行×列・fixed 風列幅・colspan・セル箱） |
| `table-rowspan` | [`architecture/01 §レイアウト`](architecture/01_engine_pipeline.md)・crates/layout | `rowspan`（縦結合）＝グリッド占有追跡・行高 growth・残行数クランプ |
| `table-borders` | [`architecture/01 §CSS/§レイアウト`](architecture/01_engine_pipeline.md)・crates/{style,layout} | テーブル罫線（`<table border>` hint＋`border-collapse:collapse` の二重罫線 1 本化） |
| `kinsoku` | [`architecture/01 §レイアウト`](architecture/01_engine_pipeline.md)・crates/layout | 日本語組版の行頭/行末禁則（ぶら下げ・追い出し） |
| `url-hygiene` | [`architecture/01 §URL 解決`](architecture/01_engine_pipeline.md)・crates/urlmin | URL 入力衛生（制御文字の除去/percent-encode・CRLF 注入無害化） |
| `in-page-anchor` | [`architecture/01 §URL 解決/§engine API`](architecture/01_engine_pipeline.md)・crates/{engine,shell-host,hal-android}・android/ | 同一ページ `#anchor` スクロール（`LinkArea.anchor_y`）。Android UI＝実スクロール配線（[`implement/24`](../implement/24_anchor_android_plan.md)・2026-07-22・device 検証済＝hit_anchor/scrollTo） |
| `lazy-resources` | [`roadmap/20`](roadmap/20_lazy_resources.md)・crates/{engine,shell-host,hal-android}・android/ | 遅延リソース読込（img を既定 placeholder＋caption・ユーザークリックで取得・DEVELOPMENT §1.2① fetch-minimal の実装）。Android 配線＝tap-to-load（[`implement/23`](../implement/23_lazy_image_android_plan.md)・2026-07-22・device 検証済） |
| `threat-hardening` | [`roadmap/19`](roadmap/19_threat_hardening.md) | サイト側妨害への設計耐性（fuchrome カタログ対応・資源バジェット＝tokenizer のトークン数/タグ属性数上限〔生バイトは httpmin `MAX_BODY_BYTES`〕・spec カバレッジ方針・設計哲学） |
| `site-policy` | [`roadmap/21`](roadmap/21_site_policy.md) | 細粒度ポリシー層（cookie/egress/自動取得の per-site ユーザー制御。egress 同意＝redirect gate-and-return。設計＋独立レビュー APPROVE 済＝2026-07-22。実装 phasing＝autofetch-policy／cookie-policy／egress-consent） |
| `autofetch-policy` | [`roadmap/21 §6`](roadmap/21_site_policy.md)・[`implement/25`](../implement/25_autofetch_policy_plan.md)・crates/shell-host | site-policy phasing ①＝全画像取得の per-site 記憶（host キー・navigate 自動発火・Cmd+I/Cmd+Shift+I）。host 実装済（2026-07-22・engine 無改変）・Android UI は follow-up。resource-filter に発展的に統合予定 |
| `resource-filter` | [`roadmap/22`](roadmap/22_resource_filter.md) | per-site の種別ごとリソース取得ゲート（候補 manifest＋URL blacklist＋wildcard 昇格＋Android overlay パネル・app_icon）。roadmap/21 auto-fetch 軸の具体化。設計＋独立レビュー APPROVE 済＝2026-07-22。phasing＝resource-policy／policy-panel／forward（iframe/CSS ゲート/Network/JS ステッパー） |
| `request-spec` | [`roadmap/23`](roadmap/23_request_spec.md) | 編集可能リクエスト記述子（送出リクエストを由来タグ付きで明示・編集・再送・エクスポート＝curl 等で third-party DL へ委譲）。httpmin を wire inline 構築→データ先行 RequestSpec へ。egress(21§5)/net-inspector(22)を統合。設計＋独立レビュー APPROVE 済＝2026-07-22。phasing＝request-spec-core／net-inspector／egress spec 化 |
| `net-inspector` | [`roadmap/23 §4.3/§7.2`](roadmap/23_request_spec.md)・[`roadmap/22 §7.3`](roadmap/22_resource_filter.md)・[`implement/29`](../implement/29_net_inspector_plan.md)・crates/{httpmin,fetchmin,hal-host,shell-host} | request-spec phasing ②＝各 fetch の RequestSpec＋応答サマリを Net 実装内にログし shell が getter で読む。host 実装済（2026-07-22・httpmin SpecObserver フック＋fetchmin RequestRecord＋HostNet getter＋about:network dogfood・engine/hal trait 無改変・独立設計/コードレビュー APPROVE with minor→回収）。編集/再送/エクスポート実行と Android Network タブは後続 |
| `egress-consent` | [`roadmap/21 §5`](roadmap/21_site_policy.md)・[`roadmap/23 §7.3`](roadmap/23_request_spec.md)・[`implement/30`](../implement/30_egress_consent_plan.md)・crates/{httpmin,fetchmin,hal,hal-host,hal-android,shell-host} | site-policy phasing ③＝redirect が cross-site へ追跡データ（cookie/tracking param）を運ぶとき top-level は停止提示（go/strip/常に許可/常に strip/やめる）・サブリソースは silent strip。host 実装済（2026-07-22・httpmin EgressHook＋FetchError::EgressBlocked〔side-channel・戻り契約 2 値化せず〕＋fetchmin::policy 純ロジック〔PSL 不採用デグレード＝誤分類は必ず Gate 側〕＋EgressGuard＋hal NetError::EgressBlocked＋HostNet arm/take_pending_request/set_egress_policy/once＋shell 同意 overlay/about:egress 傍受。engine 無改変・hal::Net trait 不変・406 緑・独立設計/コードレビュー APPROVE〔設計 Major-1 統一再ナビで cookie 抑止・コード Nit 2 のみ〕）。**Android enforce は closure `android-http-state` で配線済**（2026-08-29・ただし常時非対話 strip＝同意 overlay は `egress-consent-android` 待ち）・編集付き再送は後続 |
| `request-spec-forward` | [`roadmap/23 §4.4/§7.4`](roadmap/23_request_spec.md)・[`implement/32`](../implement/32_request_spec_forward_plan.md)・crates/{httpmin,fetchmin,hal-host,shell-host} | request-spec phasing ④＝ログ済みリクエストを drop/strip 編集して**再送**（`fetch_spec`）。host 実装済（2026-07-23・httpmin `FetchOptions.initial_spec`〔hop0 override・additive・None で既定不変〕＋fetchmin `fetch_spec`〔cache 迂回・Conditional 除去〕＋HostNet inherent `fetch_spec`＋shell `about:request/<action>/<idx>` 傍受〔resend/nocookie/noparams/dropparam〕・network_page 再送リンク＋redirect 開示警告。engine/hal trait/hal-android 差分ゼロ〔fetchmin/hal-host/shell＋httpmin additive で完結〕・434 緑・独立設計/コードレビュー APPROVE〔設計 Major-1＝strip 再送が redirect で cookie 再付与＝開示警告で塞ぐ・コード Minor 2 回収〕）。任意値 Set 編集・POST・共有インテント・Referer 実送・再送結果描画は範囲外（Android パネル/trait 変更依存） |
| `request-spec-forward-enforce` | [`roadmap/23 §7.4`](roadmap/23_request_spec.md)・[`implement/33`](../implement/33_request_spec_forward_enforce_plan.md)・crates/{httpmin,fetchmin,hal-host,shell-host} | request-spec-forward follow-up (1)(2)＝strip 再送の redirect 後続 hop 再付与を **開示から enforce へ格上げ**＋位置指定 param 削除。host 実装済（2026-07-23・fetchmin `fetch_spec` に `egress` 引数追加→`FetchOptions.egress` 配線・HostNet `fetch_spec` 内で `interactive=false` 設定して guard を渡す＝cross-site 追跡 redirect の cookie/tracking を実 Strip〔Stop 不発＝再入 gate 不要〕・httpmin `Edit::DropParamAt(index)`〔範囲外 no-op〕・`ResendKind::DropParamAt` 改名・network_page 開示 note を実態へ〔原則 egress guard 抑止・AlwaysAllow 除外 hedge・same-site 再付与〕。engine/hal trait/hal-android 差分ゼロ〔httpmin は spec.rs のみ・fetch 経路無改変〕・442 緑・独立設計 APPROVE with minor〔Major=note hedge 回収〕/コードレビュー APPROVE〔Blocker/Major/Minor 0・Nit 1 回収〕）。**残（follow-up）**: same-site 再付与の enforce・net-inspector の後続 hop spec ログ化(3)・`Edit::DropParamAt` の debug_assert/bleed 回帰テスト |
| `egress-consent-android` | [`roadmap/21 §5`](roadmap/21_site_policy.md)・[`roadmap/24`](roadmap/24_internal_pages.md)・[`implement/35`](../implement/35_egress_consent_android_plan.md)・crates/{engine,pagemin,hal-android,shell-host}・android/ | `android-http-state` が残した platform 逸脱（Android の egress は常時非対話 silent strip＝「今回だけ許可」も「常に許可」も選べない）の解消。**着手前の実測で `about:` 内部ページのリンクが engine で消える欠陥**を発見し（host の同意 5 択・再送リンク・cookie 操作リンクが元からクリック不能）、engine の `make_link` を `about:` 限定で素通しする修理を先行（commit `3906604`）。設計は独立レビュー 5 ラウンドで機構を作り直し＝同意 UI は**内部生成 HTML＋`about:egress/*` リンク傍受**（Java の新規 UI ゼロ）／ページ生成と決定パースは新 crate **`pagemin`**（両 shell が同じページを描く）／cancel は **Java が前ページを再取得**（Document 退避をしない＝architecture/01 §8 の Android 契約と整合）／履歴 push は**着地してから**（gate の幽霊エントリを原理的に消す）／**`Session::egress_shown`** で `rerender` も BLOCKED を返す（回転で currentUrl が塗り潰される穴を塞ぐ）。**実装・実機検証済**（2026-08-29・commit `3906604`/`cd37cef`/`1ae6060`/`890622a`/`5f60c88`・**496 緑**・独立設計レビュー 5 ラウンド→独立コードレビュー APPROVE with minor→回収）。実機で 5 択タップ・policy 永続（force-stop 跨ぎ）・BACK＝cancel・回転・**再 gate**・スクロール復元（gate 前と cancel 後のスクショが byte 同一）まで検証。**残**＝`about:network`/`about:cookies` の Android 対応・policy 操作 UI・cancel での動画復元 |
| `android-http-state` | [`roadmap/06 §8/§8.1`](roadmap/06_http_state.md)・[`implement/34`](../implement/34_android_http_state_plan.md)・crates/{storemin,fetchmin,hal-android,hal-host}・android/ | roadmap/06 §8 の残＝**Android を fetchmin 経路へ載せる**（Cookie/HTTP キャッシュ/egress enforce/net ログが host と同一ロジックで動く）。実装・**実機（KYV43/API25）検証済**（2026-08-29・commit `b211ea0`/`c738fac`/`960dda5`・**474 緑**）。根本対策＝当初案の Java(SharedPreferences) 永続層＋マッチング移植を捨て **`hal::Storage` を libc で 1 つ実装**（`AndroidStorage`・state=`<filesDir>/state`・書き込みプローブで fail-fast）／永続の正しさ（キー字種・temp+rename・fsync・起動時 GC・temp 名採番）を **新 core crate `storemin`**（no_std・依存ゼロ・`RawFs` 注入）へ集約し hal-host も移設（挙動保存）／Android の egress は **常時非対話 silent strip**＋`EgressGuard` の strip カウンタで logcat 観測（platform 逸脱は [`roadmap/21 §5`](roadmap/21_site_policy.md) に起票）／**リロード（⟳）＋JNI `reload`** を同 closure に（cache の回復導線）／**VIEW インテント**（他アプリ URL 起動・検証再現性）。engine/dom/html/css/style/layout/paint/hal/httpmin/urlmin 差分ゼロ。独立設計レビュー REQUEST_CHANGES→Major 4/Minor 11/Nit 6 回収・独立コードレビュー APPROVE with minor→Major 3〔M-1 実バグ＝VIEW インテントが戻る後に無視される／M-2 fsync 頻度→再生成可能データは fsync 省略／M-3 ENOSPC で起動不能→資源枯渇は degrade〕＋Minor 8＋Nit 5 全件回収。**残**＝Android の policy UI・egress 同意 overlay（`egress-consent-android`）・shell 永続（ブックマーク/履歴/policy）の Java 配線・Network タブ |
| `cookie-policy` | [`roadmap/21 §4`](roadmap/21_site_policy.md)・[`implement/31`](../implement/31_cookie_policy_plan.md)・crates/{fetchmin,hal-host,shell-host} | site-policy phasing ②＝per-site cookie 可否（Allow/Deny/SessionOnly）を fetchmin::Jar の cookie_header/store hook で enforce。host 実装済（2026-07-22・CookiePolicy 純ロジック＋Jar 内 policy テーブル〔host 完全一致キー〕＋COOKIE_POLICY_KEY 永続＋HostNet inherent〔set_cookie_policy/cookie_policy_list/cookie_views〕＋shell about:cookies〔per-host 許可/拒否/セッション・保管 cookie 情報表示・Cmd+K〕。engine 無改変・hal::Net trait 無改変〔NetError 不変＝cookie は Copy シグナル不要〕・422 緑・独立設計/コードレビュー APPROVE〔設計 Major-1＝マネージャ操作キーを request host に統一・コード Nit 2〕）。**Android enforce は closure `android-http-state` で配線済**（2026-08-29・既定 Allow のみ）・third-party/消去 UI は後続 |
| `doc-system` | [`DEVELOPMENT.md`](DEVELOPMENT.md) | 文書体系そのもの（kagemusha 移植）。本体 doc はタグ運用対象外のため設計日タグには現れない |
| `internal-pages-shared` | [`roadmap/24 §3`](roadmap/24_internal_pages.md)・crates/{pagemin,shell-host} | `pagemin` 第 2 弾＝host にしか無かった内部ページ（`about:network`／`about:cookies`）の**生成と決定リンクの解釈・適用**を共有 crate へ移設し、ページ 1 つ 1 モジュール（`egress`/`network`/`cookies`）に整理。Android が同じページを描ける前提を作る。挙動保存は関数単位 diff で残差ゼロ＋唯一の非機械的変更（cookie 決定リンクを `CookiePolicy::token()` から生成）は byte 同一テストで固定（2026-08-29・commit `19bee26`・505 緑） |
| `android-diagnostics` | [`roadmap/24 §3`](roadmap/24_internal_pages.md)・[`roadmap/21 §4`](roadmap/21_site_policy.md)・[`roadmap/22 §2・§7.3`](roadmap/22_resource_filter.md)・[`roadmap/23 §4.3-4.4`](roadmap/23_request_spec.md)・[`implement/36`](../implement/36_android_diagnostics_plan.md)・crates/{pagemin,hal-android,hal-host}・android/ | Android で `about:network`（通信ログ＋再送）と `about:cookies`（per-host cookie 可否）を出す。`AndroidNet` に読み口（`request_log`/`cookie_views`/`cookie_policy_list`/`set_cookie_policy`〔永続まで〕/`fetch_spec`）を host と対称に開け、`Session` に**net を経由しない内部ページ経路**と `about:cookie/`・`about:request/` の傍受を足し、Java は `≡` パネルへ入口ボタン 2 つのみ（表は Java で書かない）。**roadmap/22 §2・§7.3 の「タブ」から内部ページへ意図的逸脱**（タブ化は表の二重実装＝host と drift するため）。ログ上限は host 256 / Android **64**（OS 依存の資源予算ゆえ共有 crate で縛らない）。副産物＝gate 中断ナビの push 性を「決定リンクが引き継ぐ」形へ是正（先行 closure の潜在バグも解消・[`implement/36 §1.7`](../implement/36_android_diagnostics_plan.md)） |
| `index` | —（closure でない） | 複数 closure を束ねる親見出し・概説 |

**新設時**: closure を作ったら本表に 1 行追記（名・出自・一言）。廃止/統合時も本表を更新。

## 2. 命名規約

- **意味を持つ名前で命名する**。closure 名・章タイトル・本文・コード識別子・設計日タグで**同一表記**を使う（Decoupling 命名）。
- **順序記号（A / B / C / §7-bis …）を「相互参照される名前」に使わない**。節の挿入・削除で参照が総崩れになる脆い結合を生む。参照は**意味名**で指す（`hal-boundary の trait 契約` であって `§A.2` ではない）。
- **設計段階（docs/design）では Stage / Phase を使わない**。順序依存＝実装計画の語彙で、許されるのは docs/implement と roadmap のみ（[`DEVELOPMENT §2.2`](DEVELOPMENT.md)）。設計は closure として収束・内包させる。

## 3. 用語（正準・全 doc で統一）

新しい用語が定まったらここに追記していく。

| 使う | 使わない（混入しがち） | 備考 |
|---|---|---|
| **HAL** | OS 層 / プラットフォーム層 | エンジンと shell が借りる OS 機能の trait 境界（crates/hal）。実装は hal-host / hal-android |
| **core 群** | コアクレート等の揺れ | `#![no_std]` のクレート集合（dom/html/charsetmin/css/style/layout/paint/imagedec/urlmin/httpmin/fetchmin/hal/engine） |
| **エンジン** | ブラウザ本体 | core 群のパイプライン統合（crates/engine）。UI・ナビ状態は持たない |
| **shell** | UI / フロント | ウィンドウ・入力・ナビ状態（履歴スタック等）を持つ側（shell-host） |
| **ディスプレイリスト** | 描画コマンド列 | paint の中間表現（layout tree → display list → RGBA） |
| **整形コンテキスト** | レイアウトモード | ブロック整形・インライン整形（CSS の formatting context） |
| **折り返し** | 改行処理 | line breaking。Latin=単語単位・CJK=文字単位 |
| **豆腐** | — | グリフ欠落の白四角。CJK フォント欠落の検知語 |
| **リンク領域** | ヒットボックス等の揺れ | engine が RGBA と共に返す `<a>` のクリック判定矩形リスト（ページ座標） |
| **Document** | ページオブジェクト等の揺れ | `load` の出力（最終 URL・タイトル・DOM・スタイル入力を保持） |
| **Frame** | 描画結果等の揺れ | `render` の出力（RGBA・描画高さ・リンク領域・truncated フラグ） |
