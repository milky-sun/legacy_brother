---
name: demo-phase-ratify-waiver
description: デモ段階は独立レビュー APPROVE＋ログ機構整備で人間 ratify 不要（事後承認）
metadata: 
  node_type: memory
  type: feedback
  originSessionId: e0028d6f-704e-4f7b-92ed-d2f33935a56b
---

デモ段階（2026-07-17 宣言）は、①独立レビュー APPROVE ②デバッグ用ログ機構の整備、の 2 条件を満たせば人間 ratify を待たずに設計確定・実装へ進んでよい。人間は条件充足を確認して事後承認する。

**Why:** デモまでの速度を優先しつつ、品質担保（レビュー）とデバッグ可能性（ログ）だけは外さないという user の判断。

**How to apply:** 設計 closure で独立レビューを APPROVE まで回し、ログ機構が絡む実装ではログ配線を必須要件に含める。正典は DEVELOPMENT §5.1 の特例 blockquote（デモ段階終了で失効）。
