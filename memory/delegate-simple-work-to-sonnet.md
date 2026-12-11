---
name: delegate-simple-work-to-sonnet
description: 単純作業（実機のタップ操作・画面確認の繰り返しなど）は model=sonnet のサブエージェントに任せる
metadata:
  node_type: memory
  type: feedback
  originSessionId: 1ee5d261-d13c-4288-bb8a-8e6e499cc65f
  modified: 2026-12-04T15:27:21.079Z
---

単純作業は Sonnet のサブエージェント（Agent ツールで model: "sonnet"）に任せる。判断・設計・原因調査・コード修正は自分でやる。

**Why:** user 指示 2026-12-05「単純作業はSonnetに依頼しようね。Tokenがもったいないから」。T-09 の実機検証で、adb のタップとスクリーンショットの往復を Opus で回していたときに言われた。

**How to apply:** 手順が決まっていて判断の少ない作業（決まった順のタップ・スクショ・ログ取り、機械的な置換など）は、座標・手順・合否条件・落とし穴まで書いた指示を付けて Sonnet に渡す。返ってきた結果の判定と記録は自分でやる。
