---
name: decision-link-reentry-trap
description: 傍受 prefix の下に「ハンドラ自身が着地させたい URL」を置かない（確認ページ＝無限再帰）／戻るは新しい訪問ではない
metadata:
  type: feedback
---

内部ページの決定リンク（`about:<page>/<決定>`）を傍受するハンドラは、処理後に必ずどこかへ着地させる。
その**着地先を自分の傍受 prefix の下に置くと自己再ナビで無限再帰**する（実装中に stack overflow で検出）。
2 段確認は「1 段目＝ただのページ遷移（`about:history-clear`）／2 段目＝決定（`about:history/clear`）」と
役割を割る。

**Why:** 傍受は「prefix に一致したら処理」なので、着地 URL が prefix 配下だと処理が再入する。
一覧ページと決定リンクの綴りを分ける既存規約（`about:cookies` ⇔ `about:cookie/`）の一般形。

**How to apply:** 新しい決定リンクを足すとき、**その決定が最後に描くページの URL が prefix 配下でないこと**を
テストで固定する（`URL.strip_prefix(PREFIX).is_none()`）。あわせて **BACK・復帰は新しい訪問ではない**——
記録するか否かは着地側で推測せず、push 性を知っている発火側で確定して渡す（`navigate` と
`navigate_restore` を分ける）。正典＝docs/design/DEVELOPMENT.md §4.1-6/§4.1-7・
出自＝closure `android-shell-state`（2026-08-29）。関連＝[[internal-pages-link-defect]]
