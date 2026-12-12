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
