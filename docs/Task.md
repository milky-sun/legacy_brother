# タスク台帳

> **タスクの状態と依存の正本（SoT）。** harness の todo はセッションごとに消えるので、セッションを跨ぐ正はここに置く。
> 掃いた（done / dropped）タスクは [`Task-Archive.md`](Task-Archive.md) へ移す。テーマの一覧（未起票の構想）は [`design/roadmap/04_backlog.md`](design/roadmap/04_backlog.md)、設計の中身は roadmap / architecture、手順は implement が持つ。本台帳は「何を・どの順で・何が済めば終わりか」だけを持つ。
> 規約の正典は [`design/DEVELOPMENT.md`](design/DEVELOPMENT.md)（§2.1 routing・§5.5 commit）。

## 書式

- **1 タスク 1 節**（表にしない — `|` の escape で列がずれる事故を避ける）。見出しは `### T-nn 題名`。**ID は再利用しない**。
- 欄:
  - `status`: `open` / `doing` / `done` / `dropped`
  - `blockedBy`: `T-nn` / `user`（裁定待ち）/ `device`（実機待ち）/ `obs`（実測待ち）/ `—`。**語彙だけを空白区切りで書き、理由は本文へ**
  - `order`: 着手の順（小さいほど先）。おすすめ順の正本はこの欄
  - `pending`: user の裁定待ちの問い。問いの中身（入れる代価・入れない代価・推奨・選択肢）は repo 直下の `pending-decision/T-nn-k.md` に置き、この欄はその file 名を指す。裁定が済んだら file と欄を消し、裁定を本文に書く（code-as-doc の作法・2026-12-05 user）
  - `dropped` のときは `alternative`（やろうとしていたこと）/ `reason` / `revisit` の 3 欄を足す
  - 本文 / **受入**（何を観測したら done か・母集団と期待値）/ `SoT`（結果を書く先）
- `doing` は**今動いている**タスクだけ。止まったら `open` に戻し、理由を本文に書く。
- done / dropped は**次のセッションの頭で** `Task-Archive.md` へ逐語で移し、`archived:` 欄に移した日を書く。移す前に受入の未消化分を承継先のタスクへ移す。
- ただし `pending:` の残る done は移さず「判断待ち」節に置く（`pending-decision/` の file が Task.md の節を指すため）。裁定が済んで `pending:` 欄を消してから移す（2026-12-12）。
- 数値（テスト件数など）は日付つきの `実測` 行にだけ書く。

---

## 未完了のタスク

次に手を付けるテーマは [`design/roadmap/04_backlog.md`](design/roadmap/04_backlog.md) から起票する（例: 「フォームの残り」①〜⑮）。

### T-33 フォームを文書の文字コードで送る（04_backlog「フォームの残り」①）

- status: `done`（2026-12-12）
- blockedBy: `—`
- order: 1
- 本文: 今のフォームは UTF-8 だけで送るので、Shift_JIS・EUC-JP のページの検索窓は文字化けする（サーバは文書の文字コードで受け取る）。HTML §4.10.21.6「pick an encoding for the form」（`accept-charset` の最初の対応ラベル → 文書の文字コード。UTF-16 は UTF-8 に）と URL Standard の urlencoded serializer（Encoding Standard の encoder・error mode は html＝符号化できない文字は `&#N;`）どおりに送る。Shift_JIS・EUC-JP の encoder は Encoding Standard §13 どおり（Shift_JIS は index の pointer 8272〜8835 を除いて引く・U+00A5→0x5C・U+203E→0x7E・U+2212→U+FF0D・半角カナ）。hidden の `_charset_` には符号化の名前を入れる（HTML §4.10.21.4）
- 受入: ①charsetmin の encoder が Encoding Standard の規則どおり（decode の往復・特例・符号化できない文字）②Shift_JIS・EUC-JP のページの GET・POST が文書の文字コードの percent-encode で送られる（engine のテストと host の autoshot＋検証サーバのログ）③accept-charset と `_charset_` ④`tools/check.sh` 通過
- SoT: architecture/01 §10・§2
- 結果 2026-12-12: charsetmin に `encode_html`（Shift_JIS・EUC-JP の encoder）・`form_encoding_for_label`・`Encoding::name`・`output`。engine は `Document.encoding`（build_document で 1 回だけ検出し、デコードと送信の両方に使う。`html::parse_str` を足して写しを作らない）と `form_encoding`（accept-charset → 文書）・`form_urlencode_in`・`_charset_`。受入①〜④を満たす（①表の全文字の往復と特例 ②engine のテスト＋host の autoshot `t33_charset_form`: 受信ログ `GET /search?q=%93%FA%96%7B`・`POST /echo … body=m=%A4%A2&_charset_=EUC-JP` ③テスト ④check.sh 通過）
- 改悪の確かめ 2026-12-12: 文書の文字コードを UTF-8 に固定・U+0080 の Shift_JIS・除外範囲の下端・半角カナの上端・`form_encoding` の `output()` を外す、の各改悪でテストが落ちる
- レビュー 2026-12-12（reviewer・独立）: **APPROVE**。Minor 1（改悪 4 件が生き残った）→テストを足して全部落ちるように。Minor 2（accept-charset が文書の検出用のラベル表を流用し、UTF-16 系・replacement 系を飛ばし、慣行の別名を拾っていた）→フォーム用の表 `form_encoding_for_label`。Minor 3（index の線形探索・長い textarea）→探索を `position` にして速め、コメントに見込みを書き 04_backlog「フォームの残り」⑰。Nit 1（detect の二重呼び）→1 回に。Nit 2（リンクの query の符号化）→同 ⑯
- 残り: 実機（KYV43）での確認はしていない（engine の純粋計算で、host の autoshot と同じ経路。端末差の入る部分が無い）

### T-34 文書の中の URL の query を文書の文字コードで送る（04_backlog「フォームの残り」⑯）

- status: `done`（2026-12-12）
- blockedBy: `—`
- order: 2
- 本文: Shift_JIS・EUC-JP の文書のリンク・画像・CSS・動画・POST の action の query の非 ASCII を、文書の文字コードで percent-encode する（URL Standard の basic URL parser の encoding 引数・query state）。T-33 でフォームだけ文書の文字コードになり、リンクは UTF-8 のままで混ざっていた
- 受入: ①規則のテスト（path・fragment は UTF-8・special-query set・符号化できない文字・特別でない scheme）②Shift_JIS の文書のリンク・画像・POST の action ③host の autoshot と受信ログ ④check.sh
- 結果 2026-12-12: `engine::encode_query_in` を resolve_href（リンク・動画）・image_manifest・load_image・collect_sheets・form の action で通す。受信ログ `GET /search?q=%96{%83\&w=%93%FA%96{`（Shift_JIS）・`q=%CB%DC%A5%BD&w=%C6%FC%CB%DC`（EUC-JP）
- レビュー 2026-12-12（reviewer・独立）: **REQUEST_CHANGES**（挙動の誤りは無し）。M1: 7 か所の呼び出しのうちリンク・load_image・CSS・動画の 4 経路は UTF-8 に戻してもテストが通った（テストが resolve_href を直に呼んでいた）→ Shift_JIS の文書から CSS・画像（manifest と取得の URL がバイトまで一致）・リンク（文字・画像・動画）・動画の src と poster までを見る端から端のテストを足し、全 7 経路の改悪で落ちることを確認。m1: ASCII の素通しのコメントが実態と違った（`"<>'` は urlmin も encode しない＝既存の差）→コメントを直し 04_backlog「標準適合の残り」⑯。m2: 失敗を出力の `&#` で判定していた→ `charsetmin::encode_char`（失敗は false）を使う。n2: 動画の URL の実機確認→同 ⑰
- SoT: architecture/01 §3

### T-35 アドレスバーで URL でない文字は検索する（04_backlog「検索バー統合」）

- status: `done`
- blockedBy: `—`
- order: 3
- 本文: 実用の第一歩。host は scheme 無しを https:// で補うだけ、Android は打った文字をそのまま navigate に渡していて `example.com` も開けなかった。解釈を `shellmin::address` に寄せて両 shell で使う（URL なら scheme を補い、それ以外は DuckDuckGo の HTML 版で検索）
- 受入: ①規則のテスト ②host・Android の両方が同じ関数を使う ③実機で scheme 無しの URL・検索語・`?` の強制検索 ④check.sh
- 結果 2026-12-12: `shellmin::address::interpret`・`search_url`。Android は JNI `typedUrlUtf8`（純関数）。render_fixture で DuckDuckGo の HTML 版の結果ページが読める（リンク 105。上の地域の select は一覧の文字になる＝「フォームの残り」③）
- 実機 2026-12-12（KYV43・Sonnet）: scheme 無しの LAN の URL（http で補う）・`example.com`（https）・空白のある語の検索・`?` の強制検索・Shift_JIS の文書のリンクの query（T-34）は PASS。**結果のリンクを押すと DuckDuckGo の中継ページ（meta refresh）で白紙のまま止まった**→ T-37
- レビュー 2026-12-12（reviewer・独立）: **REQUEST_CHANGES**。Major-1: `user:pass@host`（`admin:admin@192.168.1.1` など）がパスワードごと検索へ送られた→ authority の最後の `@` までを userinfo として外して判定（urlmin が落とすので送らない）。Minor-1: 途中の `://` で scheme 付きと見なした→先頭だけ。Minor-2: URL のつもりの入力（`nas:5000`・IPv6・path の空白・末尾の `.`・IDN・`xn--`）が検索へ→ URL に。Minor-4: `About:history` が内部ページに当たらない→ scheme を小文字に。移動しない scheme（`javascript:` など）は何もしない（検索にも送らない）。Minor-3（`node.js` が URL になる）→ 04_backlog「検索バー統合」の残り①。Minor-5・Nit はテストを足して閉じた
- 再レビュー 2026-12-12（2 回目）: **REQUEST_CHANGES**。Major-1 の残り: host が 1 label・password に `/` `#` 空白を含む資格情報が検索へ → 最後の `@` の前が `ユーザー名:` なら、どの規則でも検索へ送らない。Minor-1: 未知の scheme の 1 語（`magnet:`・`bitcoin:`・`otpauth:`）が検索へ → None。Minor-2: `http:example.com` などの書き損じ → 直す。Minor-3: 返す URL の password が logcat・アドレスバーに残る → userinfo を落とす
- 再レビュー 2026-12-12（3 回目）: **REQUEST_CHANGES**。Major-1: ユーザー名にメールアドレス（`me@corp.jp:Passw0rd@nas`）だと検索へ → ユーザー名の `@` を許し、`:` の後の `@` のうち host として読める最初のものを区切りにする。Minor-1: 文（`python: decorator @property`・`twitter: @jack`）が移動に → `:` の直後が空白・ユーザー名が非 ASCII なら文。Minor-2: `re:zero`・`site:example.com`・`std::vector` が無反応 → None は後ろが URI の形の 1 語だけ。Minor-3: `3.14`・`2026.12.12` が http（getaddrinfo が公開の IP に読む）→ 数字の 3 つ組（各部 255 まで）と IPv4 だけ。Minor-4: `http://user:pa/ss@…` の userinfo が残る → port が数字でなければ最初の `@` まで落とす。Nit: `…/login?mail=a@b.jp` の行き先 → 最初の読める `@`。すべてテストに
- 実機 2026-12-12（KYV43・Sonnet・2 回目の修正の APK）: **6 項目 PASS**。`user:pass@10.88.115.247:8099/sjisform`（ページが開き、アドレスバーとアプリのログに `pass` 無し）・`admin:my pass@router`（`http://router` で DNS エラー・検索へ行かない）・`JavaScript:alert(1)` と `magnet:?xt=…`（何もしない）・`nas:5000`（http）・回帰（`rust language`・`?example.com` の検索）。端末は 10.88.115.107 に変わった
- 再レビュー 2026-12-12（4 回目）: **REQUEST_CHANGES**。Major-1: `localhost:5173/@vite/client`・`192.168.1.1:8080/api?email=a@b.jp` が `@` の後ろへ移動 → `:` の後が port なら資格情報でない。Minor-1: `3.10.4`・`1.2.3` が http（WHATWG の IPv4 parser が公開の IP に読む）→ 数字の 3 つ組の規則を外し検索（`192.168.1` も検索）。Minor-2: `admin:p@ss/1@nas` が `http://ss/…` → 1 label の候補の後ろにまだ `@` があれば None。Minor-3: `twitter:@jack`・`10:30@shibuya`・`Re:lunch@12` が移動 → password が空・ユーザー名が英字で始まらない・数字だけや非 ASCII の 1 label は資格情報／移動にしない。Minor-4: `http://[::1]/a@b` の行き先が変わる → `]` の後ろで port を見る。Nit: `me@corp.jp:Passw0rd` は None・`site:` などの検索の演算子は検索・`xyz:?token=秘密` も None。残す: `from:someone@gmail.com`・`email:me@example.com` は資格情報の形と見分けられず `https://gmail.com` へ移動（秘密は出ない）
- 再レビュー 2026-12-12（5 回目）: **REQUEST_CHANGES**（4 回目の 7 件は直った）。Major-1: `admin:Passw0rd@192.168.1.1 office`（メモつきの貼り付け）が検索へ。Major-2: `1001:pa/ss@nas`・`_svc:my pass@nas`（英字で始まらないユーザー名）が検索へ。Minor: `admin:1234/5678@nas` を port と読んで `admin` へ・日本語の 1 語（`Rust:所有権とは?`）が無反応・`nginx@sha256:…`・`git@github.com:…`・`HEAD@{1}:…` が無反応・`]` の扱いが IPv6 以外にも。→ 継ぎ当てをやめ、原則「資格情報の形は検索に決して落ちない・読み方が 1 つに決まるときだけ移動・迷えば None」で組み直した（`looks_like_credentials`・`credentials_target`）。代価: `nas:5000/share@x`・`admin:12345/abc@192.168.0.1`（1 label の host と port との曖昧）・`10:30@shibuya`・`Re:dinner@Tokyo station`・`メモ:田中@会議室` は何もしない。検索の演算子を資格情報より先に（`site:me@example.com` は検索）。`from:someone@gmail.com` は `https://gmail.com` へ（秘密は出ない・reviewer も残すことに賛成）
- 再レビュー 2026-12-12（6 回目）: **REQUEST_CHANGES**（原則での組み直しには賛成）。Major-1: `me@gmail.com:My/Pass1`（password に `/`）が検索へ → `/` を許し、git・scp の path の狭い形（`.git` で終わる・`~/`・`/` で始まる）だけを除く。Major-2: `admin:@Passw0rd@router` が検索へ → `@` で始まっても後ろにもう `@` があれば資格情報。Major-3: `12:30`・`16:9` が `http://` へ → 数字だけの label に port の規則を掛けない。Minor: `admin: Passw0rd@router`（`:` の後に空白の 1 語）→ 資格情報・`site:Passw0rd@…`（演算子と同名のユーザー名）→ `@` があれば資格情報が先・ドメインの候補の後ろにまだ `@` があれば None・`http://admin:1234/5678@nas` → None。残す（代価）: 1 label の host への移動（`Re:lunch@noon` → `http://noon`。`admin:my pass@router` と形が同じ）・ユーザー名に空白・`/`（`Taro Yamada:pw@router`）は検索・`npm:lodash@4.17.21` などは None
- 再レビュー 2026-12-12（7 回目）: **REQUEST_CHANGES**。例外を足すたびに、外した先で検索・移動になる構造が悪化と指摘（Major: `me@gmail.com:my pass` が検索へ・`site:twitter.com @elonmusk` などが移動・`Email: john@gmail.com` などが移動）→ 構造で直した: 資格情報の読み方を `credential_reading`（移動・何もしない・資格情報でない）の 1 か所に置き、**検索の直前にも同じ判定を最後の関門**（`search_unless_secret`）として置く（関門を外すと落ちるテスト）。`:` の直後に空白の資格情報の形は None に固定（`Email: john@gmail.com`・`admin: Passw0rd@router`・`TODO: call@3pm` は何もしない）。演算子は `@` があっても検索（空白が無く行き先が LAN・port つきのときだけ移動）。`http://localhost:5173/@vite/client` などは URL に戻した（曖昧は 1 label の名前と数字の port の後ろの `@` だけ）。query の `@` はドメインの候補を捨てない
- 再レビュー 2026-12-12（8 回目）: **REQUEST_CHANGES**。Major-1: 最後の関門が同じ入力に同じ判定をかけ直す恒真の no-op で、演算子の経路は関門を通らずに資格情報を検索へ出した（`site:x.com admin:pass@192.168.1.1`）。Major-2: 前置の語・`:` の前後の空白（`router admin:Passw0rd@…`・`me@gmail.com :Passw0rd`）が検索へ。Major-3: query・fragment の `@` を許したので password の断片が URL・DNS へ（`admin:p@ss.word?1@router`）→ 関門を**語ごと**の判定（`secret_shaped`）に替え、検索の URL を作るのを関門の 1 か所に集めた（`?` を除く。関門を外す・演算子の経路を関門から外す、のどちらの改悪でもテストが落ちる）。host の後ろの `@` は query の `key=value` の値の中だけ許す。ユーザー名がメールアドレスなら行き先が IPv4・localhost・port つきのときだけ移動。代価（検索しない）: `site:me@example.com`・`intext:john@gmail.com`・`filetype:pdf user@example.com`・`npm:lodash@4.17.21`・`nginx@sha256:…`・`HEAD@{1}:…`・`user@host:~/path`・`me@corp.jp:Passw0rd@nas`（`?` を頭に付ければ検索）。残す: `me@gmail.com Passw0rd`（`:` が無い）・`admin/Passw0rd@192.168.1.1`（Oracle の形）は検索
- 再レビュー 2026-12-12（9 回目）: **REQUEST_CHANGES**。構造（関門 1 か所・語ごと）は直ったと確認。関門の判定の穴 3 つ（いずれも 5f909dd から）→ 直した: `me@gmail.com:@Passw0rd`（mention の例外は `:` の前に `@` が無いときだけ）・`router admin:my.pass word@…`（`:` の後ろがドメイン・path なら次の語を見ない例外は検索の演算子のときだけ。時刻 `10:30` も起点にしない）・`admin:p@ss.word?x=1@router`（query の値の `@` は 1 つで後ろがドメインのときだけ）。全角の `：`・`＠` も関門の中では同じに読む（移動の規則は変えない）。`search_url` の doc に「shell は直接呼ばない」。代価に追加: エラーメッセージ（`git@github.com: Permission denied`・`go: mod@v1.2.3: …`・`To: john@example.com`）と、全角で書いた `メモ：田中＠会議室` は検索しない（`?` を頭に付ければ検索）
- 再レビュー 2026-12-12（10 回目）: **REQUEST_CHANGES**（Major 1）。9 回目の 5 件は直っていると確認。Major: 空白を 2 つ以上含む passphrase が前置の語つきで検索へ（`router admin:correct horse battery staple@192.168.1.1`）→ `:` の直後に文字が続く語は、次の 1 語でなく後ろのどの語の `@` も見る（`note:` のように `:` で終わる語は次の 1 語だけ）。Minor-3: mention の handle を英数字と `_` に限った（`router admin:Passw0rd @192.168.1.1` は None）。Minor-5: 資格情報の一覧のテストは、最後の `@` の後ろに port でない `:` があれば移動を許さない。**原則の範囲の外（作為的で頻度が低い・ここに記録）**: host として読める `@` が 2 つある password（`admin:p@ss.word?x=1@example.com`）・全角と半角の混在で移動の経路を通る形（`admin：p@ss.word?x=1@router`。全角の読み替えは関門だけ）・演算子と同名のユーザー名に `.` と空白（`site:my.pass word@…`）・互換文字（`﹕`・`﹫`・`∶`）。代価に追加: `Re:dinner with bob@x.com`・`meeting 10:30am bob@example.com` は検索しない
- 再レビュー 2026-12-12（11 回目・3a235a5）: **APPROVE**（収束）。10 回目の 3 件は直っていると確認・移動の退行なし。Minor を直した: `admin: my pass@192.168.1.1`（`:` で終わる語でも、後ろで最初に `@` を含む語の後ろが LAN の host なら止める）・`@nas.`（末尾の `.` を mention の判定で落とさない）・`python: @dataclass(frozen=True)`・`npm: @types/node install` は検索に戻した（decorator の引数と npm の scope を mention に）。**原則の範囲の外（記録）**: `admin: my pass@example.com`（`:` の後ろの空白と空白入りの password でドメイン）・`router admin:Passw0rd @router`（`@` の前の空白と 1 label＝mention と同じ形）。代価に追加: `vue: @click.native modifier`・`see https://github.com/foo issue by bob@x.com`。参考（前から・受け入れ済みと同じ種類）: 空白を含む文も `@` の後ろが読めれば移動する（`Re:Zero 作者 連絡先 info@example.com` → `https://example.com`。秘密は出ず行き先はメールの domain）
- SoT: architecture/00 §3

### T-36 取得の全体の期限（04_backlog「fetch の全体デッドライン」）

- status: `done`（2026-12-12）
- blockedBy: `—`
- order: 4
- 本文: socket ごとの timeout（15 秒）は 1 回の read が止まったときにしか切れず、少しずつ送り続けるサーバ（slow-drip）は 32MB の上限まで取得を続けさせられる（資源を食う攻撃・画面が「読込中」のまま）。1 回の取得（redirect の連鎖を含む）に全体の期限を課す
- 受入: ①slow-drip を切るテスト・速い応答は通す・連鎖の全体で 1 つの期限 ②host・Android の両方が同じ規則（httpmin）を使う ③check.sh
- 再レビュー 2026-12-12: **APPROVE**（Minor-1: 送信側の期限のテストが無い → 受け取らないサーバへの大きな送信のテストを host・Android に。Minor-2: 古いコメント → 直した）
- 結果 2026-12-12: 最初の版（`DeadlineConnector`＝TLS の上の包み）は**レビューで REQUEST_CHANGES**（Major-1: https では効かない＝1 回の read が TLS の record を揃えるまで戻らず、handshake も期限の外。Minor-1: 配線と connect の判定にテストが無い。Minor-2: Android の時計が壁時計）→ `httpmin::Deadline` を OS の TCP の層（recv・send・connect ごと）で見る形に作り直し、Android は `clock_gettime(CLOCK_MONOTONIC)`（API19 の libc にあることを確認）。host と Android の両方で、実 socket の TLS handshake の slow-drip・期限後の connect・HostNet／AndroidNet の取得を切るテスト。TCP の層の期限を外すとどれも落ちる。Minor-3（遅い回線の正当な取得も 60 秒で切る）・Minor-4（古い記述）・Nit（DNS）→ 記述を直し、残りは 04_backlog「fetch の全体デッドライン」の残り
- SoT: architecture/02 §6.1

### T-37 `<meta http-equiv=refresh>` を辿る

- status: `done`（2026-12-12）
- blockedBy: `—`
- order: 5
- 本文: T-35 の実機で、DuckDuckGo の結果のリンクが中継ページ（noscript の中の meta refresh）で白紙のまま止まった。HTML §4.2.5.3 の Refresh 状態を、待たずに同じ移動の中の 1 hop として辿る（履歴は置き換え）。辿らない: 待ち 5 秒超・自分自身・http(s) 以外。1 回の移動で最大 5 hop
- 受入: ①content の解析が shared declarative refresh steps どおり ②辿る・辿らないの条件 ③load_request の端から端（中継・輪・待ちの長いもの・行き先の失敗・内部ページ）④実機で DuckDuckGo の結果を押して目的のページへ ⑤check.sh
- 結果 2026-12-12: `engine/refresh.rs`・`Document.refresh`・`Engine::load_request` の hop。①〜③⑤ 済
- 実機 2026-12-12（KYV43・Sonnet）: **④ PASS**。DuckDuckGo の結果（rust-lang.org・Wikipedia）を押すと中継（`duckduckgo.com/l/`・200・約 260 バイト）を辿って目的のページへ（logcat で中継→目的の取得が一続き）。戻るは中継を挟まず結果ページへ。表示までは約 10〜25 秒（回線が遅い）。戻ると結果ページを取り直す（並びが変わる・スクロールは先頭）。途中で端末がネットワークから消え（ping も不達）、T-35 の再修正の実機確認（資格情報・`javascript:`・`nas:5000`）はできていない。端末の screen_off_timeout（600000）と IME（Gboard）が戻っていない＝戻すコマンドは handoff に
- レビュー 2026-12-12（2 回目・reviewer）: **REQUEST_CHANGES**。Major-1: refresh の行き先を新しい取得の hop 0 として取りに行き、302 なら掛かる egress の分類（tracking の除去・cross-site の Cookie の抑止・AlwaysStrip）を素通りした → `hal::Request.redirected_from`（直前の hop）を足し、httpmin は hop 0 からそれを prev として分類する（fetchmin のテスト・prev を None に戻すと落ちる）。roadmap/19 T-08 の「偶然無害」を更新。Minor-1: `u` で始まる相対 URL の先頭を落とした → 標準どおり。Minor-2: hop ごとに期限と redirect を数え直す → 上限を 3 にして doc に。Minor-3: 辿れなかったとき白紙 → 行き先へのリンクの案内。Nit: POST の結果の後の印のテスト・中継の文書の CSS を取らない
- 裁定 2026-12-12（user・T-37-1）: 「ordinary way is the default. but user can choose which cookie to pass if he wish」＝既定は推奨の A（refresh から始まる連鎖は中継の文書のリンクを押した後の移動と同じ扱い。tracking param は外す・同意ページは出さない・Cookie は SameSite の規則に任せる・AlwaysStrip の宛先では cross-site の Cookie を落とす）。利用者が送る Cookie を選べるようにする → T-38。却下: B（毎回の同意ページ）・C（Cookie を黙って落とす）。A の代価（302 を refresh に替えれば同意を経ない・独自の識別子は残る・refresh の連鎖では EGRESS_CHAIN_MAX が効かない）は architecture/02 §6.3。問いの file は消した
- 再レビュー 2026-12-12（3 回目）: **REQUEST_CHANGES**。Major-1: refresh の hop は arm した URL と違うので非対話の Strip になり、DuckDuckGo の結果から入ると cross-site の Cookie を黙って落とした（ログアウトして見える）→ 裁定 T-37-1 の A: hop 0（refresh）は Cookie を SameSite の規則に任せ、tracking param だけ外す（AlwaysStrip は落とす）。Minor-1: Net の 2 実装が redirected_from を渡すことにテストが無い → loopback のテストを hal-host・hal-android に（渡さないと落ちる）。Minor-2: URL を書き換えた hop 0 に検証子（ETag）が付く → 付けない。Minor-3: hop の上限で止めた文書が CSS 無しの中継のまま → 案内の文書に。Minor-4: architecture/02 に redirected_from が無い → §6.3・§6.6。Nit: 案内のリンクが Frame.links に載るテスト
- 再レビュー 2026-12-12（4 回目）: **REQUEST_CHANGES**。Major-1: A を hop 0 だけに掛けたので、refresh の行き先が cross-site へ 302 する形（検索の結果から SSO の IdP へ）で Cookie を黙って落とした → `EgressGuard` に取得の間だけの印（`document_initiated`）を置き、refresh から始まる連鎖の全体を緩く扱う（取得の後に印が残らないこと〔再送の fetch_spec〕もテスト。どちらの改悪でも落ちる）。T-37-1 に A の代価（refresh に替えれば同意を経ない・独自の識別子は残る）を追記。Minor-1: architecture/01 §8 の上限（5）と「refresh の文書のまま」が古い → 直した。Minor-2: hop 0 を refresh と読む前提が暗黙 → 印で明示し、EgressHook の doc にも。Nit: 検証子を落とすのは URL を書き換えたときだけ
- 再レビュー 2026-12-12（5 回目）: **APPROVE**（印の立て下げに漏れ無し・改悪で落ちる）。Minor-1: refresh の連鎖では `EGRESS_CHAIN_MAX` が効かないことが T-37-1・02 §6.3 に無い → 追記。Nit-1: 検証子を URL を書き換えたときだけ落とすことにテストが無い → AlwaysStrip で URL を書き換えない hop のテスト（毎回落とすと落ちる）。Nit-2: 連鎖の途中で Strict の Cookie が付かないテスト
- SoT: architecture/01 §8

### T-38 送る Cookie を利用者が選べる（T-37-1 の裁定）

- status: `doing`
- blockedBy: `—`
- order: 6
- 本文: user の裁定（2026-12-12）「既定は普通のブラウザと同じ。ただし利用者が望めば送る Cookie を選べる」。サイトごとの Cookie の可否（about:cookies の許可・拒否・session）と宛先ごとの egress（常に外して行く）はあったが、Cookie を 1 つずつ選べなかった。about:cookies の保管中の Cookie に「送らない」「送る」のリンクを置き、送らない Cookie はどの要求（リンク・redirect・meta refresh・CSS・画像）にも付けない（保管と更新は続ける）
- 受入: ①Jar が送らない Cookie を付けない・保管と更新は続く・戻せば付く ②選択の永続（policy の blob の `\t!withhold` 行・古い版は未知の行として読み飛ばす）③about:cookies のリンクが押せる（Frame.links）・両 shell が傍受して Net へ届く ④check.sh ⑤実機で 1 つ送らないにして、その Cookie だけ付かないことをサーバの受信ログで
- 結果 2026-12-12: `Jar::set_withheld`・`CookieView.withheld`・`NetState::set_cookie_withheld`・HostNet と Android の SessionNet・`pagemin::parse_cookie_send_decision`（`about:cookie/withhold|send/<domain>/<name>`・percent-encode）・両 shell の `handle_cookie_decision`。テスト（Jar・page の往復・host の links・Android の傍受）。Jar の判定を外すと落ちる。①〜④ 済
- レビュー 2026-12-12（65fc849）: **REQUEST_CHANGES**（Major 1・Minor 4・Nit 4）。M-1: shell-host の傍受・永続・HostNet と AndroidNet の転送・「送る」の綴りを改悪しても全テストが緑 → それぞれを通すテスト（Net の建て直しで残る・shell-host の worker で withhold と send・Android の send）を足し、7 つの改悪がどれも落ちることを確かめた。m-1: 再送（fetch_spec）が送らない Cookie を送った → 写しから外す（`Jar::drop_withheld`）。m-2: 保管していない Cookie の選択が見えなかった → 一覧に出して戻せる。m-3・m-4: 鍵が (domain, name) で path によらないこと・policy と鍵の違いを文書と UI に。Nit: 行の頭を tab に（host `!withhold` との衝突）・16 進でない `%+1` を拒む・要求ごとの clone をやめた・古い版で消えることを §6.2 に
- 再レビュー 2026-12-12（3bade3b）: **APPROVE**（Major 0・Minor 1・Nit 3。改悪 14 件がどれも落ちると確認）。Minor-1: 再送の `drop_withheld` が名前だけで外し、送るべき同名の Cookie（`a.e.com` の host-only の sid）まで落とした → Jar と照らし、同じ名前・値で送らないにしていない Cookie を `host` へ送るなら残す（分からなければ外す）。Nit: テストの改行・`CookieView.stored` を足した（保管していない行に事実でない値を入れない）・見出しを「Cookie（保管中・送らないの選択）」に・再送で Deny の host の写しの Cookie も外す（§6.2）。①〜④ 済、⑤ 実機は未
- 実機 2026-12-12（⑤）: 未実施。機体のポケットモード（近接センサー）が画面を数秒ごとに消し、タップを受けない（「手など覆っているものを外してください」の全面ダイアログ）。機体を表向きにしてセンサーを覆わない状態でやり直す。APK は 4c3c4c5 の前（f5538d6）で build・install 済み
- SoT: architecture/02 §6.2
