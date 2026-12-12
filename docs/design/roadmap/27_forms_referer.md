# フォーム・POST と Referer — 送出の種類を GET の外へ広げる [2026-12-5-forms-referer]

> 状態: 実2（`forms-get`・`referer`・`forms-post` 実装済＝host・Android・2026-12-12） · 最終更新: 2026-12-12 · SoT: このdoc
> **核心**: engine はフォームを持たない（`<form>`・`<input>` は描かず、送れない）。httpmin の送出は GET だけで、`Method` と由来 `Source::Referer` は枠だけある（[`architecture/02 §6`](../architecture/02_hal_contract.md)）。検索窓とログインが使えないのが、現役サイトを読むうえでの最大の欠け。フォームの送信と Referer の送出は、どちらも「何を外へ送るか」を広げる変更で、architecture/02 §5.5 が「フォーム対応（POST）を入れる時が再訪の期限」とした CSRF・SameSite の判断と一緒に決める。
> **昇格先予約**: 実装・検証後に [`architecture/01 §4・§8`](../architecture/01_engine_pipeline.md)（フォーム部品のレイアウトと engine API）・[`architecture/02 §5.5・§6`](../architecture/02_hal_contract.md)（POST・SameSite・Referer の送出）へ吸収。closure `forms-get`・`forms-post`・`referer` を [`GLOSSARY`](../GLOSSARY.md) へ。
> 前提 doc: [`architecture/02 §5.5`](../architecture/02_hal_contract.md)（意図的逸脱とセキュリティ境界）・§6（RequestSpec と由来）・[`04_backlog`](04_backlog.md)「SameSite 判定・third-party 制限」「サイトごとの制御の残り」④・「戻るの境界付き Document キャッシュ」（POST の再訪）。

## 1. 現状（実コード裏取り済） [2026-12-5-forms-referer]

- `hal::Net::fetch(&self, url: &str)` は URL だけを受ける。method・body・送出元の文脈（どのページから・どのサイトとして）を渡す口が無い。
- `httpmin::spec::Method` は `Get` だけ。`Source::Referer` は表示名（`pagemin`）だけがあり、作る経路が無い。
- html の木構築は `<form>`・`<input>` を要素として作る（WHATWG の木構築の範囲）が、style・layout は部品として扱わない（中身の無いインラインとして流れる）。
- Cookie の SameSite 属性は保存しているが、判定には使っていない（architecture/02 §5.5）。

## 2. 分け方（closure） [2026-12-5-forms-referer]

### 2.1 `forms-get` — GET で送るフォーム（検索窓）

- 部品: `<input type=text|search|hidden|submit>`・`<button type=submit>`・`<select>`（1 つ選ぶ）・`<textarea>` は後。描画は枠付きの箱と値の文字列（no_std の layout で済む）。
- 入力: shell が部品のタップを受けて、OS の入力（Android は `EditText` のダイアログ・host はキー入力）で値を受け取り、engine の Document に値を書く。engine は値を持つだけで、IME を持たない。
- 送信: `action` を基底 URL で解決し、`application/x-www-form-urlencoded` の query を付けて**ナビゲーション**する（今の GET の経路のまま。Net の trait は変えない）。文字コードは文書の文字コード（Shift_JIS のページの検索は Shift_JIS で送る）。
- 影響: Net・httpmin は無改変。CSRF の面は今と同じ（GET だけ）。
- **as-built（2026-12-12・T-28）**:
  - layout: `input`（text 系・password・submit・button/reset・checkbox・radio）・`button`・`select` を置換インラインの箱にする（hidden・image・file は出さない。button の中身・select の option は流さない）。描画は既存の `BlockBox`（枠と背景）と `TextRun`（値・文言・灰色の placeholder）で、paint は無改変。当たり判定は `LayoutTree.controls` → `Page.controls`・`Page::control_at`。文字入力の幅は `size` 属性（既定 20・上限 200）の文字数×font-size の半分
  - 値は DOM の属性に持つ（`value`・`checked`・option の `selected`）。dom に `Dom::id`・`set_attr`・`remove_attr` を足した
  - engine（`crates/engine/src/forms.rs`）: `activate_control(doc, node) -> ControlAction`（EditText／Choose／Changed／Navigate(URL)／Unsupported／None）・`set_control_value`・`select_option`・`submit_form`（Enter＝implicit submission）。entry list は HTML Standard の GET に要る部分（name の無い部品・disabled〔fieldset の disabled を含む〕は除く・checkbox/radio は checked だけ〔value 既定 on〕・送信ボタンは押したものだけ・select は選ばれた option の value か文字）。`formmethod`・`formaction` は form に勝つ。POST と http(s) 以外の action（`javascript:` など）は `Unsupported`
  - 符号化は **UTF-8 だけ**（HTML Standard は文書の文字コードで送るが、engine は符号化器を持たない）。Shift_JIS・EUC-JP のページの検索は文字化けし得る → 04_backlog
  - shell: host はクリックの判定をリンク → 部品 → 画像の順にし、文字入力を押すとキー入力をその欄へ向ける（Enter で送信・Esc で終える・ツールバーに「入力中」）。Android は文字入力でダイアログ（送信／OK／取消・IME の確定も送信）。どちらも選択は押すたびに次の選択肢へ（一覧は出さない簡略）。送信の URL はリンクと同じ移動の経路（Android は `loadUrl`＝履歴と egress の gate を含む）
  - 検証: engine の単体テスト（URL Standard の urlencoded・entry list の順と除外・空の action・POST・formmethod・javascript:・チェック／ラジオ／選択・form の外と disabled）・layout の配置・hal-android の Session（押す → 初期値 → 送信の URL）。host は `tools/autoshot/t28_form.txt` で `/form` → `/search` を端から端まで撮った（検証サーバのログ `GET /search?q=rust+%E8%A8%80%E8%AA%9E&lang=ja&src=form` と `...&exact=on&lang=en&src=form&btn=2`）
  - **レビュー（独立・2026-12-12・REQUEST_CHANGES の後に対応）**: ①Enter の送信（implicit submission）は既定ボタン（最初の送信ボタン）を押したのと同じにした（HTML Standard §4.10.21.2。`formmethod=post` の既定ボタンなら Enter でも送らない＝パスワードを URL に乗せない・disabled なら送らない・既定ボタンが無く妨げる欄が 2 つ以上なら送らない）②部品の node は文書を跨ぐと別の要素を指すので、`Document.serial`（通し番号）と組の `ControlRef` にし、engine は文書が替わっていれば何もしない（読込中・戻った後の取り違え）。リンクの移動もクリックした文書の通し番号を持ち、参照元はその文書が表示中のときだけ ③readonly・maxlength・不正な method は GET ④操作の解釈は `shellmin::press_control`・`commit_text` に寄せた（両 shell 共通）⑤Android のナビ失敗ログの URL は query を伏せる
  - あわせて直した既存の不具合: urlmin が `scheme:` のある参照（`javascript:`・`mailto:` など）を相対パスとして解決し、実ページのそれらが `https://host/dir/javascript:…` への 404 リンクになっていた（URL Standard どおり相対でないとし、リンクにしない）。また、query に `://` を含む相対参照（`/url?q=https://…`）を絶対 URL と取り違えて押せなかった（先頭の scheme で判定する）

### 2.2 `forms-post` — POST で送るフォーム（ログイン） — as-built 2026-12-12

規則と根拠は §3.1。置き場所:

- **網（httpmin・fetchmin）**: `FetchOptions` に `method`・`body`（`&[u8]` と Content-Type）・`initiator`（要求を起こした文書）・`top_level`。body は `RequestSpec` に入れず wire にだけ書く（`about:network` には Content-Length だけ）。redirect は Fetch §4.5 step 12（301/302 の POST と 303 は GET・307/308 は保つ）。POST のまま https から非 https へは移らない（Err）。`Origin` は GET 以外の各 hop に付け、https→非 https・文書なし・redirect-tainted origin は `null`。`CookieJar` に `CookieContext{same_site, safe_method, top_level}` を渡し、`fetchmin::Jar` が RFC 6265bis §5.7・§5.8.3 を効かせる。同じサイトは `initiator` と各 hop の URL を scheme つきで比べ、一度別サイトを通ったら以後も別サイト。`fetchmin::Req`・`fetch_req`（POST はキャッシュを引かず保存せず、成功でその URL の保存を消す）。POST の spec の再送（`fetch_spec`）は断る。
- **HAL**: `hal::Request{url, initiator, top_level, post}` と `Net::fetch_request`（既定の実装は POST を送らない＝`NetError::Io`）。`Response.post_result`（最後の hop が POST）。`fetch_from` は top-level GET の近道として残す。HostNet・AndroidNet が `fetch_request` を上書き。
- **engine**: `ControlAction::Post{url, body}`（`FORM_URLENCODED`）。`enctype` が `multipart/form-data`・`text/plain` なら `Unsupported`、`method=dialog` も。https の文書から http への POST は `Unsupported`。`load_request`・`Document.post_result`。CSS・画像は `top_level=false` の要求。
- **shellmin**: `FormStep::Post`。**pagemin**: `post_result_notice_html`（「フォームの送信の結果」）。`about:network` は method を出し、POST の行には再送のリンクを出さない（curl は `-X POST`・Content-Length なし）。
- **host**: POST の移動は、押した文書が今も表示中のときだけ。egress gate は arm しない（同意からの再ナビは GET になり body を失う。redirect の別サイトの hop は非対話の Strip 側）。結果・失敗の文書は `post_result` を持ち、再読み込みは取り直さず知らせを overlay で出す。戻るは保持している文書を描き直すだけ。
- **Android**: `FORM_POST`。body は Session の `pending_post` にだけ置き（Java へ渡さない）、`navigatePost` が 1 回だけ取る（ほかの移動の入口・`dropPendingPost` で捨てる）。送らなかったら `CODE_NOT_SENT`（Java は履歴を積まない）。Session は表示中の文書の印（`isPostResult`）を返し、Java の戻るの履歴（`BrowserApp.BackEntry`）が 1 件ごとに持つ。戻る・⟳・同意の取り消しの復帰で印があれば `showPostNotice`（取り直さない）。
- **検証**: fetchmin の模擬 Connector のテスト（body・Origin・301/302/303/307・redirect-taint・SameSite の表・サブリソース・キャッシュ・再送の拒否）。改悪 8 種がそれぞれ 1 本落ちる。host の `tools/autoshot/t28_postform.txt`・`t28_xsite.txt` と検証サーバの `/postform`・`/login`・`/keep`・`/echo`・`/xsite`・`/selfpost`。

### 2.3 `referer` — Referer の送出

- 今は送らない（追跡の面が最も小さい）。送らないと困るのは、画像の直リンク防止（Referer が自サイトでない画像要求を拒む）と、サーバ側の CSRF 検査（Referer か Origin を見る）。
- `RequestSpec` に `Source::Referer` の値を作る経路を足し、`about:network` で見えるようにする（由来の表示は既にある）。送る範囲は §3。
- **as-built（2026-12-12・T-28）**:
  - httpmin: `FetchOptions::referer`（`RefererSource`）。redirect の**各 hop で**その hop の URL に対して値を問い直し、`Source::Referer` の見出しとして spec に載せる（`about:network` に見える）。wire に載せられない値は送らずに取得を続ける。hop 0 で `initial_spec` を送る再送は問わない（spec が全て）
  - fetchmin: 規則は `RefererPolicy`（§3 の表）。同じサイトの判定は egress と同じ `policy::same_site`（PSL を持たない近似で、外れは別サイト＝送らない側）。`fetch_from(…, referrer, …)` が参照元を受け、`fetch` は参照元なし。キャッシュの鍵には入れない（fresh ヒットはネットに出ない）
  - hal: `Net::fetch_from(url, referrer)` を足した。**既定の実装は参照元を捨てて `fetch` する**ので、対応していない Net は送らない側に倒れる（`HostNet`・`AndroidNet` が上書き）
  - engine: 文書の CSS（`<link rel=stylesheet>`）と画像（`load_image`）は文書の最終 URL を参照元にする。`Engine::load_from(url, referrer, net)` を足した（`load` は参照元なし）
  - shell: 参照元を付けるのは**ページの中のリンク・フォームからの移動だけ**（host `navigate_from_page`・Android `Session::navigate_from_page`／JNI `navigateFromPage`）。アドレスバーの入力・ブックマーク・履歴・戻る・リロード・egress の同意の後の再開は付けない。host はエラーページ・同意ページの上からも付けない。Android は同意ページの上からは付けない（エラーページの上のリンクは、その文書の URL が参照元になり得る——§3 の規則で同じ origin にしか URL 全体は出ない）
  - 検証: `RefererPolicy` の表（4 行と参照元が http(s) でないとき）・模擬 Connector で redirect の hop ごとに値が変わる（URL 全体 → origin → 無し）と spec の由来（参照元を渡す 1 行を外すと落ちることを確認）・Android の Session でリンクの移動と画像に参照元が渡り、入力した URL には渡らない。host は `tools/autoshot/t28_referer.txt` を検証サーバに当て、ログの `referer=` が同じ origin のリンク＝URL 全体・別サイト（127.0.0.1→localhost）＝無し・フォームの送信＝URL 全体

## 3. 判断 [2026-12-12-forms-referer-decided]

2026-12-05 に裁定待ち（T-28-1・T-28-2）として起票し、2026-12-12 に Claude が標準を調べて決めた（user 指示「標準や資料を調べて、自分で判断できるなら進めて」。経緯と根拠の全文は [`docs/Task.md`](../../Task.md) T-28）。

- フォームは **`forms-get` を先に入れ、`forms-post` は SameSite とまとめて次の段で**。GET の送信は HTML Standard の form submission で「action の URL の query を書き換えて navigate する」だけで、Net の trait も CSRF の面も変えない。
- Referer は **一般のブラウザの既定（`strict-origin-when-cross-origin`・W3C Referrer Policy §3）より常に少なく送る**:

  | 要求の宛先（その hop の URL） | 送るもの |
  |---|---|
  | 同じ origin | 参照元の URL（fragment・userinfo を除く） |
  | 同じサイト（`site_key` が同じ）の別 origin | 参照元の origin だけ（`https://www.example.jp/`） |
  | 別サイト | 送らない |
  | 参照元が https で宛先が http | 送らない |

  redirect の各 hop で、その hop の URL に対して判定し直す。起票時の推奨（同じサイトには URL 全体）は、同じサイトの別 origin へ既定のブラウザより多く渡すので採らなかった。直リンク防止はふつう Referer のホストを見るので origin で足りる。ページの `Referrer-Policy`・`<meta name=referrer>` は当面読まない（読むなら「より絞る」向きだけを効かせる）。

### 3.1 forms-post の裁定と根拠（2026-12-12・user が T-28-4 の A を裁定）

user 指示「ブラウザーの標準を守る。セキュリティ面は既存のブラウザ（Chromium・Ladybird）を参考にしてよい。軽量かつセキュリティ機能を備えたブラウザに」。調べた標準と実装（2026-12-12 時点の原文）:

| 項目 | 標準・実装 | この browser の形 |
|---|---|---|
| 送る形 | HTML §4.10.22.3 の form submission: http(s)×POST は "Submit as entity body"、urlencoded は UTF-8 で符号化し MIME は `application/x-www-form-urlencoded`（charset なし） | 同じ。`multipart/form-data`・`text/plain`・ファイルは入れない（`enctype` がそれなら `Unsupported`） |
| redirect | Fetch §4.5 step 12: 301/302 で POST、または 303 で GET/HEAD 以外なら method を GET・body を null にし、request-body-header（Content-Encoding・Content-Language・Content-Location・Content-Type）を外す。307/308 は保つ | 同じ（Content-Length も外れる＝body が無い） |
| Origin | Fetch §3.2: GET/HEAD 以外なら各 hop で `Origin` を付ける。値は要求を起こした文書の origin で、referrer policy が strict-origin-when-cross-origin なら https→非 https で `null`。request に redirect-tainted origin（URL の並びで、ある URL の origin が直前と違い、要求の origin も直前と違う）があれば `null` | 同じ（policy は固定で strict-origin-when-cross-origin 相当。参照元の文書が無い・http(s) でないときも `null`）。redirect-taint は独立レビュー M-1 で足した |
| SameSite の受け取り | RFC 6265bis-22 §5.7 step 17: 属性が無い・未知の値は "Default"（§4.1.2.7: Lax 相当）。step 19: `None` は Secure でなければ cookie ごと捨てる | 同じ |
| SameSite の送出 | RFC 6265bis §5.8.3: 別サイトの要求なら、Strict は送らない。Lax・Default は「安全な method（GET/HEAD）」かつ「トップレベルの移動」のときだけ送る。Ladybird の `cookie_matches_url`（LibHTTP/Cookie/Cookie.cpp）も同じ形 | 同じ |
| 同じサイトの判定 | RFC 6265bis §5.2: 要求の URL の origin が client の site for cookies と same-site か。Fetch §3.1.3: 移動を起こした文書が別サイトなら別サイト・redirect の途中で別サイトを通ったら（redirect-taint）以後も別サイト | 要求を起こした文書（`initiator`）と各 hop の URL で判定し、一度別サイトを通ったら以後は別サイト。アドレスバーの入力・ブックマークなど文書の無い移動は同じサイト扱い（一般のブラウザと同じ）。scheme も比べる（schemeful same-site。http の文書から https への要求は別サイト）。same-site の判定は PSL を持たない近似（`urlmin::same_site`）で、兄弟のサブドメイン（`a.example.com` と `b.example.com`）は別サイトになる＝サブドメインをまたぐログインのフォームには Lax・Strict の Cookie が付かない（安全側の誤り） |
| Lax+POST | Chromium の 2 分以内の Cookie を別サイトの POST に送る緩和は、RFC 6265bis §5.6.7.2・§8.8.6 が「一時的な移行措置」とし、Chromium も "temporary" と書く | **入れない**（より厳しい側） |
| 戻る・再読み込み | HTML §7.4.5: 再送は allowPOST のときだけで、確認の UI は規定しない | POST の結果へ戻る・再読み込みするときは再送せず、「フォームの送信の結果」を出す。host は Document を履歴に保持するので戻るは描き直すだけ。知らせの出し方が shell で違う: host は overlay なので、知らせから戻ると結果の本文が出る。Android は表示を置き換えるので、知らせから戻ると POST の前のページへ行く |
| キャッシュ | RFC 9111 §4.4: 安全でない method の成功応答は、その URL の保存を無効にする | POST はキャッシュを引かず・保存せず、その URL の項目を消す |
| https→http | 一般のブラウザは https の文書から http へ送るフォームを警告する（mixed form） | 確認の UI を持たないので、https の文書から http への POST は送らない（`Unsupported`）。POST のまま https から非 https への redirect も止める（GET の送信は送る） |
| 残さない | — | body は `RequestSpec` に入れない（`about:network` には Content-Length だけ）。logcat・キャッシュ・再送（request-spec の forward は POST を再送しない）にも残さない |

## 4. 検証の方針 [2026-12-5-forms-referer]

- `forms-get`: 部品の描画（reftest 風の画素テスト）・query の組み立て（文字コード・空白は `+`・改行は CRLF）・host と実機で検索窓から検索結果へ着地。
- `forms-post`: 模擬 Connector で method・body・Content-Type・redirect 後の method を確かめる・SameSite の判定表（cache-tests の模擬サーバと同じ作り）・戻るで再送しない。→ 済（§2.2 as-built。別サイトの SameSite の実機確認は残り＝04_backlog「フォームの残り」⑪）
- `referer`: 模擬 Connector で同じサイト・別サイト・redirect の各 hop の Referer を確かめる・`about:network` の表示。→ 済（§2.3 as-built）
