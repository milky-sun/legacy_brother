---
name: shared-crate-scope-lens
description: 共有 crate に何を入れ何を入れないか——綴りだけでなく解釈と適用まで／資源予算は共有しない
metadata: 
  node_type: memory
  type: feedback
  originSessionId: ce0bd503-09ce-40e7-a5cd-298d2292e7c2
  modified: 2026-08-29T05:26:53.951Z
---

両 shell（shell-host・hal-android）が同じことをする箇所を共有 crate へ寄せるとき、**何を寄せ、何を
寄せないか**の判断軸。出自＝closure `internal-pages-shared`／`android-diagnostics`（2026-08-29）。

**寄せる＝正しさの述語と、それに触る一式**。「綴り（URL prefix・token）」だけを共有 crate に置き、
「解釈（parse）」や「適用（edit の実行）」を各 shell に残すと、**片方だけ範囲ガードを外す**改修が通る。
生成・解釈・適用を**同じモジュール**に揃えると、片方だけ変える改修が物理的に目に入る。
UI の操作キーと enforce のキーも同じ理由で 1 実装にする（ずれると「拒否」が黙って効かない）。

**寄せない＝OS 依存の資源予算**。リングバッファ長・メモリ上限は「壊れ方」ではなく各 HAL の裁量
（host 256／Android 64 のように別値が正しい）。DEVELOPMENT §4.1 の「壊れ方が OS に依らないなら
共有 crate へ」は**述語**の話であって量の話ではない。別値にするなら**両側の const に逆参照コメント**を
入れて「統一しよう」という次の改修を止める。

**How to apply**: 共有 crate に何かを移すとき「これは片方だけ変わると silently ineffective になるか？」を
問う。Yes なら関連する解釈・適用も一緒に移す。No（量・予算）なら移さず、代わりに注記で縛る。
関連＝[[atomic-persistence-review-lens]]・[[internal-pages-link-defect]]
