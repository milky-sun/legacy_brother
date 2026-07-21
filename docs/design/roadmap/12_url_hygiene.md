# URL 入力衛生 — 制御文字の除去/percent-encode [2026-7-21-url-hygiene]

> 状態: 設計中（backlog「urlmin の入力衛生」を起票）· 最終更新: 2026-07-21 · SoT: このdoc
> **昇格先予約**: 設計確定・実装・ホスト検証で [`architecture/01 §URL 解決`](../architecture/01_engine_pipeline.md) へ吸収し、本 doc を撤去する。
> **前提**: [`architecture/01 §URL 解決`](../architecture/01_engine_pipeline.md)（`urlmin` の契約）・[`architecture/02 §Net`](../architecture/02_hal_contract.md)（httpmin の `wire_safe` による wire 防御）。実装は `crates/urlmin/src/lib.rs` のみ（engine/hal/httpmin 無改変）。

## 1. 課題 [2026-7-21-url-hygiene]

🔗依存: url-resolution（`urlmin` の parse/resolve）

現状 `urlmin` は URL 中の**制御文字（C0 制御・空白・DEL）をそのまま path/query/host に通す**。CRLF を含む URL は下流 `httpmin` の `wire_safe`（`crates/httpmin/src/lib.rs:207`・`b > 0x20 && b != 0x7f` を全バイトに要求）が**wire 直書き前に拒否**して防御しているが、これは「責務が下流に漏れている」状態。**責務の正筋は URL 層（`urlmin`）**である（backlog）:

- **CRLF 注入**（`http://h/x%0d%0aInjected:...` の生 CR/LF 版）が URL 型に載ること自体を防ぐべき。
- 生空白・NUL・DEL 等を含む URL は RFC 3986/WHATWG URL では不正。ブラウザは除去 or percent-encode する。

## 2. 方式＝WHATWG URL 準拠（除去＋percent-encode＋host reject） [2026-7-21-url-hygiene]

`urlmin` の `parse`/`resolve` の入口と出口に 3 段の衛生化を入れる（[WHATWG URL](#参考文献) の basic URL parser に倣う）:

1. **入力からタブ/改行を除去**（U+0009/000A/000D）: parse の入力・resolve の参照文字列の先頭で除去する。WHATWG「Remove all ASCII tab or newline from input」。**CRLF 注入はここで生 CR/LF が消えて無害化**（`%0d%0a` を作らない——作者が明示的に書いた percent-encoding は別物で通す）。
2. **path/query の禁止バイトを percent-encode（http/https のみ）**（C0 制御 `0x00..=0x1F`・空白 `0x20`・DEL `0x7F`）: `%XX`（大文字 hex）へ。**非 ASCII（`>=0x80`）と既存 `%XX`・その他印字可能 ASCII はそのまま**（`wire_safe` と同じ「非 ASCII UTF-8 と percent-encoding は通す」方針・UTF-8 の妥当性を保つ）。**`file` scheme は encode しない**（レビュー Major 回収・§2.3）。
3. **host に禁止バイトがあれば拒否**（`parse`/`resolve` が `None`）: host は接続先ゆえ percent-encode できない（名前解決が壊れる）。禁止バイト（`<=0x20 || ==0x7f`）を含む host は不正 URL として弾く。file scheme は host 空＝対象外。

**適用範囲の限定（WHATWG のサブセット・Minor 回収）**: WHATWG basic parser のうち**①タブ/改行除去（全 scheme）②C0 制御/空白/DEL の path/query encode（http/https のみ）③host の禁止バイト reject** の 3 点だけを採る。WHATWG が encode 対象に含める**非 ASCII（`>=0x7E` 超）は encode しない**（UTF-8 温存・既存 `wire_safe` と同じ粗さ＝意図的な割り切り）。

### 2.1 なぜ除去（タブ/改行）と encode（他制御）を使い分けるか

- タブ/改行は URL 中に**意味を持たず**（WHATWG も除去）、生で残すと wire を壊す。除去が最も安全で誤解が無い。
- 他の C0 制御・空白・DEL は「本来 percent-encode されるべき文字」で、encode すれば URL の機能（path/query の一部）を保ったまま wire 安全になる（ブラウザの実挙動）。

### 2.3 なぜ file scheme は encode しないか（レビュー Major 回収）

encode の目的は **HTTP wire（request 行）への注入防御**だが、`file://` は socket に載らず、消費側 `fetch_file`（`crates/hal-host/src/net.rs`・`std::fs::read(path)`）は **path を literal 使用し percent-decode しない**（§5 の decode しない方針とも整合）。ゆえに file path に encode を掛けると、`file:///Users/x/My Docs/a.html` からリンクした `b c.html`（→resolve で path に空白）が `%20` になり `fetch_file` が literal `%20` を探して読めない＝**ローカルファイル読取の退行**（[`architecture/01 §URL 解決`](../architecture/01_engine_pipeline.md) が file:// をテスト経路・相対解決対象に含めるのに反する）。しかも「アドレスバー直打ちは `engine.load` が生文字列を渡し encode されず読める」ため**直打ちで読めてリンクで読めない**非対称も生じる。よって **file scheme は path/query encode を免除**する（タブ/改行除去と host reject は全 scheme 適用だが、file は host 空ゆえ reject も no-op）。

### 2.2 冪等性・非回帰

- **冪等**: 既に `%XX` を含む URL に encode を掛けても、`%`(0x25) と hex は全て `> 0x20 && != 0x7f` ゆえ素通り＝二重エンコードしない。既に衛生的な URL は変換されない（高速路で早期 return）。
- **非回帰**: 既存テストは全て制御文字を含まない clean URL ゆえ、除去・encode・host 判定はいずれも素通り（fast path）。既存の parse/resolve/Display の結果は不変。

## 3. 実装（`crates/urlmin/src/lib.rs`・engine/hal 無改変） [2026-7-21-url-hygiene]

### 3.1 追加ヘルパ（private）

- **`sanitize_input(s: &str) -> String`**: `s` から U+0009/000A/000D を除去（含まなければ `String::from(s)` の高速路）。
- **`encode_forbidden(s: &str) -> String`**: `s.as_bytes()` を走査、`b <= 0x20 || b == 0x7f` の各バイトを `%XX`（`HEX=b"0123456789ABCDEF"`）へ、他はそのまま `Vec<u8>` へ。禁止バイトは全て単一 ASCII（UTF-8 継続バイト `0x80..=0xBF` は非該当）ゆえ結果は妥当 UTF-8（`String::from_utf8` 成功）。含まなければ高速路で `String::from(s)`。
- **`finish(mut u: Url) -> Option<Url>`**: host に禁止バイトがあれば `None`。さもなくば **`u.scheme != "file"` のときだけ** `u.path = encode_forbidden(&u.path)`・`u.query = u.query.map(|q| encode_forbidden(&q))`（file は encode 免除・§2.3）して `Some(u)`。**冪等**ゆえ resolve で base 由来の既 encode 済み path に再適用しても安全。

### 3.2 差し込み

- **`parse`**: 先頭を `let cleaned = sanitize_input(s.trim()); let s = strip_fragment(&cleaned);` に変更。file 分岐・通常分岐の `Some(Url{..})` を **`finish(Url{..})`** に置換。
- **`resolve`**: 先頭を `let r = sanitize_input(reference.trim()); let r = strip_fragment(&r);` に変更（String を local 保持して `&r` 借用・parse 同様にライフタイム健全）。絶対/scheme 相対は `Url::parse`（内部で sanitize+finish・**冪等ゆえ二重適用しても安全**）に委譲済み。query のみ分岐・一般分岐の `Some(u)` を **`finish(u)`** に置換（ref 由来の path/query を encode。base が file なら scheme も file ゆえ encode 免除される）。

## 4. 検証方針（ホスト完全検証・実機不要） [2026-7-21-url-hygiene]

`crates/urlmin/src/lib.rs` の `mod tests` に追加:

- **CRLF 除去**: `Url::parse("http://h/a\r\nb")` の path が `/ab`（CR/LF 消滅・注入不可）。`http://h/x\r\nHost: evil` 相当も host 汚染しない。
- **制御 encode**: `parse("http://h/a b")` の path が `/a%20b`。NUL `\0`→`%00`、DEL→`%7F`。query も同様。
- **非 ASCII 温存**: `parse("http://h/日本?q=α")` は path/query の日本語がそのまま（encode しない・UTF-8 妥当）。
- **既存 %XX 温存（冪等）**: `parse("http://h/x%0d%0a")` は `/x%0d%0a` のまま（作者明示の encoding は二重化しない）。
- **host reject**: `parse("http://h\x01/")`・`parse("http://h /")` は `None`。
- **resolve 経路**: `base.resolve("a b")`・`base.resolve("?q=\r\nx")` も同様に衛生化。
- **file scheme encode 免除（Major 回収の非回帰）**: `parse("file:///Users/x/My Docs/a.html")` の path が `/Users/x/My Docs/a.html`（空白が `%20` にならない）。`base(file).resolve("b c.html")` の path も空白 literal のまま（リンク経由でローカルファイルが読める）。
- **非回帰**: 既存 parse/resolve/Display テストが全て不変（`cargo test -p urlmin`）。`cargo test --workspace` 全緑。

## 5. スコープの割り切り [2026-7-21-url-hygiene]

- **percent-encode 対象は C0 制御・空白・DEL のみ**（`"`・`<`・`>`・`` ` ``・`{`・`}` 等の "unwise"/query 特有集合の細分化はしない——`wire_safe` と同じ粗さ＝wire を壊さないことを主眼）。
- **host は IDNA/punycode 変換しない**（既存契約どおり ASCII 小文字化のみ。国際化ドメインは backlog）。
- **percent-decode はしない**（既存どおり・wire 安全のため decode せず素通し）。

## 参考文献

- WHATWG URL Standard「basic URL parser」（タブ/改行の除去・C0 control percent-encode set）: <https://url.spec.whatwg.org/#url-parsing>
- RFC 3986 §2「Characters」（URL の許容文字・percent-encoding）: <https://www.rfc-editor.org/rfc/rfc3986#section-2>
- 既存の同型防御: `httpmin` の `wire_safe`（`crates/httpmin/src/lib.rs:207`・wire 直書き前の制御バイト拒否＝本 closure 後も defense-in-depth として残す）。
