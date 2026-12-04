# 編集可能リクエスト記述子（RequestSpec）— 送出リクエストを明示・編集・再送・エクスポート [2026-7-22-request-spec]

> 状態: 実3 検証済＋未実装の残（§7 ①request-spec-core・②net-inspector・③egress の spec 化・④request-spec-forward／…-enforce を host と Android で実装・テスト済、再送は実機で検証済〔T-09〕。**残＝任意値の Set 編集の UI・Android の共有インテント・POST／Referer の実送・same-site 再付与の enforce・iframe-follow**。Repo 接地は T-14） · 最終更新: 2026-12-05 · SoT: このdoc（architecture 昇格は T-14）
> **核心**: 送出する HTTP リクエストを **httpmin が wire へ inline 構築（`lib.rs:248-272`）する現状**から、**データ先行の `RequestSpec`（method・URL・query params・headers を由来タグ付きで保持）**へ据え直す。これにより「親サイトが注入した前提条件」（iframe src のクエリ param・third-party cookie・将来 Referer 等）を**明示 → ユーザーが編集 → 再送（同一要素の再リクエスト）→ エクスポート（curl 等で third-party ダウンローダに委譲）**できる。**大多数のブラウザに無い、ユーザー主権のリクエスト制御**。egress 同意（[`roadmap/21 §5`](21_site_policy.md)）と Network 検査（[`roadmap/22 §7`](22_resource_filter.md)）を **RequestSpec を共通基盤に統合**する。ロジック（構築・直列化・編集適用・エクスポート）は no_std 純関数（httpmin）・UI/エクスポート/再送トリガは shell・**crates/engine は無改変**。
> **便益**: (1) **プライバシー**＝運ばれる cookie/param/Referer を明示し、外して送る/送らないをユーザーが決める（egress の「データを外して行く」の一般化・[`roadmap/19 §3`](19_threat_hardening.md) 制御＋透明性）。(2) **メモリ/帯域**＝大きなダウンロードは RequestSpec をエクスポートして**外部ツール（curl/wget/DL マネージャ）へ委譲**＝レガシー機のブラウザ本体がメモリに抱えない（fetch-minimal・[`DEVELOPMENT §1.2①`](../DEVELOPMENT.md)）。(3) **拡張性**＝由来タグ付きデータモデルゆえ POST body・新ヘッダ・新エクスポート形式・将来の JS 発リクエストが call site を変えず載る。
> **昇格先予約**: 設計確定・実装・検証後に [`architecture/02 §Net/§HTTP 状態層`](../architecture/02_hal_contract.md)（httpmin の RequestSpec 契約）へ吸収。closure `request-spec` を [`GLOSSARY`](../GLOSSARY.md) へ。
> 前提 doc: [`architecture/02 §5`](../architecture/02_hal_contract.md)（httpmin/fetchmin・cookie jar hook・redirect）・[`roadmap/21 §5`](21_site_policy.md)（egress gate-and-return＝本 doc が spec 化で一般化）・[`roadmap/22`](22_resource_filter.md)（Network タブ・iframe-follow の egress 合流）・[`DEVELOPMENT §1.2`](../DEVELOPMENT.md)。

## 1. 課題と現状（実コード裏取り済） [2026-7-22-request-spec]

- httpmin の `send_request`（`crates/httpmin/src/lib.rs:230`）は **wire の GET リクエスト文字列を inline 構築**する（`:248-250` の `format!` で `GET {target} HTTP/1.1\r\nHost: …\r\nConnection: close\r\nAccept-Encoding: gzip\r\nUser-Agent: …`＋cookie ヘッダ＋`first_hop_headers`）。**リクエストは中間データとして存在せず、検査・編集・エクスポートの取り付く島が無い**。
- 現状の送出ヘッダは `Host / Connection / Accept-Encoding / User-Agent`＋（jar があれば）`Cookie`＋条件付き GET ヘッダのみ。**Referer / Origin は送らない**（`:249-250` に無い＝最小クライアントの副次的 privacy 利点）。**POST body 無し**（GET のみ）。
- redirect は `fetch_with` の hop ループ内で完結（`:143`）。cookie jar hook（`CookieJar::cookie_header/store`・`:66-72`）が hop ごとに送受を担う（[`architecture/02 §5.3`](../architecture/02_hal_contract.md)）。
- ∴ 「親注入の前提条件を明示・編集」する場所が無い。**RequestSpec を挟めば、その hook 位置（egress gate・[`roadmap/21 §5`](21_site_policy.md)）で spec を shell へ提示・編集・再送・エクスポートできる**。

## 2. RequestSpec モデル [2026-7-22-request-spec]

httpmin 内の no_std データ型（`hal` 非依存を維持）。**1 回の送出リクエスト**を表す:

- `method`: 現状 `Get` のみ（`enum Method { Get, /* 将来 Post{..} */ }`＝拡張枠）。
- `url`: 絶対 URL（`urlmin::Url`）。
- `query`: **生 query 文字列を温存（直列化の権威ソース）**＋編集用 view として `Vec<Param{ key, value, source }>`（分解は編集・strip の単位・`source` で「親が焼き込んだ param か」を区別）。**未編集なら to_wire は生 query を verbatim に載せる**（現 `send_request` の `target.push_str(q)`＝`crates/httpmin/src/lib.rs:239-242` と同一）。分解→再合成を直列化の権威にすると、空 param `a=1&&b=`・`=` 無しキー・重複/末尾 `&`・percent-encoding・順序で byte が変わり得るため（M1 回収）。編集されたときだけ view から**canonical に再直列化**する（下記 §3・§8）。
- `headers`: `Vec<Header{ name, value, source }>`——wire に載る全ヘッダを**由来タグ付き**で保持。
- **由来タグ `Source`**（「親注入の前提条件」を明示する核心・拡張 enum）:

  | Source | 例 | 意味 |
  |---|---|---|
  | `Intrinsic` | Host・Connection・Accept-Encoding・User-Agent | クライアント固有・通常は編集不可（Host 編集は wire 不整合ゆえ既定ロック） |
  | `Cookie` | Cookie: … | jar 由来＝**third-party 文脈**（編集/除去でトラッキング遮断） |
  | `QueryParam` | ?utm_source=… | **親が URL に焼き込んだ param**（編集/除去の主対象） |
  | `Conditional` | If-None-Match・If-Modified-Since | キャッシュ検証子（first hop のみ） |
  | `Referer`（将来） | Referer: 親ページ URL | 現状未送出＝**前向き枠**。送る様になったらここで可視化/除去 |
  | `UserEdited` | 任意 | ユーザーが編集/追加した値 |

- `body`: `None`（GET）。POST 導入時に `Some(bytes)`＝拡張枠。

由来タグにより **UI が「各項目がどこから来たか」を提示**でき、per-item の keep/drop/edit が可能になる。これが「親注入の前提条件を明示・編集」の実体。

## 3. 操作（no_std 純関数） [2026-7-22-request-spec]

- `build_spec(url, cookie_header, extra_headers) -> RequestSpec`: 現 `send_request` の inline 構築を**データ生成へ分離**（Intrinsic ヘッダ＋Cookie＋Conditional を由来タグ付きで積む・**生 query を温存しつつ**編集 view として分解）。
- `to_wire(spec) -> Vec<u8>`: spec を HTTP リクエストへ直列化（現 `send_request` の `format!` を置換）。**query は未編集なら生文字列 verbatim・編集時のみ canonical 再直列化**（§2・M1 回収）。**挙動保存＝未編集 spec の to_wire が現 `send_request` 出力と byte 一致**を関数単位 diff で立証（[`DEVELOPMENT §5.5`](../DEVELOPMENT.md) 移設規律）。編集時は byte 一致でなく意味等価（正規化された query）。
- **wire 注入ガードの再適用（M2 回収）**: `apply_edit`/`to_wire` は編集後の header 値（CR/LF・制御文字拒否＝現 `header_value_safe:277`/`header_name_safe:282`）と、param 編集で再構成した URL（`wire_safe:207` 相当）へ**既存の wire-safety ガードを必ず再適用**する。現ガードは「値の出所が jar/検証子/内部＝原則安全」前提の最小ガード（`:252-253` コメント）だが、`Source::UserEdited` は**ユーザー制御の任意値＝新しい信頼できない入力源**（request-splitting/CRLF 注入）ゆえ特に信頼せず検査する。
- `to_curl(spec) -> String`: **エクスポート**＝`curl -H '…' '<url>'` 形式へ。エクスポート形式は pluggable（`to_curl` 起点・将来 `to_wget`/HAR）。
- `strip(spec, decision) -> RequestSpec`: egress の「データを外して行く」＝指定 param/cookie を除去して spec を再構成（[`roadmap/21 §5`](21_site_policy.md) の strip を spec 操作として一般化）。
- `apply_edit(spec, edit) -> RequestSpec`: shell からの keep/drop/edit を適用（純関数・UI は差分を渡すだけ）。

いずれも純関数ゆえ host で決定的にテストできる。

## 4. フロー統合 [2026-7-22-request-spec]

🔗依存: http-state（httpmin の hook 位置）; site-policy（egress gate-and-return）

1. **httpmin リファクタ**: `send_request` を `build_spec` → `to_wire` の 2 段へ。`fetch_with` は hop ごとに spec を作る。**spec を shell が検査/編集/gate できる hook** を hook 位置（cookie jar と同じ・[`architecture/02 §5.3`](../architecture/02_hal_contract.md)）に足す。既定挙動は無改変（hook 無し＝素通し）。
2. **egress 同意の一般化**（[`roadmap/21 §5`](21_site_policy.md)）: gate 該当 hop で `EgressGate` の代わりに/加えて **`RequestSpec` を Net 実装へ記録**し `NetError::EgressBlocked` を返す→shell が `take_pending_request()` で回収→**パネルで spec を提示・編集（strip/keep/drop）→ 承認で `fetch_spec` 再送**。iframe-follow（[`roadmap/22 §5`](22_resource_filter.md)）もこの経路。
3. **Network 検査**（[`roadmap/22 §7`](22_resource_filter.md) net-inspector）: 各 fetch の RequestSpec（＋応答サマリ）を Net 実装内ログに残し、shell が getter で読む（cookie/cache と同じ Net 実装内・[`architecture/02 §5`](../architecture/02_hal_contract.md) 同型）。
4. **再送（同一要素の再リクエスト）**: shell がログ/編集済み spec を Net 実装 inherent **`fetch_spec(&self, spec)`**（connector は実装内で調達＝`set_force_revalidate` 前例と同じく引数へ露出しない・Nit 回収）で再実行（engine 非経由＝ユーザー主導の shell 操作）。
5. **エクスポート**: shell が `to_curl(spec)` を **Android の共有インテント（`ACTION_SEND`）/ クリップボード**で外部アプリ（DL マネージャ等）へ渡す。大容量 DL をブラウザ本体で抱えない（fetch-minimal）。

**鉄律の分界**: RequestSpec・全操作は no_std 純ロジック（httpmin）。hook/gate は既存 cookie hook・egress gate 位置の一般化。**crates/engine は無改変**（engine は従来どおり `net.fetch(url)`・spec 編集は Net 実装/shell 層）。`hal::Net` trait 面も無改変（inherent getter `take_pending_request`・`fetch_spec` は Net 実装の inherent・`set_force_revalidate` 前例と同型）。

## 5. UI（パネル統合） [2026-7-22-request-spec]

[`roadmap/22 §2`](22_resource_filter.md) の overlay パネルに載る:

- **Network タブ**: fetch 済みリクエスト一覧（method・URL・status・サイズ・cache・送った cookie/param）。項目タップ→ spec 詳細（由来タグ付きヘッダ/param）。
- **spec 詳細**: 各 param/header を keep/drop/edit（`Source` で色分け・親注入 param と cookie を強調）。操作: **[再送]**（編集を適用して `fetch_spec`）・**[エクスポート]**（`to_curl`→共有インテント）・**[blacklist へ]**（[`roadmap/22 §4`](22_resource_filter.md) の URL/wildcard 昇格）。
- egress gate 時は**遷移前に**この spec 詳細をモーダル提示（go / no-go / 外して行く）。

## 6. 拡張性（設計要件） [2026-7-22-request-spec]

由来タグ付きデータモデルゆえ、以下が**call site を変えず**載る:

- **POST body**（フォーム対応時・[`architecture/02 §5.5`](../architecture/02_hal_contract.md) の再訪期限）＝`Method::Post{body}`＋`Source` に `FormField`。
- **Referer/Origin**（送る様にした時）＝`Source::Referer` の可視化/除去がそのまま効く。
- **エクスポート形式**＝`to_curl` に並べて `to_wget`/HAR/プレーン。
- **JS 発リクエスト**（[`roadmap/19 §7`](19_threat_hardening.md)）＝実行時の動的 spec を同じ hook/gate/パネルに流す（[`roadmap/22 §6`](22_resource_filter.md) ステッパーと一体）。
- **新ヘッダ/新 Source**＝enum 追加のみ。

## 7. スコープと phasing（実装は次段） [2026-7-22-request-spec]

本 closure は**設計＋独立設計レビュー APPROVE まで**。実装（各フルサイクル）:

1. **`request-spec-core`（基盤・中）**: httpmin の `build_spec`/`to_wire` リファクタ（**挙動保存を関数単位 diff で立証**・既存テスト無改変で緑）＋`to_curl`/`strip`/`apply_edit` 純関数＋ユニットテスト。host 完結・engine/hal trait 無改変。**Network/egress の UI が無くても単体で価値（内部整理＋テスト）**、かつ以降の土台。
2. **`net-inspector`（[`roadmap/22 §7`](22_resource_filter.md) と一体・中）**: fetch ログ（Net 実装内・spec＋応答サマリ）＋パネル Network タブ（検査・エクスポート）。host 先行・Android は [`architecture/02 §5.7`](../architecture/02_hal_contract.md) 配線後。
3. **egress spec 化**（[`roadmap/21 §5`](21_site_policy.md) の egress-consent と一体）: gate で RequestSpec 回収・編集・再送。iframe-follow 合流。**doc-debt note（2026-07-22・implement/30 で採用）**: 本節 §4.2 の「gate 該当 hop で `NetError::EgressBlocked` を返す」は、httpmin の**戻り契約を 2 値化 or out-param 追加**する前提で書いたが、実装は **side-channel hook（`EgressHook` trait の `on_gate(spec)` で RequestSpec を hook 実装＝fetchmin `EgressGuard` の内部状態へ捕捉）＋`FetchError::EgressBlocked`（Copy 純シグナル）** を採用した。理由＝目的（rich payload を Copy enum に載せない）は同一で、`SpecObserver`（net-inspector）と注入機構が同形・`fetch`/`fetch_with` の戻り型不変ゆえ hal-android の `httpmin::fetch` 直呼びが透過（独立設計レビュー APPROVE・2026-07-22）。
4. **forward**: 再送 UI・エクスポート共有インテント（Android）・POST/Referer/JS 発リクエスト（各依存明記）。**host 増分 `request-spec-forward` 実装済（2026-07-23・[`implement/32`](../../implement/32_request_spec_forward_plan.md)）**＝ログ済みリクエストの drop/strip 編集付き再送（`FetchOptions.initial_spec` hop0 override〔additive〕＋fetchmin `fetch_spec`〔cache 迂回・Conditional 除去〕＋HostNet inherent `fetch_spec`＋shell `about:request/` 傍受＋network_page 再送リンク／redirect 開示警告）。engine/hal trait/hal-android 差分ゼロ。**残（後続）**: 任意値 Set 編集・共有インテント・POST/フォーム・Referer 実送・再送結果描画（各々 Android text 入力／hal::Net trait 変更＝engine 波及／architecture/02 §5.5 フォーム依存）。follow-up (1)(2) 実装済（**host 増分 `request-spec-forward-enforce`**・2026-07-23・[`implement/33`](../../implement/33_request_spec_forward_enforce_plan.md)）＝fetch_spec への egress guard 導通で cross-site redirect 再付与を開示でなく **enforce**（fetchmin `fetch_spec` に `egress` 引数・HostNet で `interactive=false`＝cross-site 追跡の cookie/tracking を実 Strip・Stop 不発で再入 gate 不要）＋`Edit::DropParamAt(index)` で位置指定削除（重複キー片側）。engine/hal trait/hal-android 差分ゼロ（httpmin は spec.rs のみ）・442 緑・独立設計/コードレビュー APPROVE。**残 follow-up**: same-site 再付与の enforce（egress モデルは same-site 良性で対象外）・(3) redirect 後続 hop の spec ログ化（net-inspector v1 制約解消）・任意値 Set 編集/POST/Referer/共有インテント（Android/trait 依存）。

**依存/順序**: `request-spec-core` は基盤ゆえ **egress-consent / net-inspector の前**に置くと両者が spec を共有できてクリーン。ただし [`roadmap/22`](22_resource_filter.md) の P1 `resource-policy`（どの画像を取るか）は RequestSpec を必要としない（独立）。∴ ロードマップ順＝resource-policy → policy-panel →（この時点でパネルが在る）→ request-spec-core → net-inspector → egress-consent、が自然。

## 8. 検証方針 [2026-7-22-request-spec]

1. **`request-spec-core` 単体（host）**: `build_spec`→`to_wire`（**未編集**）が**現 `send_request` とバイト一致**（挙動保存・回帰の芯）。**adversarial query の verbatim 温存（round-trip）**＝空 param `a=1&&b=`・`=` 無しキー `x`・重複/末尾 `&`・percent-encoding・順序が未編集で byte 保存されること（M1）。`to_curl` の形式・エスケープ。`strip`（param/cookie 除去）と `apply_edit` の純関数遷移。**編集値の wire 注入ガード**＝`Source::UserEdited` に CR/LF/制御を入れた to_wire が拒否されること・param 編集後の再構成 URL が `wire_safe` で弾かれること（M2）。由来タグの割当（Intrinsic/Cookie/QueryParam/Conditional）。
2. **非回帰（最重要）**: httpmin の既存テスト（redirect・cookie hop・条件付き GET）が**期待値無改変で緑**。`cargo test --workspace` 全緑。
3. **net-inspector/egress/再送**（後続 closure）: spec ログの正確性・gate 回収→編集→再送の一巡・iframe-follow の egress 合流。
4. **エクスポート**（Android・後続）: `to_curl` が実 curl で再現するか（実サイト 1 例）。

## 9. 他 doc との整合 [2026-7-22-request-spec]

- [`roadmap/21 §5`](21_site_policy.md) egress の strip/gate を **RequestSpec 操作へ一般化**（21 は egress ポリシーの SoT・本 doc は送出データモデルの SoT）。21 §5 に pointer。
- **21 §7 closure-3（`egress-consent`）の契約名を本 doc に一本化（m3 回収）**: 21 §7 は成果物を `EgressGate`＋`take_pending_egress()` と名指すが、**`egress-consent` は `request-spec-core` 完了後に着手し、`EgressGate` でなく `RequestSpec` を回収する（`take_pending_egress`→`take_pending_request` に統一）**。単独読みで二重モデル/二重命名を作らないこと。21 §7 側にも同旨の doc-debt を追記（本 closure）。**実装機構（§7.3 doc-debt 参照）**: `take_pending_request` へ渡る payload は httpmin の 2 値化でなく `EgressHook`（side-channel）で捕捉する（implement/30・独立設計レビュー APPROVE）。
- [`roadmap/22 §5・§7`](22_resource_filter.md) の iframe-follow・Network タブ・net-inspector が本 doc の RequestSpec を UI/ログ面で使う。22 §7 forward の `net-inspector` は本 doc と一体。22 に pointer。
- [`architecture/02 §5`](../architecture/02_hal_contract.md)（httpmin 契約）へ最終昇格。cookie/cache と同じ「Net 実装内・trait 面不変」の流儀。

## 参考文献

- [`roadmap/21_site_policy.md`](21_site_policy.md)（egress 同意・gate-and-return・strip）
- [`roadmap/22_resource_filter.md`](22_resource_filter.md)（Network タブ・iframe-follow・net-inspector）
- [`architecture/02 §5_http_state.md`](../architecture/02_hal_contract.md)（httpmin/fetchmin・cookie hook・redirect）
- 実装参照: `crates/httpmin/src/lib.rs`（`send_request:230`・`fetch_with:137`・`FetchOptions:76`・`FetchResponse:111`）
- devtools 先例（Copy as cURL / Edit and Resend）・uBlock Origin（`docs/reference/uBlock-master` にユーザー参照素材あり＝フィルタ/ブロックの意匠）
