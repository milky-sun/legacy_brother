# implement/35 — Android の egress 同意（内部ページ機構の修理＋pagemin 共有化）

> 状態: 実3 検証済（実機 KYV43・2026-08-29） · 最終更新: 2026-08-29 · SoT: [`architecture/02 §6.3`](../design/architecture/02_hal_contract.md)＋[`architecture/01 §7`](../design/architecture/01_engine_pipeline.md)（本 doc は実装記録） · 最終更新: 2026-08-29 · SoT: [`architecture/02 §6.3`](../design/architecture/02_hal_contract.md)（egress gate の確定契約・Android 逸脱の起票）＋[`architecture/01 §7`](../design/architecture/01_engine_pipeline.md)（内部ページ機構＝本 closure で起票）
> **これは何か**: closure **`egress-consent-android`** の実装計画。`android-http-state`（[`implement/34`](34_android_http_state_plan.md) §1.4）で Android の egress を **常時非対話 silent strip** に固定した platform 逸脱を解消する。
> **⚠️ 着手前の実測で、より深い欠陥が見つかった**（§1.0）——`about:` 内部ページのリンクは **engine で解決されず消える**ため、host 側の `about:egress`／`about:network`／`about:cookies` の**決定リンクは元からクリック不能**だった。本 closure はまずそこを直す。
> 実機＝KYV43 / Android 7.1.2 / API25（serial `179609313184`）。

## 0. 何が問題か（Repo 接地）

1. `crates/hal-android/src/net.rs` は `egress.interactive = false` を**固定**する。∴ `fetchmin::policy::classify` は
   `Stop` を返さず、cross-site 追跡 hop は top-level でも silent Strip。リンク短縮・クリック計測を経由する
   redirect の着地で**セッション cookie が黙って落ち、回避手段が無い**（[`architecture/02 §6.3 の起票`](../design/architecture/02_hal_contract.md)）。
2. host（shell-host）は同じ状況を **停止 → 同意 5 択 → 決定を once/policy へ → 元 top_url へ再ナビ**で
   解いている。**が、その 5 択リンクは押せない**（§1.0）。

## 1. 設計判断（要 ratify＝独立設計レビュー）

### 1.0 【最優先】内部ページのリンクが消える欠陥を engine 側で直す

**設計論拠・実測表・(A)/(B) の比較・再発防止・残余は [`architecture/01 §7`](../design/architecture/01_engine_pipeline.md)（契約と理由）と本書付録 A（実測）が SoT**
（ここに二重化しない）。本 closure が実装する結論だけを置く:

- `engine::make_link` の navigate 枝に **「基底がパース不能 かつ href が `about:` 前置なら verbatim に通す」**
  フォールバックを入れる（`resolve_href` 自体は無改変＝画像・動画の解決は挙動不変）。
  **`about:` 限定**なのは architecture/01 の「辿るのは http/https/file のみ」条項を壊さないため
  （無条件だと内部ページ上で空 href・`javascript:`・`mailto:` まで `LinkArea` に載る）。
- 併せて ①同一ページアンカー枝の「対称」コメントを実態へ直す（本修理で非対称になる）
  ②engine 単体テストで契約を固定（`about:` href は verbatim／空・`javascript:` は落ちる／
  **実 Web ページの相対リンクは従来どおり絶対化**＝非退行）。
- これで **綴りの変更ゼロ**で host の `about:egress`／`about:network`／`about:cookies` のリンクが同時に
  生き返り、Android は tap で決定を選べるようになる。

### 1.1 同意 UI は Java overlay でなく「内部生成 HTML＋リンク傍受」で作る

host と同型（`crates/shell-host/src/main.rs`）。配線は実コードで確認済み:
`BrowserActivity.onLink(href)` → `loadUrl(href, …)` → `EngineThread.navigate` → JNI `navigate`（URL を素通し）
→ `Session::navigate`。∴ **`Session::navigate` で `about:egress/*` を傍受すれば Java の新規 UI はゼロ**。

- **利点**: ①Java に UI を増やさない ②host と同一の文言・選択肢（drift しない）③後続の
  `about:network`/`about:cookies` の Android 対応が同じ機構で乗る。
- **代替（却下）**: Java overlay を新規に作る＝UI の二重実装＋文言 drift。

### 1.2 ページ生成・決定パース・エラーページを **no_std 共有 crate `pagemin`** へ

hal-android で同意ページを組むと `shell-host` の `egress_consent_page`（60 行）を**複製**する
（`storemin` で避けた失敗形）。∴ 新 crate `pagemin`（shell 共通の内部ページ）:

- `egress_consent_page(spec: Option<&RequestSpec>) -> String`（shell-host から逐語移設）
- `source_label(Source) -> &'static str`（`network_page` も使うので pub）
- **`error_page_html(url, msg, hint: Option<&str>) -> String`**（shell-host と hal-android の重複を 1 本化）。
  ⚠️ **2 実装は逐語一致していない**——host には `Cmd+R で再試行・Cmd+[ で戻る` の行があり Android には無い
  （タッチ端末に Cmd キーは無い＝意図的な差）。∴ 素朴に統合すると「Android に嘘の案内」か
  「host が回復案内を失う」のどちらかを**黙って**起こす（この文字列を固定するテストは無い）。
  `hint` 引数で両者の出力を保存し、**host=`Some("Cmd+R で再試行・Cmd+[ で戻る")`／
  Android=`Some("⟳ で再試行")`** を**宣言済みの意図的変更**として記録する（Android は従来 hint 行なし→
  ⟳ ボタンが実在するので案内を足すのは改善）
- `EGRESS_PAGE_URL: &str = "about:egress"`（同意ページの基底＝`parse_html` に渡す唯一の綴り。**host の `parse_html(…, "about:egress")` もこの定数へ置換**。
  併せて **host の傍受リテラル `"about:egress/"` も `EGRESS_PREFIX` へ置換**する＝生成側だけ定数化しても傍受側が残れば drift 面は残る）
- `HINT_DESKTOP`/`HINT_TOUCH`（エラーページの操作案内。呼び手側リテラルにすると drift するので定数化）
- `EGRESS_PREFIX: &str = "about:egress/"` と `EgressDecision{Allow,Strip,AllowAlways,StripAlways,Cancel}`＋
  `EgressDecision::parse_suffix(&str) -> EgressDecision`（**未知は `Cancel`**＝安全側・host の現挙動を保存）
- 依存＝`engine`（`escape_html`）・`httpmin`（`RequestSpec`/`Source`/`to_curl`）。**engine/httpmin への新規辺は増えない**
  （hal-android は両方に直接依存済み。shell-host は `engine` に直接依存し、`RequestSpec` 等の httpmin 型には
  **hal-host の再エクスポート経由**で届いている＝同一 crate インスタンスなのでそのまま渡せる。新規辺は
  `shell-host → pagemin`・`hal-android → pagemin` の 2 本）＝
  逆流も循環も作らない。⚠️ `engine` を引くのは `escape_html`（約 15 行）1 個のためだが、**複製すると
  engine 版と二重実装になる**（内部ページのエスケープ規則が 2 つになる）ので依存を張る方を採る。

**⚠️ host も `parse_suffix` を使う**（レビュー M-2＝pagemin に置くだけで host が独自 match を続けるなら
単一化は名目だけ）。∴ `handle_egress_decision` の引数を `&str`→`EgressDecision` に変え、既存テスト 2 本の
呼び出しを `EgressDecision::Allow`/`Cancel` へ**意図的に変更する**（DEVELOPMENT §5.5 の「意図的変更を
数点に絞って宣言」）。`egress_consent_page` の 2 テストは import 行だけの変更で残差ゼロ。

**⚠️ 移設しないもの**: `network_page`/`cookies_page`/`bookmarks_page`/`history_page`（shell 固有型・UI 状態に
依存）。Android 対応 closure で必要になった時に移す（§6）。

### 1.3 gate は top-level のみ対話＋**armed の寿命を 1 ナビに閉じる**

`AndroidNet` に `armed: RefCell<Option<String>>` を持たせ、`Session::navigate` が `engine.load` の**直前**に
`arm_egress_gate(url)`（load へ渡すのと byte 同一の文字列）を呼ぶ。`interactive` の決定と `once` のリセットは
**`AndroidNet::fetch` に置く**（レビュー M-4＝`run_fetch`/`fetch_with_state` はテストが直接呼ぶので
引数追加は全テストに波及する。host も `HostNet::fetch` に置いている）。

- **`navigate` 完了時に `armed = None`**（レビュー m-6）。host は上書きのみだが、Android は
  `load_image`/`load_images` が arm せずに fetch するため、前回の armed が残ると「サブリソース URL が
  top URL と byte 一致する病理ケースで interactive gate が立ち、`engine.load_image` が Err を飲んで
  **同意ページも出ずに画像だけ落ちる**」。arm の寿命を 1 ナビに閉じれば「gate は top-level のみ」という
  UI 契約と実装が一致する。
- `arm` 時に `clear_pending()`（stale spec の窓を閉じる＝host の Minor-1 と同一）。
- **⚠️ 入口を 2 つに割る（レビュー MA-3・新-3）**——「navigate 冒頭で pending をクリア」を素直に書くと
  ①決定処理の前に再ナビ起点が消えて主フローが壊れる ②決定後の**内部再ナビ**が pending をクリアするため、
  その再ナビで**再び gate が立った**とき（`once` は最初の Stop で消費されるので 2 hop 目の追跡で普通に起こる）
  状態が壊れる。∴ 関数を割る:

  - **`navigate`（外部起点＝JNI/Java からの入口）**: 1. `pagemin::EGRESS_PREFIX` の傍受→決定処理
    2. 傍受しなかった実 URL ナビなら **`pending_top`・`pending_host` をクリア**（同意ページから
    アドレスバー／⟳／別リンク／BACK で離脱したときの stale を落とす） 3. `navigate_inner` へ。
  - **`navigate_inner`（決定後の再ナビもここへ来る）**: `arm_egress_gate(url)`＋`clear_pending()` →
    `engine.load` → 完了時に **`armed = None`**（arm の寿命を 1 ナビに閉じる）。gate 停止なら §1.4。
    **pending をクリアしない**ので、再 gate しても「gate 前ページ」の意味が壊れない。
  - ⚠️ **クリアを外部起点側に置くことが BACK-cancel の安全性の前提**（レビュー Round5）: BACK による
    cancel は Java が「gate 前 URL を再取得」する＝**外部起点 `navigate`** を通るので pending が落ちる。
    クリアを `navigate_inner` へ移すと BACK-cancel だけ stale が残る。
  - `armed = None`・`egress_shown = false` は **gate 以外の全 return path**（成功着地・エラーページ着地・
    決定処理）で行う（Nit-I）。

### 1.4 gate 停止時は Session が同意ページを描く。**「やめる」は Java が前ページを再取得する**

`Session::navigate_inner` が `Err(LoadError::Net(NetError::EgressBlocked))` を検知したら、error ページでなく
**同意ページ**（`pagemin::egress_consent_page`・基底は `pagemin::EGRESS_PAGE_URL`）を描画し、次の 2 つを保持する:

- `pending_top: Option<String>`（元 URL＝決定後の再ナビ起点）
- `pending_host: Option<String>`（gate hop の宛先 host。`allow-always`/`strip-always` の per-site policy キー。
  これが無いと 5 択のうち 2 つが実装できない＝レビュー MI-3）
- **`egress_shown: bool`**（下記）

戻り値は `CODE_EGRESS_BLOCKED`（-10）。

**⚠️ 「同意ページを表示中」という状態は Session が持つ（レビュー Round4 Blocker-1 の根本回収）**:

Java を「戻りコードだけで分岐」させる設計は、**`rerender` が同じ `notifyNavigated` を通る**ため
そのままでは破綻する——`EngineThread.rerender` は `notifyNavigated(code)` を呼び、その URL は
native の `current_url()`＝同意ページの `about:egress`。∴ 同意ページ表示中に回転・HOME 復帰・画面 off/on で
`surfaceChanged` の rerender 枝が走ると、`code=CODE_OK` で「それ以外」枝に落ち
**`app.setCurrentUrl("about:egress")` がアドレスバーと currentUrl を塗り潰し**、その後の「やめる」が
`about:egress` をロードして**行き止まり**になる（gate 前ページは push もされていないので失われる）。

∴ **`Session` が `egress_shown: bool` を持ち、`rerender` も同意ページ表示中は `CODE_EGRESS_BLOCKED` を返す**。
状態は「今の Document が同意ページか」という**文書の事実**なので、Java に複製せず文書の在処（Session）に置く。
`navigate_inner` が gate で true・実 URL の着地で false・決定処理（cancel 含む）で false にする。
Java 側は `onNavigated` の code から `egressShown` を**毎回導出**するだけ（独立した状態を持たない）ので、
**回転で Activity が作り直されても rerender の BLOCKED で自動的に復元**される。

**⚠️ 「やめる」で元ページへ戻す機構＝Session に Document を退避しない（レビュー 新-3/新-4 の回収）**:

当初案は gate 直前の `Document` を `prev` に退避して cancel で復元する形だったが、
①決定後の内部再ナビで再 gate すると `prev` が**同意ページ自身**を掴む ②
[`architecture/01 §8`](../design/architecture/01_engine_pipeline.md) は「**hal-android はメモリ制約で Document を
保持せず再フェッチする**」を確定契約として持ち、退避はその逸脱になる ③`Document` は**デコード済み RGBA の
画像ストアを持つ**ので「Frame を持たないから軽い」は誤り——の 3 点で筋が悪い。∴ **退避しない**:

- cancel は Session では**画面を触らず** `CODE_EGRESS_CANCELLED`（-12・新設）を返すだけ（pending は take）。
  **「揃わない」決定（stale リンク・二重クリック）も同じ `CODE_EGRESS_CANCELLED`** ＝Java は必ず脱出できる。
- **Java が `app.currentUrl()`（＝gate 前ページ）を push 無しで再ロード**する。Android の確定契約
  「**戻る＝再フェッチ**」と同じ流儀で、HTTP キャッシュ（`android-http-state` で配線済）が fresh なら
  wire へ出ないので体感コストは小さい。
- `currentUrl` が空（**初回ナビが gate された**）なら `INITIAL_URL` を同じ要領でロードする
  ——これで「同意ページに固着して 5 択が全部無反応」（レビュー 新-7）も起きない。
  ⚠️ 初回 gate では `currentUrl` が null のままなので、同意ページ表示中に surface が再生成されると
  `surfaceChanged` の「`currentUrl == null` なら初回ロード」枝が `INITIAL_URL` を撃って**同意ページから
  勝手に離脱**する（レビュー Round4 Minor-7）。害は小さい（gate 対象へは行かない＝安全側）が、
  実装時に **`currentUrl == null && egressShown` なら初回ロード枝でなく `engine.rerender(...)` へ振る**
  （「撃たない」だけにすると再生成された surface に blit が来ず**白画面**になる＝レビュー Round5 Minor-C）。
  `egressShown` が Application scope なので回転後の新 Activity でも正しく判定できる。

**⚠️ スクロール位置（レビュー 新-2）**: `EngineThread.postNavigate` は navigate ごとに `scrollY = 0` にするので、
**同意ページを描いた時点で既に 0**。∴ 「cancel の navigate だけ scroll を保持」は**原理的に何も保存しない**
（当初案の `preserveScroll` は死にコードになる）。正しくは **Java が gate ナビ発行時の `lastScrollY` を退避**し、
cancel の再ロード完了後に `engine.scrollTo(saved)` する（`scrollTo` は再 render せず blit のみ）。

**⚠️ honest scope**: gate 時点で `notifyVideos()` が動画オーバーレイを破壊的に rebuild するため、
**再生中の動画は cancel でも戻らない**（同意ページへ遷移した時点で失われる）。「cancel は完全な現状維持」
とは言えない——復元されるのは URL・本文・スクロール位置まで。

### 1.5 Java は **URL 文字列でなくネイティブの戻りコードで分岐**する

決定の綴りを Java に持ち込むと pagemin へ集約した意味が薄れ、離脱経路ごとに分岐が散る。∴ Java は
`onNavigated(url, title, code, …)` の **code だけで**判断する（`rerender` 経由でも code は正しい＝§1.4 の
`egress_shown`）:

- **`CODE_EGRESS_BLOCKED`（-10）＝同意ページを表示中**: `setCurrentUrl`/`addressBar.setText` を**しない**
  （アドレスバーは gate 前の URL を保つ）。**履歴も積まない**。**`egressShown = true`**。
  **`egressShown` が false→true に遷移するときだけ `scrollY` を退避する**（下記 ⚠️）。
- **`CODE_EGRESS_CANCELLED`（-12）＝やめる**: **BLOCKED と同じく `setCurrentUrl`/`addressBar` を更新せず、
  履歴も積まない**（レビュー Round5 Major-B）——cancel 後も Session の doc は同意ページのままなので
  `onNavigated` の url は `about:egress` で届く。無条件に反映すると `app.currentUrl()` が `about:egress` に
  なり、直後の再取得が `engine.load("about:egress")`→InvalidUrl で**行き止まり**になる。
  ∴ **`app.currentUrl()` は URL 反映より前に読む**（実装は「URL 反映と push を code 分岐の内側へ移す」）。
  ⚠️ push の非対称: Allow/Strip/*-Always は「P を積んで T へ着地」なので**積むのが正しい**。
  CANCELLED だけ積まない（積むと直後に P へ戻るので BACK が空振りする）。
  `app.currentUrl()`（null/空なら `INITIAL_URL`）を **push 無しで**
  再ロードし、`loadUrl` が**受理されたときだけ**（`navInFlight` 中は false を返す＝他ページを誤スクロール
  しない）完了後に退避 `scrollY` を `engine.scrollTo` で戻す（`scrollTo` は engine thread の FIFO で
  navigate の後に走るので完了待ちフラグは不要）。
  `egressShown = false`。
- **それ以外**: 従来どおり（履歴を積み・アドレスバーと `currentUrl` を更新）。`egressShown = false`。

**⚠️ `scrollY` の退避点は「gate の着地（BLOCKED）」であって `loadUrl` ではない（レビュー Round4 Major-1）**:
`loadUrl` で退避すると、**決定リンクの tap も `loadUrl` を通る**ため退避値が上書きされる——
①P（scrollY=800）でリンク tap→退避 800 ②gate→`postNavigate` が `scrollY=0`→`notifyScroll`→`lastScrollY=0`
③「やめる」tap→`loadUrl`→**退避が 0 に上書き** ④`scrollTo(0)`＝何も復元しない。
`notifyNavigated` は `notifyScroll` より**先に** post される（同一 `mainHandler` の FIFO）ので、
**BLOCKED 枝の時点の `lastScrollY` はまだ gate 前の値**＝ここで退避すれば決定 tap の影響を受けない。

⚠️ **ただし「BLOCKED 枝に入るたび」に退避してはいけない（レビュー Round5 Major-A）**: gate ナビ自身が
`scrollY=0` にした後 `notifyScroll(0)` が届くので `lastScrollY` は 0 になり、その後の回転・HOME 復帰で
`rerender` が**再び BLOCKED を返す**と退避が 0 に上書きされて復元が無意味になる。∴ 退避は
**`egressShown` が false→true に遷移した瞬間だけ**。この遷移判定のため **`egressShown` も
`BrowserApp`（Application scope）に置く**（回転で Activity が作り直されても遷移が偽陽性にならない）。

**⚠️ 同意ページでの BACK は「やめる」と同義にする（レビュー Round4 Major-2）**:
push 遅延により gate ナビは履歴を積まないので、同意ページで BACK すると `popBack()` が
**gate 前ページ P を飛ばして 1 つ前の O へ行き、P が履歴からも消える**（即時 push だった従来は P に戻れていた）。
∴ `onBackPressed` は `egressShown` なら pop せず **cancel と同じ処理**（`currentUrl` を push 無しで再取得＋
scroll 復元）を行う。Android のダイアログの作法（BACK＝取り消し）とも一致する。

**⚠️ 履歴は「着地してから積む」（レビュー Round3 新-1）**:
現状は `loadUrl` が navigate 発行**前**に `pushForNavigation()` する。∴ gate で着地しなかったナビが
戻るスタックに**幽霊エントリ**を残し、cancel だけでなくアドレスバー離脱・⟳ 離脱でも BACK が空振りする。
逆に「cancel のとき無条件 `popBack()`」は reload 起点の gate（push していない）で**実在のエントリを捨てる**。
∴ push を `onNavigated` へ遅延し、`CODE_EGRESS_BLOCKED` のときは積まない＝**幽霊が原理的に発生しない**。

不変条件（実装時に守る・レビュー Round4 Minor-1〜3）:

- **`pendingPush`・退避 `scrollY` は `BrowserApp`（Application scope）に置く**。`BrowserActivity` に置くと
  ナビ発行〜着地の間の回転で新 Activity のフラグが false になり **push が落ちる**（backStack が
  Application scope なのと同じ理由）。
- **push は `app.setCurrentUrl(url)` より前**に行う（`pushForNavigation` は「現在 URL」を積むので、
  後に置くと着地先自身を積み BACK が no-op になる）。
- **`pendingPush` は `onNavigated` の先頭で消費（クリア）する**——cancel も `loadUrl` 経由で true になるため、
  消費しないと続く再ロードの `onNavigated` が「着地先自身」を積む。
- **`url.isEmpty()`（`notifyEngineUnavailable` の `code=-9`）は積まない**（着地していないため）。

### 1.5.1 変更する Java の箇所（実態）

- `BrowserActivity`: `loadUrl`（`pendingPush` を立てる・**scroll 退避はしない**）／`onNavigated`
  （`pendingPush` 消費→遅延 push→code 分岐〔BLOCKED＝抑止＋scroll 退避／CANCELLED＝再取得＋`scrollTo`／
  その他＝従来〕）／`onBackPressed`（`egressShown` なら cancel と同義）
- `BrowserApp`: `pendingPush`・`savedScrollY` のフィールド追加（Application scope）
- `EngineThread`: **変更なし**（`scrollTo` は既存 API）

⚠️ 当初案の「`about:` 文字列判定」「`preserveScroll` 引数」は**どちらも不要**。

### 1.6 `SessionNet` に egress 操作を足す（`hal::Net` は無改変）

既定 no-op/None で追加: `arm_egress_gate(&self, top_url)`／`take_pending_request(&self) -> Option<RequestSpec>`／
`set_egress_once(&self, OnceDecision)`／`set_egress_policy(&self, host, EgressPolicy)`。
**`set_egress_policy` は `EgressGuard::persist` まで行う**（レビュー M-4＝これが無いと「常に許可」が
アプリ再起動で消え §4-4 が落ちる。永続キー＝`egress_policy`）。mock は既定のまま。

## 2. 鉄律の遵守

- **engine は §1.0 のみ**（`make_link` の `about:` 限定フォールバック＋コメント訂正＋テスト）。純粋計算のまま・OS 依存ゼロ。
- **hal trait・httpmin・fetchmin・storemin・urlmin 無改変**（`git diff` 空を検証）。
- **shell-host は移設＋宣言済みの意図的変更 1 点**（`handle_egress_decision` の引数型）。
- 新規は `crates/pagemin`（純粋計算）と hal-android の傍受配線。

## 3. 実装ステップ（commit 単位）

1. **engine の内部ページ href 契約修理**（§1.0）＋engine 単体テスト。`cargo test --workspace` 緑。
2. **`crates/pagemin`（新 crate）＋shell-host 移設**（§1.2）。host の 既存テストで残差ゼロを立証。
3. **hal-android の同意フロー**（§1.3/§1.4/§1.6）＝`egress_shown`・`navigate`/`navigate_inner` 分割・
   `CODE_EGRESS_CANCELLED`（-12）新設・`SessionNet` 拡張・`AndroidNet` の armed/interactive。
   ⚠️ **同じ commit で `run_fetch` の `egress.interactive = false;` を撤去し、嘘になるコメント 5 件を直す**
   （`net.rs` のモジュール doc／`fetch_with_state` doc／`egress` フィールド doc／`map_err`／
   `session.rs` の `CODE_EGRESS_BLOCKED` 注記。コード隣接コメントは同一 commit で直す＝DEVELOPMENT §5.5）。
   テストは **2 層に分ける**:
   - **`net.rs` の `run_fetch` 層**（`SeqConnector`＋実 store＝分類器 `fetchmin::policy::classify` を実際に通す）:
     ⑤`interactive=true` で **cross-site 追跡 redirect が `Stop`→`EgressBlocked`＋pending 回収**（正テスト）
     ⑥**same-site と benign cross-site（cookie/param 無し）は gate しない**（尋ねすぎ退行の負テスト）。
     ⚠️ session 層に置くと mock net が `EgressBlocked` を返すか否かを決めるだけで**分類器を通らず無内容**に
     なる（レビュー MA-6）。既存 `cross_site_tracking_redirect_strips_cookie_and_params` が対になる。
   - **`session.rs` 層**（mock net）: ①gate 停止で同意ページ＋**5 本のリンクが hit できる**
     ②各決定が setter を呼ぶ（記録 mock）③cancel で**元ページに戻る**（再 render 済み・幅も現在値）
     ④「揃わない」時に何もしない。
     ⚠️ **mock は `take_pending_request` で spec を返す**必要がある（`egress_consent_page(None)` は
     「確認対象がありません」で**決定リンクを 1 本も出さない**＝①が必ず落ちる＝レビュー MI-2）。
     spec は `httpmin::spec::build_spec` で作る。
4. **Java の 2 メソッド**（§1.5.1）＋roadmap/02 のエラーコード表更新（**-10 が navigate から返るようになる**・
   **-12 を新設**・-10/-11 が framePixels の別コード空間である旨も明記）＋APK ビルド。
5. **⚠️ 嘘になるコメント・doc の棚卸し（レビュー 新-5）**: `interactive` の決定を `AndroidNet::fetch` へ移すと
   `run_fetch` 冒頭の `egress.interactive = false;` は**撤去**が必要で、次の記述がすべて偽になる——
   `net.rs` のモジュール doc「egress は常に非対話」・`fetch_with_state` の「この 1 箇所で常に false に固定」・
   `egress` フィールド doc・`map_err` の「Stop は返さない」・`session.rs` の `CODE_EGRESS_BLOCKED` 注記。
   併せて [`architecture/02 §6.3`](../design/architecture/02_hal_contract.md) の「Android の platform 逸脱」節は
   **解消方針を「JNI＋Java overlay へ配線」と書いており本 closure の採用案（HTML＋傍受・Java UI ゼロ）と
   矛盾する**ので、完遂時に節ごと解消（as-built へ書き換え）する。
6. **GLOSSARY の closure 台帳に `egress-consent-android` を追記**（レビュー 新-8＝設計日タグの closure 名は
   GLOSSARY が唯一の正・DEVELOPMENT の昇格チェックリスト⑤）。
7. **実機検証**（§4）。

## 4. 検証計画

- ホスト単体: engine（§1.0 の契約と非退行）／pagemin（ページ生成・`parse_suffix` の全分岐と未知→Cancel・
  `error_page_html` の hint 差）／hal-android は **2 層**（`run_fetch` 層＝分類器を通す正/負テスト・
  `session` 層＝同意フロー 5 ケース。§3-3）。
- `cargo build -p hal-android --target armv7-linux-androideabi`＋`android/build_apk.sh`。
- **実機（KYV43）**——`adb reverse` の検証サーバ（`/set`・`/echo`・`/track`→`/land`）。
  **前提手順（レビュー m-3）**: 先に `http://localhost:8347/set` へナビして **localhost の cookie を jar に入れる**
  （gate 判定に渡る cookie は jar が to_url に算出したヘッダ＝cookie が無いと「cookie を運ぶ」条件が立たない）。
  **前提 2**: 手順 5 のために **gate 前ページを画面中ほどまでスクロール**してからリンクを踏む
  （スクロール復元が効いているかを見るため。踏まないと落ちない試験になる＝レビュー 新-6）。
  **前提 3（綴り）**: gate 成立は host 文字列の比較（`fetchmin::policy::same_site` は IP を完全一致のみ）に
  依存する。検証サーバの綴りは **`/track`（`127.0.0.1` で開く）→ Location `http://localhost:8347/land?...`**、
  **`/track2`（`127.0.0.1`）→ `http://localhost:8347/track3?...` → `http://127.0.0.1:8347/land?...`**（2 段 cross-site）。
  cookie は `localhost` に入れる（手順 2 の `Cookie: sid=abc123` が立つのはこの綴りのため）。

  1. `http://127.0.0.1:8347/track` → **停止して同意ページが出る**（logcat に EgressBlocked・画面に 5 択）。
     アドレスバーは **gate 前の URL のまま**（`about:egress` にならない）
  2. **「このまま行く」をタップ** → `/land?utm_source=ad&keep=1` に **`Cookie: sid=abc123` 付き**で到達
  3. 「外して行く」をタップ → `/land?keep=1`・**Cookie ヘッダ無し**
  4. 「常に許可」をタップ → 以後 gate が出ない／**`am force-stop` → 再起動後も出ない**（policy 永続）
  5. 「やめる」をタップ → **gate 前のページに戻り、スクロール位置も復元**（ナビは 1 回・キャッシュ済みなら
     wire 不発）。⚠️ 再生中だった動画は戻らない（§1.4 の honest scope）
  6. **戻るスタックの健全性**: 上記 5 の後に BACK → **gate 前ページの 1 つ前**へ戻る（空振りしない）。
     同じ確認を「同意ページからアドレスバーで別 URL へ」「同意ページで ⟳」でも行う（幽霊が残らないこと）
  7. **再 gate**: `/track2` へナビ → 同意ページ →「このまま行く」→ 2 hop 目で**再び同意ページ**が出る
     （`once` は 1 回で消費される）→「やめる」→ **gate 前ページ**へ戻る（同意ページに固着しない）
  8. **回転**: 同意ページ表示中に端末を回す → レイアウトが追従する → その後「やめる」→ 復元ページが
     **新しい幅**で正しく、**スクロール位置も復元される**（Major-A の回帰＝回転で退避が 0 に潰れていれば落ちる）
  8-b. **初回 gate**: `am force-stop` → **VIEW インテントで直接 `/track`**（＝`currentUrl` が null の gate）→
     同意ページ →「やめる」→ `INITIAL_URL` へ。同じ状態で回転して**白画面にならない**（Minor-C）
  9. **同意ページで BACK** → 「やめる」と同じ挙動（gate 前ページへ戻る・O へ飛ばない・履歴も失わない・
     **スクロール位置も復元**）
  10. 回帰: same-site ナビ・サブリソース（画像タップ取得）が gate に掛からない／⟳ が壊れていない／
     **実 Web ページ相当（LAN fixture）の相対リンクが従来どおり辿れる**（engine 修理の非退行）

## 5. 想定リスク

1. **top-level を停止する経路が増える**＝同意ページの傍受にバグがあると「進めない」。緩和＝5 択すべてを
   実機で踏む（§4）・cancel は前ページの再取得で必ず脱出できる（初回 gate でも `INITIAL_URL` へ）。
2. **履歴の push を遅延させる**（§1.5）＝全ナビゲーションに効く変更。緩和＝エラーページ含む
   `EGRESS_BLOCKED` 以外は従来どおり積む・実機で BACK の健全性を 3 経路確認（§4-6）。
3. **engine を触る**（§1.0）。緩和＝適用箇所は `make_link` の navigate 枝のみ・**`about:` 前置に限定**（scheme allowlist を壊さない）・実 Web ページは経路を通らない・engine テストで契約と非退行を固定・`cargo test --workspace` 全緑を確認。
4. **cancel が再フェッチになる**（§1.4）＝ネット往復が 1 回増える。緩和＝HTTP キャッシュが fresh なら
   wire へ出ない（`android-http-state` で配線済）・Android の確定契約「戻る＝再フェッチ」と同じ流儀。

## 6. honest scope（やらないこと）

- `about:network`/`about:cookies`/`about:bookmarks` の **Android 対応**（§1.2 の ⚠️。ただし §1.0 の修理で
  **host 側のそれらのリンクは押せるようになる**）。
- Android の cookie/resource policy 操作 UI（別 closure）。
- 同意ページの体裁（CSS・ボタン風の見た目）——host と同じ素の HTML。
- `EgressPolicy` を `Prompt` へ戻す UI（host にも無い・backlog）。
- **cancel での動画再生状態の復元**（gate 時点で overlay が破壊的 rebuild される・§1.4）。
- **`navInFlight` の Application scope 化**（`pendingPush` を上げた理由は `navInFlight` にも当てはまるが、
  既存挙動の変更になるので本 closure では触らない・backlog）。
- **cancel の再フェッチを避ける最適化**（Document 退避）——architecture/01 §8 の Android 契約
  「Document を保持せず再フェッチ」に沿って**採らない**判断（§1.4）。
- architecture/01 のリンク契約の昇格（検証後・roadmap/24 の昇格予約・2026-12-04 実施済＝[`architecture/01 §7`](../design/architecture/01_engine_pipeline.md)）。

## 7. as-built（実装済み・commit）

| commit | 内容 |
|---|---|
| `3906604` | fix(engine): 内部生成ページの `about:` リンクが消える欠陥を修理（`make_link` の `about:` 限定フォールバック＋テスト 2 本） |
| `cd37cef` | feat: `crates/pagemin` 新設（内部ページの HTML と決定リンクの解釈・テスト 7 本） |
| `1ae6060` | refactor: shell-host の内部ページ生成を pagemin へ移設（意図的変更 2 点を宣言・残差ゼロ） |
| `890622a` | feat: Android の同意フロー配線（`AndroidNet` の gate・`Session` の状態機械・Java の code 分岐） |
| `5f60c88` | fix: 独立コードレビュー回収（`AndroidNet` の E2E テスト・履歴 push の取りこぼし ほか） |

`cargo test --workspace`（`--test-threads=1`）**496 緑**。engine 以外の core（dom/html/css/style/layout/
paint/hal/httpmin/fetchmin/storemin/urlmin）**差分ゼロ**。本 closure 由来 clippy ゼロ。

### 7.1 実機検証（KYV43・API25・2026-08-29）

| # | 検証 | 実測 |
|---|---|---|
| 1 | gate 停止＋開示 | logcat `disp=egress-blocked`／画面に宛先・`Cookie: sid=abc123`・`param: utm_source=ad`・curl 相当 |
| 2 | **5 択がタップできる** | 5 本ともリンクとして描画（engine 修理が効いている＝architecture/01 §7） |
| 3 | このまま行く | `/land?utm_source=ad&keep=1` に **Cookie 付き**（`egress_strip=0`） |
| 4 | 外して行く | `/land?keep=1`・**Cookie ヘッダ無し**（`egress_strip=1`） |
| 5 | やめる | gate 前ページへ（cancel の再取得は `disp=cache-hit` で wire 不発） |
| 6 | 常に許可 | 以後 gate 無し・**`am force-stop` → 再起動後も出ない**（policy 永続） |
| 7 | 同意ページで BACK | 「やめる」と同義（gate 前ページへ）。さらに BACK で 1 つ前＝**履歴が壊れない** |
| 8 | 回転 | 同意ページが新幅で再レイアウト／回転後の「やめる」も gate 前ページへ（`rerender` の BLOCKED が効いている） |
| 9 | アドレスバー | gate 中も**回転後も** gate 前 URL のまま（`about:egress` にならない） |
| 10 | **再 gate** | 2 段 chain で `once` 消費後に再び停止／その状態の「やめる」も gate 前ページへ |
| 11 | **スクロール復元** | gate 前と cancel 後のスクリーンショットが **byte 同一** |
| 12 | 履歴（回収後） | gate→許可→着地→BACK で gate 前→BACK で 1 つ前（1 ナビ 1 エントリ・幽霊も重複も無い） |

### 7.2 実機でしか出なかった欠陥（ホストテストの穴を含む）

1. **同意ページが「確認対象がありません」＝決定リンク 0 本**——`arm_egress_gate(None)`（解除）が
   `clear_pending` も呼んでいたため、`EgressBlocked` 直後の解除で gate hop の spec が消えていた。
   ⚠️ ホストテストは mock が**常に spec を返す**実装だったため取り逃がした。mock を実 `EgressGuard` の
   意味論（on_gate で積む／take で 1 回／arm で消える）に直し、**テストの順序も実フロー
   （fetch→arm 解除→spec 回収）に合わせて**初めてミューテーションで落ちるようになった。
2. **回転でアドレスバーが `INITIAL_URL` に戻る**——Activity 再生成時の初期化が固定値だった。
   `app.currentUrl()` から初期化する形へ。

### 7.3 独立レビュー

- **設計レビュー 5 ラウンド**（すべて REQUEST_CHANGES → 反映）。主な設計変更＝①決定リンクが engine で
  消える欠陥の発見と修理方針の確定 ②`prev`（Document 退避）の廃止と「cancel は再取得」への転換
  ③履歴 push の遅延 ④scroll 退避点の是正 ⑤`egress_shown` を Session に置き `rerender` も BLOCKED を返す。
- **コードレビュー**＝**APPROVE with minor** → 全件回収（`5f60c88`）。最重要は **MA-1＝`AndroidNet` の
  egress 配線が完全に無テスト**（機能を丸ごと殺す 3 ミューテーションが全緑のまま通った）で、
  実 loopback を使った E2E テスト 3 本を追加し 3 件とも落ちることを実測した。

## 付録 A. 旧 roadmap/24 から移設（2026-12-04・architecture 昇格で roadmap/24 を撤去）

設計の契約（なぜ `about:` 限定で verbatim に通すか）は [`architecture/01 §7`](../design/architecture/01_engine_pipeline.md)、共有 crate の方針は [`architecture/00 §3.1`](../design/architecture/00_overview.md) へ昇格した。ここには実測と検証の記録だけを残す。

### A.1 欠陥（実測・2026-08-29）

`urlmin::Url::parse` は `"://"` を必須とする。∴ `about:egress` のような **authority を持たない内部 URL は
パース不能**で、engine の link 収集は基底 `None` になる。`resolve_href` は基底 `None` のとき
`Url::parse(href)` しか試さないため、`about:egress/allow` も（`://` が無く）`None` になり、
`make_link` が `?` で**リンクごと落とす**。

repo 外に engine を path 依存させた使い捨てプローブでの実測:

| `parse_html` の基底 | `<a href="about:egress/allow">` の帰結 |
|---|---|
| `about:egress` | **`Frame.links` が 0 本**（リンクが消える） |
| `http://internal.invalid/egress` | `http://internal.invalid/about:egress/allow`（誤った絶対化） |
| `about://egress`（authority あり） | パース可能・href は verbatim に残る |

**影響（host・実装済みと称してきた UI 導線）**:

- `about:egress` の同意 5 択（[`architecture/02 §6.3`](../design/architecture/02_hal_contract.md)）
- `about:network` の再送リンク `about:request/*`（[`architecture/02 §6.4`](../design/architecture/02_hal_contract.md)）
- `about:cookies` の per-host 可否リンク `about:cookie/*`（[`architecture/02 §6.2`](../design/architecture/02_hal_contract.md)）

いずれも**アドレスバー直打ちでしか到達できなかった**（キーボード導線はページを開くだけ）。
Android は tap しか入力手段が無いため、この穴のままでは同意 UI が原理的に成立しない。

### A.2 検証計画（実施済）

1. engine 単体: 基底パース不能ページの **`about:` href が verbatim**・空/`javascript:` は落ちる・**実 Web ページ（基底あり）の相対リンクは従来どおり絶対化**（非退行）。
2. pagemin 単体: 各ページの生成（決定リンクの綴り・エスケープ）・`parse_suffix` の全分岐と未知→Cancel。
3. shell-host: **宣言済みの意図的変更 1 点**（`handle_egress_decision` の引数型を `&str`→`EgressDecision`）を逆正規化した上で**残差ゼロ**（移設の立証・DEVELOPMENT §5.5）。
4. hal-android: 同意ページを render して**5 本のリンクが hit できる**。
5. 実機（KYV43）: 同意 5 択をタップして踏み切る（[`implement/35 §4`](35_egress_consent_android_plan.md)）。
