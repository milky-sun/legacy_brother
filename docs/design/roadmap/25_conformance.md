# 標準適合の測り方と現状 — 公開の適合テスト集で core crate の一致数を測る [2026-12-4-conformance]

> 状態: 実3（計測器と下限を実装・2026-12-05 の実測で全下限を満たす・CSS 描画も計測済み） · 最終更新: 2026-12-05 · SoT: このdoc（数値の正本は `tools/conformance.sh` の下限と [`Task.md`](../../Task.md) の `実測` 行）
> **核心**: [`DEVELOPMENT §1.2`](../DEVELOPMENT.md)「spec カバレッジは現役・安定を先に」と [`roadmap/19 §4`](19_threat_hardening.md) は**どの spec を参照するか**を決めていたが、**どこまで適合しているか**を測る手段が無かった。ブラウザの標準には公開の適合テスト集があるので、それで領域ごとに一致数を測り、直した後の値を**下限**として `tools/conformance.sh` に固定する。
> **昇格先予約**: 測り方（範囲の切り方・下限の運用）が安定したら [`DEVELOPMENT §4`](../DEVELOPMENT.md) の運用ルールへ吸収。各領域の契約の変更は architecture/01 §2・§7 と architecture/02 §3 に既に書いた（closure `url-conformance`・`charset-conformance`・`html-conformance`）。

## 1. 領域ごとの現状 [2026-12-4-conformance]

| 領域 | crate | 参照 spec | テスト集（固定版・ライセンス） | 範囲内の母数 | 期待どおり（修正前 → 後） | 下限 |
|---|---|---|---|---|---|---|
| URL | urlmin | WHATWG URL・RFC 3986 | WPT `url/resources/urltestdata.json`（`27bce59`・BSD-3-Clause） | 592 | 202 → 387 | 387・panic 0 |
| 文字コード | charsetmin | WHATWG Encoding | WHATWG `index-jis0208.txt`（2024-09-18）から仕様どおりの参照 decoder で作った総当たりベクタ | Shift_JIS 98,560・EUC-JP 98,016 | 96,740 → 98,560・91,494 → 98,016 | 不一致 0 |
| HTML 字句解析 | html | WHATWG HTML §13.2 | html5lib-tests `tokenizer/`（`c5495c5`・MIT） | 6,696 | 4,193 → 4,680 | 4,680・panic 0 |
| HTML 木構築 | html | WHATWG HTML §13.2 | WPT `html/syntax/parsing/resources/*.dat`（`27bce59`・BSD-3-Clause） | 992 | 455 → 583 | 583・panic 0・200ms 超 0 |
| TLS | hal-host | RFC 8446・RFC 5280 | badssl.com の負例 25・正例 11 | — | 負例 24/25 を拒否（`revoked` だけ接続＝§3） | 設けない（外部サイトの遅延と証明書の不備があるため） |
| HTTP キャッシュ | fetchmin | RFC 9111 | httpwg cache-tests（`3942fbf`・BSD-3-Clause）を模擬サーバで再生 | required 68・optimal 74（ブラウザの GET で出せるもの） | required 55 → 67・optimal 57 → 61 | required 67・optimal 61・panic 0 |
| Cookie | fetchmin | RFC 6265 | http-state `tests/data/parser.json`（`155e45c`・ライセンス表記なし＝取り込まず取得だけ） | 214（`DISABLED_` 4 件を除く） | 213 → 214 | 214・panic 0 |
| CSS・レイアウト | css・style・layout・paint | CSS 2.1 | WPT `css/CSS2` の reftest（`27bce59`・BSD-3-Clause）を engine で描いて画素比較。Acid1/Acid2 は目安として 1 枚ずつ撮った（§3） | 213（対応セットだけでできたテスト） | 83 → 122 | 122・panic 0・2 秒超 0 |

## 2. 測り方の規律 [2026-12-4-conformance]

- **宣言したサブセットで分母を切る**。範囲の切り方は測る前に計測器のソースに書いて固定する（例: URL は scheme が http/https/file のケースだけ・HTML は `<script>`・foreign content・RCDATA 要素などを除き、木は html/head/body を外して比較）。範囲外は「通らなくてよい」が、panic と時間超過は範囲外でも 0 を求める（壊れた入力で落ちない＝[`architecture/01 §2`](../architecture/01_engine_pipeline.md)）。
- **率を上げること自体は目的にしない**。落ちたケースを原因別に数え、現役サイトの表示と安全に効くものから直す。直さないものは理由を書いて backlog へ（§4）。
- **直すたびにケース単位で前後を突き合わせる**（一致から外れたケースが 0 か）。総数が増えても個別に悪化していれば別の不具合を入れている。
- **テスト集は repo に取り込まない**（WPT の tree テストだけで数 MB・ライセンス表記が増える）。`tools/conformance.sh` が版を固定して `tools/conformance/.data/`（追跡しない）へ取る。ネットワークが要るので `tools/check.sh` には入れず、core crate（urlmin・charsetmin・html・fetchmin・css・style・layout・paint）を変えたら手で回す。
- **下限は直した後の実測**。上げたら下限も上げる。下げるときは理由を Task.md に書いてから。修正を 1 つ外すと下限を割って失敗することを確かめ済み（2026-12-04・URL の数値 IPv4 正規化を外すと 387 → 336 で exit 1）。

## 3. 採った判断（2026-12-04・user 裁定＝おすすめどおり） [2026-12-4-conformance]

- **URL**: `\` を `/` として読む（http/https/file と相対参照・query より前）。host の禁止文字（`%`・`:`・`[`・`]`・`<`・`>`・`^`・`|` など）を含む URL は拒否（IPv6 リテラルもここで拒否＝未対応のまま）。非 ASCII の path/query は **wire に出す直前（httpmin の request line）でだけ** percent-encode し、`Url` と表示・履歴は日本語のまま。空の参照（`href=""`）は「クリック無視」の契約のまま（誤タップで再取得しない）。
- **文字コード**: label は WHATWG の表の全件。宣言の無い文書の推定と ISO-2022-JP・windows-1252 は backlog（§4）。
- **HTML**: 名前付き参照は HTML 4.01 の 252 個＋`apos`＋大文字の旧形式 6 個（WHATWG の 2,231 個のうち実サイトでよく出るもの。全件は容量の割に効かない）。`;` 無しの旧形式（WHATWG の 106 個）は受け、属性値では直後が英数字か `=` なら参照にしない。`<p>` を閉じる要素を WHATWG の全リストに広げ、button scope の中を探す。`<li>`・`<dd>`/`<dt>` は special 要素で止まる探索で閉じる。表は暗黙の `<tbody>`・`<tr>` を入れ、直近の `<table>` より上に開いている行・セルを閉じる。foster parenting と adoption agency は backlog。html の外のコメント位置・head 内要素の移動は描画に出ないので対応しない。
- **TLS**: 失効確認（OCSP/CRL）はしない（理由は [`architecture/02 §3`](../architecture/02_hal_contract.md)）。
- **HTTP キャッシュ・Cookie**（2026-12-05・T-19・自分で判断＝挙動を RFC に寄せる修正だけで、方針の選択は無い）: HTTP の日付は 3 形式だけを受ける（不正な Expires を未来と読んでいた）。delta-seconds の桁あふれは 2^31。Age はリストの先頭・不正は無視。保存時の年齢に apparent_age（受け取った時刻 − Date）を入れる。空や `/` で始まらない Cookie の Path は前の Path を上書きして default-path にする。範囲の切り方（GET 以外・要求ヘッダ・応答ヘッダの保持の照合は測らない）は `tools/conformance/src/bin/cache.rs` の冒頭に書いた。
- **CSS・描画**（2026-12-05・T-20・自分で判断＝仕様に寄せる修正だけ）: CSS の回復規則を CSS 2.1 §4.2 に寄せた（区切りは文字列・エスケープ・入れ子の外だけ・構文として無効なセレクタはルールごと捨てる・識別子のエスケープを復号・改行で閉じた文字列と `!` の後が important でない宣言は捨てる・EOF で括弧を閉じる）。構文は有効だが非対応のセレクタ（擬似クラスなど）は、今までどおりそのセレクタだけ捨てる。長さの単位（ex・in・cm・mm・pt・pc）・rgb() の百分率とクランプ・明示の `inherit`・グループの詳細度（マッチしたうちの最大）を足した。reftest の範囲の切り方は `tools/conformance/src/bin/reftest.rs` の冒頭に書いた。残りの不一致 91 件はすべて宣言済みの簡略か範囲の前提の外で、うち 61 件はマージンの相殺だけの差（裁定待ち [`pending-decision/T-20-1.md`](../../../pending-decision/T-20-1.md)）。Acid1 は float が無いので箱が縦に積まれ、Acid2 は顔にならない（position・float・height が無い）。
- WPT の `cookies/` は大半が `document.cookie` と fetch を使う JS のテストで、JS の無いこのブラウザでは走らない。代わりに、Set-Cookie と送られる Cookie の対だけで書かれた http-state の parser テストを使った（RFC 6265 の付録の元になったテスト集）。

## 4. 残り（backlog へ） [2026-12-4-conformance]

[`04_backlog`](04_backlog.md) の「標準適合の残り」行にまとめた: IDNA（日本語ドメイン→punycode・UTS #46 の表が要る）・IPv6 リテラル・宣言の無い日本語文書の文字コード推定・table の foster parenting・書式要素の修復（adoption agency）・TLS エラーの理由の表示・rustls 0.23.48 以上での暗号 provider の選び直し。HTTP キャッシュの未対応（200 以外の応答の heuristic なキャッシュ・stale-while-revalidate・stale-if-error・応答ヘッダの保持と 304 での更新）。CSS・描画の未対応（display の inline-block と table-*・ブロックを含むインライン・背景画像・子結合子 `>` の正確な照合・XHTML の大文字小文字の区別）。

## 参考文献

- WHATWG URL Standard: <https://url.spec.whatwg.org/>
- WHATWG Encoding Standard（label 表 `encodings.json`・`index-jis0208.txt`）: <https://encoding.spec.whatwg.org/>
- WHATWG HTML Standard §13.2 Parsing HTML documents・名前付き参照の表 `entities.json`: <https://html.spec.whatwg.org/multipage/parsing.html>
- web-platform-tests: <https://github.com/web-platform-tests/wpt>
- httpwg cache-tests: <https://github.com/http-tests/cache-tests>（<https://cache-tests.fyi/>）
- http-state（RFC 6265 のテスト集）: <https://github.com/abarth/http-state>
- html5lib-tests（tree construction は WPT `html/syntax/parsing` へ移管済）: <https://github.com/html5lib/html5lib-tests>
- badssl.com: <https://badssl.com/>
