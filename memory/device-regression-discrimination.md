---
name: device-regression-discrimination
description: 実機の回帰試験は「作れる状況」から設計し、修正を revert して落ちることまで確認する
metadata: 
  node_type: memory
  type: feedback
  originSessionId: ce0bd503-09ce-40e7-a5cd-298d2292e7c2
  modified: 2026-08-29T05:27:15.124Z
---

実機（KYV43/API25）で回帰を確認するときの型。出自＝closure `android-diagnostics`（2026-08-29）。

1. **試験できる状況を作るのはサーバ側**。「BACK で戻った先が gate する」は、gate した URL が
   `currentUrl` にならない以上、**一度は着地してから性質が変わる endpoint**（1 回目 200・2 回目以降
   cross-site 追跡 redirect）が無いと作れない。アプリを弄って再現するのは試験の意味を壊す。
2. **判定は受信側のログで取る**。「cookie を外して再送」が効いたかは画面では分からない。
   **受けたヘッダを body に echo する endpoint** を用意すると、UI の見た目と enforce の実態を切り分けられる。
   内部ページが net を叩いていないことも、サーバのリクエスト数で見る。
3. **修正が no-op でないことを示す**。修正版が通っただけでは「元から通っていた」可能性が残る。
   **変更だけを revert した APK で同じ手順が落ちる**ことを確認して初めて、試験に判別力があると言える
   （ホスト側のミューテーション自己点検を実機へ持ち込む）。

**How to apply**: 実機項目を書くとき、各項目に「どのサーバログ／どのスクショで判定するか」を添える。
修正を伴う項目は revert ビルドでの再現もセットにする。実機駆動の手段は [[android-build-toolchain]]。
