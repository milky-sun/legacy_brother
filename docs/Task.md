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

無し（2026-12-12 に全部を [`Task-Archive.md`](Task-Archive.md) へ掃いた）。次に手を付けるテーマは [`design/roadmap/04_backlog.md`](design/roadmap/04_backlog.md) から起票する（例: 「フォームの残り」①〜⑮）。
