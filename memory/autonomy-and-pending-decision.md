---
name: autonomy-and-pending-decision
description: "問題なければ聞かずに進める。user の裁定が要る問いは pending-decision/T-nn-k.md に置き、Task.md の pending: 欄と対にする（code-as-doc の作法）"
metadata:
  node_type: memory
  type: feedback
  originSessionId: 1ee5d261-d13c-4288-bb8a-8e6e499cc65f
  modified: 2026-12-04T15:40:52.379Z
---

問題が無い作業は user に確認せずに進める。user の裁定が要る問いだけを `pending-decision/T-nn-k.md` に置く。

**Why:** user 指示 2026-12-05「私に聞かなくても、問題なければそのまま進んでください。裁定必要な内容をpending-decisionフォルダに入れてください、code-as-docのやり方参照」。T-09 を終えた後、T-21 の実機分に進むか尋ねたときに言われた。

**How to apply:**
- 1 問につき 1 file。中身は、問い／入れる代価／入れない代価／推奨／選択肢。
- 同時に `docs/Task.md` の該当 task に `pending:` 欄を書き、file 名を指す。
- 裁定が済んだら file を消し、`pending:` 欄も消して、実測行に裁定の所在を書く。
- code-as-doc の `tools/task_ledger.py --pending-file` に当たる道具はこの repo に無いので、手で書く。
- 待つ間も、裁定に依らない作業は止めずに進める。
- 元の作法: code-as-doc の `memory/pending-decision-folder.md`。関連 [[delegate-simple-work-to-sonnet]]
